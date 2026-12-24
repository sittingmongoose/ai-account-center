//! Central Logins step 3: quarantine, never delete.
//!
//! AAC's saved Codex copies (`<ccs>/codex-instances/<name>/auth.json`) and a computer's Claude
//! sign-in files (`~/.claude/.credentials.json`, `~/.claude-t3/<profile>/.credentials.json`) are
//! **moved** into `<ccs>/disabled-rollback/` (0700) under neutral names (`0001.moved`, ...), so no
//! reader or refresher that looks for `auth.json` or `.credentials.json` in a login folder can
//! reach them. `manifest.json` beside them records where each came from, its size and a short
//! digest; [`restore`] moves every one back (never over a newer file) and removes the step 3
//! switch, so one command puts the computer back as it was.
//!
//! The **switch** (`<ccs>/logins-step3.json`) is what the dashboard and the Claude renewal runner
//! read: the Codex accounts by name with the identity each saved copy proved before it was moved
//! (the dashboard then reads each account only through a T3 instance's own login with that
//! identity), and the one computer whose Claude sign-ins are still renewed. No secret is in either
//! file, and nothing here ever deletes a login: a purge is a separate, later action.
use crate::read::{self, Ancestors, Mode, Owner, Read, ReadPolicy};
use crate::registry;
use aac_core::{Cause, Failure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The switch's registry row (`logins-step3.json`).
pub const SWITCH_ROW: &str = "logins-switch";
/// The manifest's registry row (`disabled-rollback/manifest.json`).
pub const MANIFEST_ROW: &str = "logins-rollback";
/// The quarantine folder under the AAC private folder.
pub const FOLDER: &str = "disabled-rollback";
const MAX_LOGIN_FILE: u64 = 1024 * 1024;
const MAX_MOVES: usize = 256;

use crate::step3_switch::valid_stamp;
pub use crate::step3_switch::{CodexPin, Switch, valid_name};

/// What kind of login a moved file was.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// AAC's saved Codex copy, `<ccs>/codex-instances/<name>/auth.json`.
    CodexSaved,
    /// A Claude sign-in on this computer, `~/.claude/.credentials.json` or
    /// `~/.claude-t3/<profile>/.credentials.json`.
    ClaudeSignin,
}

impl Kind {
    /// The manifest spelling.
    pub fn word(self) -> &'static str {
        match self {
            Kind::CodexSaved => "codex-saved",
            Kind::ClaudeSignin => "claude-signin",
        }
    }
}

/// One moved file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Moved {
    /// `0001` ...: the file is `disabled-rollback/<id>.moved`.
    pub id: String,
    /// What it was.
    pub kind: Kind,
    /// The profile it belonged to (`default` for `~/.claude`).
    pub profile: String,
    /// Where it was (absolute).
    pub from: String,
    /// Its size in bytes.
    pub size: u64,
    /// 16 hex digits of its SHA-256: tells a restore that the file is the one that was moved.
    pub digest: String,
}

/// A moved file that restore never puts back, because its name belongs to another account now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetAside {
    /// The entry as it was moved: the file stays `disabled-rollback/<id>.moved`.
    pub moved: Moved,
    /// When the name was used for another account (UTC, seconds).
    pub at: String,
}

/// The quarantine record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    /// Always 1.
    pub version: u32,
    /// When the quarantine ran (UTC, seconds).
    pub at: String,
    /// The one command that puts everything back on this computer.
    pub restore: String,
    /// Every moved file.
    pub moved: Vec<Moved>,
    /// Moved files restore never puts back: their name belongs to another account now.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub set_aside: Vec<SetAside>,
}

fn moved_shape(m: &Moved) -> bool {
    m.id.len() == 4
        && m.id.bytes().all(|b| b.is_ascii_digit())
        && valid_name(&m.profile)
        && !m.from.is_empty()
        && m.from.len() <= 4096
        && m.digest.len() == 16
        && m.digest.bytes().all(|b| b.is_ascii_hexdigit())
}

impl Manifest {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let manifest: Self = serde_json::from_slice(bytes).ok()?;
        let ids: BTreeSet<&str> = manifest
            .moved
            .iter()
            .map(|m| m.id.as_str())
            .chain(
                manifest
                    .set_aside
                    .iter()
                    .map(|entry| entry.moved.id.as_str()),
            )
            .collect();
        (manifest.version == 1
            && valid_stamp(&manifest.at)
            && manifest.moved.len() + manifest.set_aside.len() <= MAX_MOVES
            && ids.len() == manifest.moved.len() + manifest.set_aside.len()
            && manifest.restore.len() <= 4096
            && manifest.moved.iter().all(moved_shape)
            && manifest
                .set_aside
                .iter()
                .all(|entry| moved_shape(&entry.moved) && valid_stamp(&entry.at)))
        .then_some(manifest)
    }
}

/// The computer's home and AAC private folder: every place this module may move from.
#[derive(Clone, Debug)]
pub struct Places {
    /// The user's home folder.
    pub home: PathBuf,
    /// The AAC private folder (`~/.ccs` or `CCS_HOME`).
    pub ccs: PathBuf,
}

impl Places {
    /// The quarantine folder.
    pub fn folder(&self) -> PathBuf {
        self.ccs.join(FOLDER)
    }

    /// AAC's saved Codex copy of profile `name`.
    pub fn codex_copy(&self, name: &str) -> Option<PathBuf> {
        valid_name(name).then(|| {
            self.ccs
                .join("codex-instances")
                .join(name)
                .join("auth.json")
        })
    }

    /// The Claude sign-in file of renewal profile `profile` on this computer.
    pub fn claude_signin(&self, profile: &str) -> Option<PathBuf> {
        if !valid_name(profile) {
            return None;
        }
        Some(if profile == "default" {
            self.home.join(".claude").join(".credentials.json")
        } else {
            self.home
                .join(".claude-t3")
                .join(profile)
                .join(".credentials.json")
        })
    }

    fn place(&self, kind: Kind, profile: &str) -> Option<PathBuf> {
        match kind {
            Kind::CodexSaved => self.codex_copy(profile),
            Kind::ClaudeSignin => self.claude_signin(profile),
        }
    }

    fn root(&self, kind: Kind) -> &Path {
        match kind {
            Kind::CodexSaved => &self.ccs,
            Kind::ClaudeSignin => &self.home,
        }
    }
}

fn refused(detail: &'static str) -> Failure {
    Failure::new(Cause::Refused, detail)
}

fn damaged(detail: &'static str) -> Failure {
    Failure::new(Cause::Damaged, detail)
}

fn private_policy(root: &Path, cap: u64) -> ReadPolicy<'_> {
    ReadPolicy::capped(cap)
        .mode(Mode::Private)
        .owner(Owner::Mine)
        .ancestors(Ancestors::NoLinkBelow(root))
}

fn single_link(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.nlink() == 1)
    }
    #[cfg(not(unix))]
    {
        std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
    }
}

fn digest(bytes: &[u8]) -> String {
    aac_core::sha256_hex(bytes)[..16].to_owned()
}

fn read_row(row_id: &str, ccs: &Path) -> Result<Option<Vec<u8>>, Failure> {
    let row = registry::row(row_id)?;
    let path = ccs.join(&row.path);
    match read::read(&path, &private_policy(ccs, row.max_bytes)) {
        Read::Absent => Ok(None),
        Read::Bytes(bytes, _) if single_link(&path) => Ok(Some(bytes)),
        _ => Err(refused("step 3 file is not private")),
    }
}

/// The switch on this computer: `None` when step 3 is not switched on. A file that is not
/// private or not valid is an error, never "off": callers show it as unavailable.
pub fn read_switch(ccs: &Path) -> Result<Option<Switch>, Failure> {
    match read_row(SWITCH_ROW, ccs)? {
        None => Ok(None),
        Some(bytes) => Switch::parse(&bytes)
            .map(Some)
            .ok_or_else(|| damaged("step 3 switch is not valid")),
    }
}

/// The quarantine record on this computer, when one is in place.
pub fn read_manifest(ccs: &Path) -> Result<Option<Manifest>, Failure> {
    match read_row(MANIFEST_ROW, ccs)? {
        None => Ok(None),
        Some(bytes) => Manifest::parse(&bytes)
            .map(Some)
            .ok_or_else(|| damaged("quarantine record is not valid")),
    }
}

fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>, Failure> {
    let mut bytes =
        serde_json::to_vec_pretty(value).map_err(|_| Failure::new(Cause::Bug, "step 3 encode"))?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn private_folder(path: &Path) -> Result<(), Failure> {
    private_folder_with(path, &mut || {})
}

fn private_folder_with(path: &Path, between: &mut dyn FnMut()) -> Result<(), Failure> {
    #[cfg(unix)]
    {
        use rustix::fs::{Mode, OFlags};
        use std::os::unix::fs::MetadataExt;
        let fd = rustix::fs::open(
            path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|_| refused("quarantine folder is not a folder"))?;
        let dir = std::fs::File::from(fd);
        let meta = dir.metadata()?;
        if !meta.is_dir() || meta.uid() != crate::path::uid() {
            return Err(refused("quarantine folder is not a folder"));
        }
        between();
        rustix::fs::fchmod(&dir, Mode::from_raw_mode(0o700)).map_err(std::io::Error::from)?;
    }
    #[cfg(not(unix))]
    {
        let _ = between;
        if !std::fs::symlink_metadata(path)?.is_dir() {
            return Err(refused("quarantine folder is not a folder"));
        }
    }
    Ok(())
}

fn sync_folder(path: &Path) {
    #[cfg(unix)]
    if let Ok(folder) = std::fs::File::open(path) {
        let _ = folder.sync_all();
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// One file to move: its kind and the profile it belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Planned {
    /// What it is.
    pub kind: Kind,
    /// Its profile (`default` for `~/.claude`).
    pub profile: String,
}

/// What a quarantine did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Quarantined {
    /// Moved into the quarantine folder.
    pub moved: Vec<Moved>,
    /// Asked for but not there: (kind, profile).
    pub absent: Vec<(Kind, String)>,
    /// Whether the switch was written.
    pub switched: bool,
}

/// Why a quarantine refused (nothing was moved).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// A quarantine is already in place: restore it first.
    AlreadyInPlace,
    /// A name is not a valid profile name.
    BadName(String),
    /// This file is a link, has a second hard link, belongs to another user or is too large.
    Unsafe(Kind, String),
    /// A move failed. Inverse moves were attempted; the recovery record keeps any entry not
    /// proved restored.
    MoveFailed(Kind, String),
    /// The folder, record or switch could not be written.
    Failure(Failure),
}

impl From<Failure> for Refused {
    fn from(value: Failure) -> Self {
        Refused::Failure(value)
    }
}

fn moved_path(places: &Places, id: &str) -> PathBuf {
    places.folder().join(format!("{id}.moved"))
}

fn moved_facts(places: &Places, id: &str) -> Option<(u64, String)> {
    let path = moved_path(places, id);
    let policy = ReadPolicy::capped(MAX_LOGIN_FILE)
        .owner(Owner::Mine)
        .ancestors(Ancestors::NoLinkBelow(&places.ccs));
    match read::read(&path, &policy) {
        Read::Bytes(bytes, _) if single_link(&path) => Some((bytes.len() as u64, digest(&bytes))),
        _ => None,
    }
}

fn undo_moves(
    places: &Places,
    manifest_store: &crate::OwnedStore,
    manifest: &Manifest,
    done: &[(Moved, PathBuf)],
) -> bool {
    undo_moves_with_probe(places, manifest_store, manifest, done, None)
}

fn undo_moves_with_probe(
    places: &Places,
    manifest_store: &crate::OwnedStore,
    manifest: &Manifest,
    done: &[(Moved, PathBuf)],
    probe: Option<&dyn Fn(&Path)>,
) -> bool {
    let mut still = Vec::new();
    for (m, from) in done.iter().rev() {
        let back = std::fs::symlink_metadata(from).is_err() && {
            if let Some(probe) = probe {
                probe(from);
            }
            publish_back(places, m, from)
        };
        if !back {
            still.push(m.clone());
        }
    }
    if still.is_empty() {
        return manifest_store.remove().is_ok();
    }
    let left = Manifest {
        moved: still,
        ..manifest.clone()
    };
    let _ = encode(&left).and_then(|bytes| manifest_store.write(&bytes));
    false
}

/// Move every planned file that exists into the quarantine folder, record it, then write the
/// switch (when given). An unsafe file leaves every file where it was and writes no record and no
/// switch. A failed move reverses every move it can; any entry whose inverse move fails stays
/// quarantined with its recovery record, never silently unrecorded.
pub fn quarantine(
    places: &Places,
    planned: &[Planned],
    switch: Option<&Switch>,
    at: &str,
    restore_command: &str,
) -> Result<Quarantined, Refused> {
    quarantine_with_probe(places, planned, switch, at, restore_command, None)
}

fn quarantine_with_probe(
    places: &Places,
    planned: &[Planned],
    switch: Option<&Switch>,
    at: &str,
    restore_command: &str,
    probe: Option<&dyn Fn(&Path)>,
) -> Result<Quarantined, Refused> {
    if !valid_stamp(at) || switch.is_some_and(|s| !s.valid()) {
        return Err(Refused::Failure(refused("invalid quarantine request")));
    }
    let manifest_store = registry::claim_as_agent(MANIFEST_ROW, &places.ccs, None)?;
    private_folder(&places.folder())?;
    let mut kept_aside: Vec<SetAside> = Vec::new();
    if let Some(record) = read_manifest(&places.ccs).map_err(Refused::Failure)? {
        if !record.moved.is_empty() {
            return Err(Refused::AlreadyInPlace);
        }
        kept_aside = record.set_aside;
    }
    let mut next: u32 = kept_aside
        .iter()
        .filter_map(|entry| entry.moved.id.parse::<u32>().ok())
        .max()
        .unwrap_or(0)
        + 1;
    let mut out = Quarantined::default();
    let mut moves: Vec<(Moved, PathBuf)> = Vec::new();
    for item in planned {
        let Some(from) = places.place(item.kind, &item.profile) else {
            return Err(Refused::BadName(item.profile.clone()));
        };
        if moves.iter().any(|(_, seen)| seen == &from) {
            continue;
        }
        let policy = ReadPolicy::capped(MAX_LOGIN_FILE)
            .owner(Owner::Mine)
            .ancestors(Ancestors::NoLinkBelow(places.root(item.kind)));
        match read::read(&from, &policy) {
            Read::Absent => out.absent.push((item.kind, item.profile.clone())),
            Read::Bytes(bytes, _) if single_link(&from) => {
                if moves.len() + kept_aside.len() >= MAX_MOVES {
                    return Err(Refused::Failure(refused("too many files")));
                }
                while kept_aside
                    .iter()
                    .any(|entry| entry.moved.id == format!("{next:04}"))
                    || std::fs::symlink_metadata(moved_path(places, &format!("{next:04}"))).is_ok()
                {
                    next += 1;
                }
                let id = format!("{next:04}");
                next += 1;
                moves.push((
                    Moved {
                        id,
                        kind: item.kind,
                        profile: item.profile.clone(),
                        from: from.to_string_lossy().into_owned(),
                        size: bytes.len() as u64,
                        digest: digest(&bytes),
                    },
                    from,
                ));
            }
            _ => return Err(Refused::Unsafe(item.kind, item.profile.clone())),
        }
    }
    if moves.is_empty() && switch.is_none() {
        return Ok(out);
    }
    let mut manifest = Manifest {
        version: 1,
        at: at.to_owned(),
        restore: restore_command.to_owned(),
        moved: moves.iter().map(|(m, _)| m.clone()).collect(),
        set_aside: kept_aside,
    };
    manifest_store.write(&encode(&manifest)?)?;
    let undo = |done: &[(Moved, PathBuf)], manifest: &Manifest| {
        undo_moves(places, &manifest_store, manifest, done)
    };
    for index in 0..moves.len() {
        let (kind, profile, id, from) = {
            let (m, from) = &moves[index];
            (m.kind, m.profile.clone(), m.id.clone(), from.clone())
        };
        let target = moved_path(places, &id);
        if let Some(probe) = probe {
            probe(&from);
        }
        if std::fs::symlink_metadata(&target).is_ok() || std::fs::rename(&from, &target).is_err() {
            undo(&moves[..index], &manifest);
            return Err(Refused::MoveFailed(kind, profile));
        }
        let Some((size, file_digest)) = moved_facts(places, &id) else {
            undo(&moves[..=index], &manifest);
            return Err(Refused::MoveFailed(kind, profile));
        };
        {
            let m = &mut moves[index].0;
            m.size = size;
            m.digest = file_digest;
        }
        manifest.moved = moves.iter().map(|(m, _)| m.clone()).collect();
        let written = encode(&manifest).and_then(|bytes| manifest_store.write(&bytes));
        if let Err(failure) = written {
            undo(&moves[..=index], &manifest);
            return Err(Refused::Failure(failure));
        }
        if let Some(parent) = from.parent() {
            sync_folder(parent);
        }
    }
    sync_folder(&places.folder());
    if let Some(switch) = switch {
        let written = registry::claim_as_agent(SWITCH_ROW, &places.ccs, None)
            .and_then(|store| encode(switch).and_then(|bytes| store.write(&bytes)));
        if let Err(failure) = written {
            undo(&moves, &manifest);
            return Err(Refused::Failure(failure));
        }
        out.switched = true;
    }
    out.moved = moves.into_iter().map(|(m, _)| m).collect();
    Ok(out)
}

/// Why one moved file stayed in the quarantine folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    /// A file is at the original place now (a newer sign-in); the old copy is not put over it.
    NewerThere,
    /// The quarantined file is missing.
    Missing,
    /// The quarantined file is not the one that was moved (size or digest differ), or not safe.
    Changed,
    /// The record names a place no login lives in; it is never written to.
    NotALoginPlace,
    /// The destination folder chain contains a link/reparse point or cannot be proved safe.
    UnsafeDestination,
    /// The move back failed.
    MoveFailed,
    /// A saved Codex copy whose profile is not on this computer's list any more.
    NotListed,
    /// A saved Codex copy on a computer whose Codex profile list is not there: nobody knows.
    NoCodexList,
    /// A saved Codex copy whose name was used again, so it is never put back.
    SetAside,
}

impl Kept {
    /// A plain reason.
    pub fn reason(self) -> &'static str {
        match self {
            Kept::NewerThere => "a newer file is at that place now; the old copy stays",
            Kept::Missing => "the quarantined copy is missing",
            Kept::Changed => "the quarantined copy is not the file that was moved",
            Kept::NotALoginPlace => "the record names a place that is not a login place",
            Kept::UnsafeDestination => {
                "the destination folder chain contains a link or is not safe"
            }
            Kept::MoveFailed => "the move back failed",
            Kept::NotListed => "that name is not on this computer's list any more",
            Kept::NoCodexList => "this computer has no Codex profile list",
            Kept::SetAside => "that name was used for another account, so it is never put back",
        }
    }
}

/// What a restore did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Restored {
    /// Put back (or already back).
    pub back: Vec<Moved>,
    /// Left in the quarantine folder, with why. The record keeps only these.
    pub kept: Vec<(Moved, Kept)>,
    /// Whether a switch was removed.
    pub switch_removed: bool,
}

fn reparse_point(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        let _ = meta;
        false
    }
}

fn destination_parent_clear(root: &Path, parent: &Path) -> bool {
    let Ok(rest) = parent.strip_prefix(root) else {
        return false;
    };
    let mut current = root.to_path_buf();
    for part in rest.components() {
        current.push(part.as_os_str());
        match std::fs::symlink_metadata(&current) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || reparse_point(&meta) || !meta.is_dir() {
                    return false;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return true,
            Err(_) => return false,
        }
    }
    true
}

fn publish_back(places: &Places, m: &Moved, from: &Path) -> bool {
    let Some(parent) = from.parent() else {
        return false;
    };
    move_back_below(
        places.root(m.kind),
        parent,
        &moved_path(places, &m.id),
        from,
        false,
    )
    .is_ok()
}

#[cfg(target_os = "linux")]
fn move_back_below(
    root: &Path,
    parent: &Path,
    source: &Path,
    dest: &Path,
    create: bool,
) -> std::io::Result<()> {
    use rustix::fs::{self, Mode, OFlags, RenameFlags};
    let flags = OFlags::RDONLY
        .union(OFlags::DIRECTORY)
        .union(OFlags::NOFOLLOW)
        .union(OFlags::CLOEXEC);
    let mut dir = fs::open(
        root,
        OFlags::RDONLY
            .union(OFlags::DIRECTORY)
            .union(OFlags::CLOEXEC),
        Mode::empty(),
    )?;
    let rest = parent
        .strip_prefix(root)
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "outside root"))?;
    for part in rest.components() {
        let name = part.as_os_str();
        dir = match fs::openat(&dir, name, flags, Mode::empty()) {
            Ok(next) => next,
            Err(rustix::io::Errno::NOENT) if create => {
                fs::mkdirat(&dir, name, Mode::from_raw_mode(0o700))?;
                fs::openat(&dir, name, flags, Mode::empty())?
            }
            Err(error) => return Err(error.into()),
        };
        let stat = fs::fstat(&dir)?;
        if rustix::fs::FileType::from_raw_mode(stat.st_mode) != rustix::fs::FileType::Directory {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotADirectory,
                "destination is not a folder",
            ));
        }
    }
    let leaf = dest.file_name().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "destination has no leaf")
    })?;
    fs::renameat_with(rustix::fs::CWD, source, &dir, leaf, RenameFlags::NOREPLACE)?;
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn move_back_below(
    root: &Path,
    parent: &Path,
    source: &Path,
    dest: &Path,
    create: bool,
) -> std::io::Result<()> {
    let _ = root;
    if !parent.is_dir() {
        if !create {
            return Err(std::io::ErrorKind::NotFound.into());
        }
        std::fs::create_dir_all(parent)?;
        owner_only_folder(parent)?;
    }
    std::fs::hard_link(source, dest)?;
    let _ = std::fs::remove_file(source);
    Ok(())
}

/// Put every quarantined file back where it was (never over a file that is there now), then
/// remove the switch, so the computer reads and renews as before step 3. A record that cannot be
/// read changes nothing. A saved Codex copy goes back only while its profile is still on this
/// computer's list and its name was never used again: the rest stay in the record, which says why,
/// so no login is ever written under a name that belongs to another account.
pub fn restore(places: &Places, at: &str) -> Result<Restored, Failure> {
    if !valid_stamp(at) {
        return Err(refused("restore needs a time"));
    }
    let manifest_store = registry::claim_as_agent(MANIFEST_ROW, &places.ccs, None)?;
    let manifest = read_manifest(&places.ccs)?;
    let listed = listed_codex(&places.ccs)?;
    let mut out = Restored::default();
    let mut aside: Vec<SetAside> = manifest
        .iter()
        .flat_map(|manifest| manifest.set_aside.iter().cloned())
        .collect();
    for entry in &aside {
        out.kept.push((entry.moved.clone(), Kept::SetAside));
    }
    for m in manifest.iter().flat_map(|manifest| manifest.moved.iter()) {
        match &listed {
            Listed::NoList if m.kind == Kind::CodexSaved => {
                out.kept.push((m.clone(), Kept::NoCodexList));
                continue;
            }
            Listed::Names(names) if m.kind == Kind::CodexSaved && !names.contains(&m.profile) => {
                aside.push(SetAside {
                    moved: m.clone(),
                    at: at.to_owned(),
                });
                out.kept.push((m.clone(), Kept::NotListed));
                continue;
            }
            _ => {}
        }
        let from = PathBuf::from(&m.from);
        if places.place(m.kind, &m.profile).as_deref() != Some(from.as_path()) {
            out.kept.push((m.clone(), Kept::NotALoginPlace));
            continue;
        }
        let source = moved_path(places, &m.id);
        let there = std::fs::symlink_metadata(&from).is_ok();
        let policy = private_policy(&places.ccs, MAX_LOGIN_FILE).mode(Mode::Any);
        let held = match read::read(&source, &policy) {
            Read::Absent => None,
            Read::Bytes(bytes, _) if single_link(&source) => Some(bytes),
            _ => {
                out.kept.push((m.clone(), Kept::Changed));
                continue;
            }
        };
        let Some(bytes) = held else {
            if there {
                out.back.push(m.clone());
            } else {
                out.kept.push((m.clone(), Kept::Missing));
            }
            continue;
        };
        if bytes.len() as u64 != m.size || digest(&bytes) != m.digest {
            out.kept.push((m.clone(), Kept::Changed));
            continue;
        }
        let Some(parent) = from.parent() else {
            out.kept.push((m.clone(), Kept::UnsafeDestination));
            continue;
        };
        if !destination_parent_clear(places.root(m.kind), parent) {
            out.kept.push((m.clone(), Kept::UnsafeDestination));
            continue;
        }
        if there {
            out.kept.push((m.clone(), Kept::NewerThere));
            continue;
        }
        if move_back_below(places.root(m.kind), parent, &source, &from, true).is_err() {
            out.kept.push((m.clone(), Kept::MoveFailed));
            continue;
        }
        if let Some(parent) = from.parent() {
            sync_folder(parent);
        }
        out.back.push(m.clone());
    }
    sync_folder(&places.folder());
    if std::fs::symlink_metadata(places.ccs.join(&registry::row(SWITCH_ROW)?.path)).is_ok() {
        registry::claim_as_agent(SWITCH_ROW, &places.ccs, None)?.remove()?;
        out.switch_removed = true;
    }
    match &manifest {
        Some(manifest) if !out.kept.is_empty() => {
            let left = Manifest {
                moved: out
                    .kept
                    .iter()
                    .filter(|(_, kept)| !matches!(kept, Kept::SetAside | Kept::NotListed))
                    .map(|(m, _)| m.clone())
                    .collect(),
                set_aside: aside,
                ..manifest.clone()
            };
            manifest_store.write(&encode(&left)?)?;
        }
        _ => {
            manifest_store.remove()?;
            drop(manifest_store);
            let folder = places.folder();
            let _ = std::fs::remove_file(folder.join("manifest.json.lock"));
            let _ = std::fs::remove_dir(&folder);
            let _ = std::fs::remove_file(places.ccs.join("logins-step3.json.lock"));
        }
    }
    Ok(out)
}

/// What this computer's Codex profile list says. A list that cannot be read stops a restore before
/// it moves anything, because it could not tell a freed name from a used one; a list that is not
/// there at all is not the same as an empty one, because nobody wrote down what is taken.
enum Listed {
    Names(BTreeSet<String>),
    NoList,
}

fn listed_codex(ccs: &Path) -> Result<Listed, Failure> {
    let path = ccs.join("codex-profiles.yaml");
    match std::fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Listed::NoList),
        Err(_) => return Err(damaged("the Codex profile list cannot be read")),
        Ok(_) => {}
    }
    crate::codex_registry::read(&path)
        .map(|registry| Listed::Names(registry.list().into_iter().map(str::to_owned).collect()))
        .ok_or_else(|| damaged("the Codex profile list is not valid"))
}

#[cfg(not(target_os = "linux"))]
fn owner_only_folder(folder: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use rustix::fs::{Mode, OFlags};
        use std::os::unix::fs::MetadataExt;
        let fd = rustix::fs::open(
            folder,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(std::io::Error::from)?;
        let dir = std::fs::File::from(fd);
        let meta = dir.metadata()?;
        if !meta.is_dir() || meta.uid() != crate::path::uid() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "login folder refused",
            ));
        }
        rustix::fs::fchmod(&dir, Mode::from_raw_mode(0o700)).map_err(std::io::Error::from)?;
    }
    #[cfg(not(unix))]
    let _ = folder;
    Ok(())
}

/// Why pinning a Codex account into an active Central Logins step 3 switch was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PinError {
    /// The profile name is not valid.
    BadName,
    /// The identity key or email is not valid.
    BadPin,
    /// Central Logins step 3 is not switched on (`logins-step3.json` is absent).
    Step3Off,
    /// The step 3 switch does not enable Codex identity pinning (`codex` is absent).
    CodexNotSwitched,
    /// The switch already holds the maximum number of pinned Codex profiles.
    TooMany,
    /// That profile name is already pinned in `logins-step3.json`.
    NameInUse,
    /// That Codex identity or email is already pinned under another profile name.
    DuplicateIdentity,
    /// The step 3 switch could not be read or written safely.
    Failure(Failure),
}

impl From<Failure> for PinError {
    fn from(value: Failure) -> Self {
        PinError::Failure(value)
    }
}

/// True when `value` is a 64 lowercase hexadecimal `codex-principal-v1` identity key.
pub fn valid_codex_identity(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// True when `value` is a valid non-empty ASCII email address for a Codex pin.
pub fn valid_codex_email(value: &str) -> bool {
    (3..=254).contains(&value.len())
        && value.contains('@')
        && value.bytes().all(|b| b.is_ascii_graphic())
}

fn switch_store_matches_ccs(ccs: &Path, store: &crate::OwnedStore) -> bool {
    let expected = ccs.join("logins-step3.json");
    if store.path() == expected {
        return true;
    }
    match (
        std::fs::canonicalize(ccs),
        store
            .path()
            .parent()
            .and_then(|parent| std::fs::canonicalize(parent).ok()),
        store.path().file_name(),
    ) {
        (Ok(canon_ccs), Some(canon_parent), Some(file_name)) => {
            canon_ccs == canon_parent && file_name == std::ffi::OsStr::new("logins-step3.json")
        }
        _ => false,
    }
}

/// Atomically add one Codex identity pin to an already-active Central Logins step 3 switch
/// (`logins-step3.json`), using a caller-held [`crate::OwnedStore`] lease on [`SWITCH_ROW`].
pub fn pin_codex_with(
    ccs: &Path,
    store: &crate::OwnedStore,
    name: &str,
    pin: CodexPin,
) -> Result<Switch, PinError> {
    if !switch_store_matches_ccs(ccs, store) {
        return Err(PinError::Failure(refused(
            "switch lease does not match the data root",
        )));
    }
    if !valid_name(name) || crate::codex_registry::profile_name_error(name).is_err() {
        return Err(PinError::BadName);
    }
    if !valid_codex_identity(&pin.identity) || !valid_codex_email(&pin.email) {
        return Err(PinError::BadPin);
    }
    let Some(mut switch) = read_switch(ccs)? else {
        return Err(PinError::Step3Off);
    };
    let Some(pins) = switch.codex.as_mut() else {
        return Err(PinError::CodexNotSwitched);
    };
    if pins.contains_key(name) {
        return Err(PinError::NameInUse);
    }
    if pins.len() >= 64 {
        return Err(PinError::TooMany);
    }
    if pins.values().any(|existing| {
        existing.identity == pin.identity || existing.email.eq_ignore_ascii_case(&pin.email)
    }) {
        return Err(PinError::DuplicateIdentity);
    }
    pins.insert(name.to_owned(), pin);
    if !switch.valid() {
        return Err(PinError::BadPin);
    }
    store.write(&encode(&switch)?)?;
    Ok(switch)
}

/// Claim [`SWITCH_ROW`] as the host agent and atomically add one Codex identity pin.
pub fn pin_codex_as_agent(ccs: &Path, name: &str, pin: CodexPin) -> Result<Switch, PinError> {
    let store = registry::claim_as_agent(SWITCH_ROW, ccs, None)?;
    pin_codex_with(ccs, &store, name, pin)
}

/// Atomically remove one Codex identity pin from an active step 3 switch using a caller-held
/// [`crate::OwnedStore`] lease on [`SWITCH_ROW`]. Returns `Ok(None)` when step 3 or the pin
/// was not present.
pub fn unpin_codex_with(
    ccs: &Path,
    store: &crate::OwnedStore,
    name: &str,
) -> Result<Option<Switch>, Failure> {
    if !switch_store_matches_ccs(ccs, store) {
        return Err(refused("switch lease does not match the data root"));
    }
    if !valid_name(name) {
        return Err(refused("profile name is not valid"));
    }
    let Some(mut switch) = read_switch(ccs)? else {
        return Ok(None);
    };
    let Some(pins) = switch.codex.as_mut() else {
        return Ok(None);
    };
    if pins.remove(name).is_none() {
        return Ok(None);
    }
    if !switch.valid() {
        return Err(damaged("step 3 switch is not valid"));
    }
    store.write(&encode(&switch)?)?;
    Ok(Some(switch))
}

/// True when `disabled-rollback/manifest.json` holds a `codex-saved` entry for `name` that restore
/// would still put back: a name used for another account is set aside and no longer counts.
pub fn has_quarantined_codex(ccs: &Path, name: &str) -> Result<bool, Failure> {
    let Some(manifest) = read_manifest(ccs)? else {
        return Ok(false);
    };
    Ok(manifest
        .moved
        .iter()
        .any(|entry| entry.kind == Kind::CodexSaved && entry.profile == name))
}

fn manifest_store_matches_ccs(ccs: &Path, store: &crate::OwnedStore) -> bool {
    let Ok(row) = registry::row(MANIFEST_ROW) else {
        return false;
    };
    let expected = ccs.join(&row.path);
    if store.path() == expected {
        return true;
    }
    match (
        std::fs::canonicalize(ccs),
        store
            .path()
            .parent()
            .and_then(|parent| std::fs::canonicalize(parent).ok()),
        store.path().file_name(),
    ) {
        (Ok(canon_ccs), Some(canon_parent), Some(file_name)) => {
            canon_ccs == canon_parent && expected.file_name() == Some(file_name)
        }
        _ => false,
    }
}

/// Take the saved Codex copies of `name` out of the list [`restore`] puts back, so the name can be
/// used for another account without its old login ever being written back under it. The files stay
/// where they are. Returns whether the record changed.
pub fn set_aside_codex(
    ccs: &Path,
    store: &crate::OwnedStore,
    name: &str,
    at: &str,
) -> Result<bool, Failure> {
    mark_set_aside(ccs, store, name, at, true)
}

/// Put the saved Codex copies of `name` back into the list [`restore`] puts back, for a step that
/// could not finish, but only while this computer's Codex profile list does not name `name`: a name
/// that is on the list, or a list that cannot be read, keeps the copy out of that list. Returns
/// whether the record changed.
pub fn resume_codex(ccs: &Path, store: &crate::OwnedStore, name: &str) -> Result<bool, Failure> {
    mark_set_aside(ccs, store, name, "", false)
}

fn mark_set_aside(
    ccs: &Path,
    store: &crate::OwnedStore,
    name: &str,
    at: &str,
    aside: bool,
) -> Result<bool, Failure> {
    if !manifest_store_matches_ccs(ccs, store) {
        return Err(refused("record lease does not match the data root"));
    }
    if !valid_name(name) {
        return Err(refused("a name is not a valid profile name"));
    }
    let Some(mut manifest) = read_manifest(ccs)? else {
        return Ok(false);
    };
    if aside {
        if !valid_stamp(at) {
            return Err(refused("set aside needs a time"));
        }
        let (taken, kept): (Vec<Moved>, Vec<Moved>) = std::mem::take(&mut manifest.moved)
            .into_iter()
            .partition(|entry| entry.kind == Kind::CodexSaved && entry.profile == name);
        manifest.moved = kept;
        for entry in &taken {
            manifest.set_aside.push(SetAside {
                moved: entry.clone(),
                at: at.to_owned(),
            });
        }
        if taken.is_empty() {
            return Ok(false);
        }
    } else {
        match listed_codex(ccs) {
            Ok(Listed::Names(names)) if !names.contains(name) => {}
            _ => return Ok(false),
        }
        let (taken, kept): (Vec<SetAside>, Vec<SetAside>) = std::mem::take(&mut manifest.set_aside)
            .into_iter()
            .partition(|entry| entry.moved.profile == name);
        manifest.set_aside = kept;
        if taken.is_empty() {
            return Ok(false);
        }
        manifest
            .moved
            .extend(taken.into_iter().map(|entry| entry.moved));
    }
    store.write(&encode(&manifest)?)?;
    Ok(true)
}

/// Claim [`SWITCH_ROW`] as the host agent and atomically remove one Codex identity pin.
pub fn unpin_codex_as_agent(ccs: &Path, name: &str) -> Result<Option<Switch>, Failure> {
    let store = registry::claim_as_agent(SWITCH_ROW, ccs, None)?;
    unpin_codex_with(ccs, &store, name)
}

/// Select the AAC private root with the dashboard's rules: an explicit root (the agent's
/// `--data-root`, like the dashboard CLI's `config_dir`) over `CCS_DIR` over legacy `CCS_HOME`
/// (`.ccs` appended) over the home's `.ccs`; empty values are skipped and relative selections
/// resolve lexically against the process current directory, following no symlink.
pub fn selected_ccs_root(
    home: &Path,
    environment: &BTreeMap<String, String>,
    explicit: Option<&str>,
) -> Result<PathBuf, Failure> {
    let direct = explicit
        .filter(|value| !value.is_empty())
        .or_else(|| {
            environment
                .get("CCS_DIR")
                .filter(|value| !value.is_empty())
                .map(String::as_str)
        })
        .map(PathBuf::from);
    let selected = direct.unwrap_or_else(|| {
        environment
            .get("CCS_HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.to_path_buf())
            .join(".ccs")
    });
    let base = if selected.is_absolute() {
        PathBuf::new()
    } else {
        std::env::current_dir()?
    };
    crate::path::node::resolve(&base, &selected)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    const AT: &str = "2026-11-27T18:00:00Z";
    const IDENTITY: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn temp_root() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        (dir, root)
    }

    fn places(dir: &Path) -> Places {
        let home = dir.join("home");
        let ccs = home.join(".ccs");
        std::fs::create_dir_all(&ccs).unwrap();
        listed(&ccs, &["work"]);
        Places { home, ccs }
    }

    fn listed(ccs: &Path, names: &[&str]) {
        let mut registry = crate::codex_registry::Registry::empty();
        for name in names {
            registry
                .create(
                    name,
                    "2026-11-01T00:00:00Z",
                    vec![(
                        "email".into(),
                        crate::codex_registry::Field::Str(format!("{name}@example.test")),
                    )],
                )
                .unwrap();
        }
        std::fs::write(
            ccs.join("codex-profiles.yaml"),
            crate::codex_registry::emit(&registry).unwrap(),
        )
        .unwrap();
    }

    fn quarantined_saved_login(root: &Path) -> Places {
        let p = places(root);
        private_file(
            &p.codex_copy("work").unwrap(),
            b"{\"tokens\":\"TESTONLY-codex\"}",
        );
        private_file(
            &p.claude_signin("default").unwrap(),
            b"{\"claudeAiOauth\":\"TESTONLY-default\"}",
        );
        let plan = vec![
            Planned {
                kind: Kind::CodexSaved,
                profile: "work".into(),
            },
            Planned {
                kind: Kind::ClaudeSignin,
                profile: "default".into(),
            },
        ];
        quarantine(&p, &plan, Some(&switch()), AT, "aac-agent --logins-restore").unwrap();
        p
    }

    fn private_file(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
    }

    fn switch() -> Switch {
        Switch {
            version: 1,
            since: AT.into(),
            codex: Some(BTreeMap::from([(
                "work".to_owned(),
                CodexPin {
                    identity: IDENTITY.into(),
                    email: "work@example.test".into(),
                },
            )])),
            claude_renewal_host: Some("ubuntu".into()),
        }
    }

    fn plan() -> Vec<Planned> {
        vec![
            Planned {
                kind: Kind::CodexSaved,
                profile: "work".into(),
            },
            Planned {
                kind: Kind::ClaudeSignin,
                profile: "default".into(),
            },
            Planned {
                kind: Kind::ClaudeSignin,
                profile: "party".into(),
            },
            Planned {
                kind: Kind::ClaudeSignin,
                profile: "gone".into(),
            },
        ]
    }

    #[test]
    fn quarantine_moves_never_deletes_and_one_restore_puts_everything_back() {
        let (_dir, root) = temp_root();
        let p = places(&root);
        let codex = p.codex_copy("work").unwrap();
        let claude = p.claude_signin("default").unwrap();
        let t3 = p.claude_signin("party").unwrap();
        private_file(&codex, b"{\"tokens\":\"TESTONLY-codex\"}");
        private_file(&claude, b"{\"claudeAiOauth\":\"TESTONLY-default\"}");
        private_file(&t3, b"{\"claudeAiOauth\":\"TESTONLY-party\"}");

        let done = quarantine(
            &p,
            &plan(),
            Some(&switch()),
            AT,
            "aac-agent --logins-restore",
        )
        .unwrap();
        assert_eq!(done.moved.len(), 3);
        assert_eq!(done.absent, vec![(Kind::ClaudeSignin, "gone".to_owned())]);
        assert!(done.switched);
        for path in [&codex, &claude, &t3] {
            assert!(!path.exists(), "{} still in place", path.display());
        }
        let folder = p.folder();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&folder).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700);
        }
        let mut names: Vec<_> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| !n.ends_with(".lock"))
            .collect();
        names.sort();
        assert_eq!(
            names,
            ["0001.moved", "0002.moved", "0003.moved", "manifest.json"]
        );
        let record = std::fs::read_to_string(folder.join("manifest.json")).unwrap();
        assert!(!record.contains("TESTONLY"), "no secret in the record");
        assert_eq!(read_switch(&p.ccs).unwrap(), Some(switch()));
        assert_eq!(read_manifest(&p.ccs).unwrap().unwrap().moved.len(), 3);
        assert_eq!(
            quarantine(&p, &plan(), None, AT, "x"),
            Err(Refused::AlreadyInPlace)
        );

        let back = restore(&p, "2026-11-27T18:00:00Z").unwrap();
        assert_eq!(back.back.len(), 3);
        assert!(back.kept.is_empty());
        assert!(back.switch_removed);
        assert_eq!(
            std::fs::read(&codex).unwrap(),
            b"{\"tokens\":\"TESTONLY-codex\"}"
        );
        assert_eq!(
            std::fs::read(&claude).unwrap(),
            b"{\"claudeAiOauth\":\"TESTONLY-default\"}"
        );
        assert_eq!(
            std::fs::read(&t3).unwrap(),
            b"{\"claudeAiOauth\":\"TESTONLY-party\"}"
        );
        assert_eq!(read_switch(&p.ccs).unwrap(), None);
        assert_eq!(read_manifest(&p.ccs).unwrap(), None);
        assert!(!folder.exists(), "the empty quarantine folder is gone");
        assert_eq!(
            restore(&p, "2026-11-27T18:00:00Z").unwrap(),
            Restored::default()
        );
    }

    #[test]
    fn quarantine_records_the_file_that_was_actually_moved() {
        let (_dir, root) = temp_root();
        let p = places(&root);
        let codex = p.codex_copy("work").unwrap();
        private_file(&codex, b"before-preflight");
        let replacement = b"replacement-before-rename";
        let probe = |path: &Path| private_file(path, replacement);
        let plan = [Planned {
            kind: Kind::CodexSaved,
            profile: "work".into(),
        }];

        let done = quarantine_with_probe(&p, &plan, None, AT, "restore", Some(&probe)).unwrap();
        assert_eq!(done.moved.len(), 1);
        assert_eq!(done.moved[0].size, replacement.len() as u64);
        assert_eq!(done.moved[0].digest, "3b941277fc8a46c1");
        let recorded = read_manifest(&p.ccs).unwrap().unwrap();
        assert_eq!(recorded.moved[0].size, replacement.len() as u64);
        assert_eq!(recorded.moved[0].digest, "3b941277fc8a46c1");
        let back = restore(&p, "2026-11-27T18:00:00Z").unwrap();
        assert!(back.kept.is_empty(), "{back:?}");
        assert_eq!(std::fs::read(&codex).unwrap(), replacement);
    }

    #[test]
    fn a_rewritten_quarantine_copy_is_never_restored() {
        let (_dir, root) = temp_root();
        let p = places(&root);
        let codex = p.codex_copy("work").unwrap();
        private_file(&codex, b"moved-as-is");
        let one = [Planned {
            kind: Kind::CodexSaved,
            profile: "work".into(),
        }];
        let done = quarantine(&p, &one, Some(&switch()), AT, "restore").unwrap();
        assert_eq!(done.moved.len(), 1);
        private_file(&moved_path(&p, &done.moved[0].id), b"tampered!!!");
        let back = restore(&p, "2026-11-27T18:00:00Z").unwrap();
        assert_eq!(back.back.len(), 0);
        assert_eq!(back.kept.len(), 1);
        assert_eq!(back.kept[0].1, Kept::Changed);
        assert!(
            !codex.exists(),
            "a rewritten quarantine copy must never be restored"
        );
        assert!(
            read_manifest(&p.ccs).unwrap().unwrap().moved.len() == 1,
            "the refused entry stays recorded, so nothing is lost"
        );
    }

    #[test]
    fn restore_never_writes_over_a_newer_file() {
        let (_dir, root) = temp_root();
        let p = places(&root);
        let codex = p.codex_copy("work").unwrap();
        let claude = p.claude_signin("party").unwrap();
        private_file(&codex, b"old-codex");
        private_file(&claude, b"old-claude");
        quarantine(&p, &plan(), Some(&switch()), AT, "restore").unwrap();
        private_file(&claude, b"newer-claude");
        let back = restore(&p, "2026-11-27T18:00:00Z").unwrap();
        assert_eq!(back.back.len(), 1);
        assert_eq!(back.kept.len(), 1);
        assert_eq!(back.kept[0].1, Kept::NewerThere);
        assert_eq!(std::fs::read(&claude).unwrap(), b"newer-claude");
        assert_eq!(std::fs::read(&codex).unwrap(), b"old-codex");
        assert_eq!(read_manifest(&p.ccs).unwrap().unwrap().moved.len(), 1);
        assert_eq!(read_switch(&p.ccs).unwrap(), None, "the switch goes off");
    }

    #[cfg(unix)]
    #[test]
    fn an_unsafe_file_moves_nothing() {
        let (_dir, root) = temp_root();
        let p = places(&root);
        let codex = p.codex_copy("work").unwrap();
        private_file(&codex, b"codex");
        let claude = p.claude_signin("party").unwrap();
        std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&codex, &claude).unwrap();
        assert_eq!(
            quarantine(&p, &plan(), Some(&switch()), AT, "restore"),
            Err(Refused::Unsafe(Kind::ClaudeSignin, "party".into()))
        );
        assert!(codex.exists());
        assert_eq!(read_manifest(&p.ccs).unwrap(), None);
        assert_eq!(read_switch(&p.ccs).unwrap(), None);
        std::fs::remove_file(&claude).unwrap();
        std::fs::hard_link(&codex, &claude).unwrap();
        assert_eq!(
            quarantine(&p, &plan(), None, AT, "restore"),
            Err(Refused::Unsafe(Kind::CodexSaved, "work".into()))
        );
        assert!(codex.exists() && claude.exists());
    }

    #[test]
    fn restore_writes_only_to_login_places() {
        let (_dir, root) = temp_root();
        let p = places(&root);
        private_file(&p.codex_copy("work").unwrap(), b"codex");
        quarantine(&p, &plan()[..1], None, AT, "restore").unwrap();
        let record = p.folder().join("manifest.json");
        let elsewhere = root.join("elsewhere");
        let json_text = |path: &Path| {
            let quoted = serde_json::to_string(&path.to_string_lossy()).unwrap();
            quoted.trim_matches('"').to_owned()
        };
        let text = std::fs::read_to_string(&record).unwrap().replace(
            &json_text(&p.codex_copy("work").unwrap()),
            &json_text(&elsewhere),
        );
        private_file(&record, text.as_bytes());
        let back = restore(&p, "2026-11-27T18:00:00Z").unwrap();
        assert_eq!(back.kept[0].1, Kept::NotALoginPlace);
        assert!(!elsewhere.exists());
    }

    #[test]
    fn a_bad_name_is_refused() {
        let (_dir, root) = temp_root();
        let p = places(&root);
        for bad in ["../x", ".hidden", "a/b", ""] {
            let plan = [Planned {
                kind: Kind::ClaudeSignin,
                profile: bad.into(),
            }];
            assert_eq!(
                quarantine(&p, &plan, None, AT, "restore"),
                Err(Refused::BadName(bad.into()))
            );
        }
    }

    #[test]
    fn a_damaged_switch_is_an_error_never_off() {
        let (_dir, root) = temp_root();
        let p = places(&root);
        private_file(&p.ccs.join("logins-step3.json"), b"{\"version\":2}");
        assert!(read_switch(&p.ccs).is_err());
        let mut bad = switch();
        bad.codex
            .as_mut()
            .unwrap()
            .get_mut("work")
            .unwrap()
            .identity = "short".into();
        assert!(!bad.valid());
    }
    #[test]
    fn a_linked_destination_folder_is_never_used() {
        let (_dir, root) = temp_root();
        let home = root.join("home");
        let places = Places {
            home: home.clone(),
            ccs: home.join(".ccs"),
        };
        let alpha = places.ccs.join("codex-instances/alpha");
        let beta = places.ccs.join("codex-instances/beta");
        std::fs::create_dir_all(&alpha).unwrap();
        std::fs::create_dir_all(&beta).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for path in [&places.home, &places.ccs] {
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
            }
        }
        std::fs::write(alpha.join("auth.json"), b"alpha-login").unwrap();
        std::fs::write(beta.join("auth.json"), b"beta-login").unwrap();
        listed(&places.ccs, &["alpha", "beta"]);
        let planned = vec![
            Planned {
                kind: Kind::CodexSaved,
                profile: "alpha".into(),
            },
            Planned {
                kind: Kind::CodexSaved,
                profile: "beta".into(),
            },
        ];
        let done = quarantine(&places, &planned, None, "2026-11-27T18:00:00Z", "restore").unwrap();
        assert_eq!(done.moved.len(), 2);
        std::fs::remove_dir(&alpha).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&beta, &alpha).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(&beta, &alpha).unwrap();

        let back = restore(&places, "2026-11-27T18:00:00Z").unwrap();
        let alpha_kept = back
            .kept
            .iter()
            .find(|(m, _)| m.profile == "alpha")
            .map(|(_, kept)| *kept);
        assert_eq!(alpha_kept, Some(Kept::UnsafeDestination));
        assert_eq!(
            std::fs::read(beta.join("auth.json")).unwrap(),
            b"beta-login"
        );
        assert!(
            places.folder().join("manifest.json").exists(),
            "the unsafe entry stays quarantined and recorded"
        );
        assert!(
            std::fs::symlink_metadata(&alpha)
                .unwrap()
                .file_type()
                .is_symlink(),
            "restore must not replace or follow the link"
        );
    }

    #[test]
    fn an_undo_never_replaces_a_file_that_came_back() {
        let (_dir, root) = temp_root();
        let home = root.join("home");
        let places = Places {
            ccs: home.join(".ccs"),
            home,
        };
        std::fs::create_dir_all(&places.ccs).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for path in [&places.home, &places.ccs] {
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
            }
        }
        std::fs::create_dir_all(places.folder()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(places.folder(), std::fs::Permissions::from_mode(0o700))
                .unwrap();
        }
        let moved = Moved {
            id: "0001".into(),
            kind: Kind::CodexSaved,
            profile: "alpha".into(),
            from: "codex-instances/alpha/auth.json".into(),
            size: 4,
            digest: digest(b"data"),
        };
        let manifest = Manifest {
            version: 1,
            at: "2026-11-27T18:00:00Z".into(),
            restore: "restore".into(),
            moved: vec![moved.clone()],
            set_aside: Vec::new(),
        };
        std::fs::write(moved_path(&places, &moved.id), b"data").unwrap();
        let store = crate::registry::claim_as_agent(MANIFEST_ROW, &places.ccs, None).unwrap();
        store.write(&encode(&manifest).unwrap()).unwrap();
        let back = places.ccs.join("codex-instances/alpha/auth.json");
        std::fs::create_dir_all(back.parent().unwrap()).unwrap();
        std::fs::write(&back, b"fresh-login").unwrap();
        assert!(!undo_moves(
            &places,
            &store,
            &manifest,
            &[(moved, back.clone())]
        ));
        assert_eq!(std::fs::read(&back).unwrap(), b"fresh-login");
        let kept = read_manifest(&places.ccs).unwrap().expect("record stays");
        assert_eq!(kept.moved.len(), 1);
    }

    #[test]
    fn an_undo_never_replaces_a_sign_in_that_arrives_after_its_preflight() {
        let (_dir, root) = temp_root();
        let home = root.join("home");
        let places = Places {
            ccs: home.join(".ccs"),
            home,
        };
        std::fs::create_dir_all(&places.ccs).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for path in [&places.home, &places.ccs] {
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
            }
        }
        std::fs::create_dir_all(places.folder()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(places.folder(), std::fs::Permissions::from_mode(0o700))
                .unwrap();
        }
        let moved = Moved {
            id: "0001".into(),
            kind: Kind::CodexSaved,
            profile: "alpha".into(),
            from: "codex-instances/alpha/auth.json".into(),
            size: 4,
            digest: digest(b"data"),
        };
        let manifest = Manifest {
            version: 1,
            at: "2026-11-27T18:00:00Z".into(),
            restore: "restore".into(),
            moved: vec![moved.clone()],
            set_aside: Vec::new(),
        };
        std::fs::write(moved_path(&places, &moved.id), b"data").unwrap();
        let store = crate::registry::claim_as_agent(MANIFEST_ROW, &places.ccs, None).unwrap();
        store.write(&encode(&manifest).unwrap()).unwrap();
        let back = places.ccs.join("codex-instances/alpha/auth.json");
        std::fs::create_dir_all(back.parent().unwrap()).unwrap();
        let arriving = |at: &Path| {
            assert_eq!(at, back.as_path());
            std::fs::write(at, b"renewed-login").unwrap();
        };
        assert!(!undo_moves_with_probe(
            &places,
            &store,
            &manifest,
            &[(moved.clone(), back.clone())],
            Some(&arriving)
        ));
        assert_eq!(std::fs::read(&back).unwrap(), b"renewed-login");
        assert_eq!(
            std::fs::read(moved_path(&places, &moved.id)).unwrap(),
            b"data"
        );
        let kept = read_manifest(&places.ccs).unwrap().expect("record stays");
        assert_eq!(kept.moved.len(), 1);
    }

    #[test]
    fn a_failed_undo_keeps_a_recovery_record_for_what_stays_quarantined() {
        let (_dir, root) = temp_root();
        let home = root.join("home");
        let places = Places {
            ccs: home.join(".ccs"),
            home,
        };
        std::fs::create_dir_all(&places.ccs).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for path in [&places.home, &places.ccs] {
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
            }
        }
        std::fs::create_dir_all(places.folder()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(places.folder(), std::fs::Permissions::from_mode(0o700))
                .unwrap();
        }
        let moved = Moved {
            id: "0001".into(),
            kind: Kind::CodexSaved,
            profile: "gone".into(),
            from: "codex-instances/gone/auth.json".into(),
            size: 4,
            digest: digest(b"data"),
        };
        let manifest = Manifest {
            version: 1,
            at: "2026-11-27T18:00:00Z".into(),
            restore: "restore".into(),
            moved: vec![moved.clone()],
            set_aside: Vec::new(),
        };
        std::fs::write(moved_path(&places, &moved.id), b"data").unwrap();
        let store = crate::registry::claim_as_agent(MANIFEST_ROW, &places.ccs, None).unwrap();
        store.write(&encode(&manifest).unwrap()).unwrap();
        let missing = places.ccs.join("codex-instances/gone/auth.json");
        assert!(!undo_moves(&places, &store, &manifest, &[(moved, missing)]));
        let kept = read_manifest(&places.ccs).unwrap().expect("record stays");
        assert_eq!(kept.moved.len(), 1);
        assert_eq!(kept.moved[0].profile, "gone");
    }

    #[test]
    fn the_agent_root_selector_matches_the_dashboard_rules() {
        let home = PathBuf::from(if cfg!(windows) {
            "C:/home"
        } else {
            "/home/test"
        });
        let mut env = BTreeMap::new();
        assert_eq!(
            selected_ccs_root(&home, &env, None).unwrap(),
            home.join(".ccs")
        );
        env.insert(
            "CCS_HOME".into(),
            if cfg!(windows) {
                "C:/legacy".into()
            } else {
                "/legacy".into()
            },
        );
        assert_eq!(
            selected_ccs_root(&home, &env, None).unwrap(),
            PathBuf::from(env["CCS_HOME"].clone()).join(".ccs")
        );
        env.insert(
            "CCS_DIR".into(),
            if cfg!(windows) {
                "D:/direct".into()
            } else {
                "/direct".into()
            },
        );
        assert_eq!(
            selected_ccs_root(&home, &env, None).unwrap(),
            PathBuf::from(env["CCS_DIR"].clone())
        );
        assert_eq!(
            selected_ccs_root(
                &home,
                &env,
                Some(if cfg!(windows) { "E:/cli" } else { "/cli" })
            )
            .unwrap(),
            PathBuf::from(if cfg!(windows) { "E:/cli" } else { "/cli" })
        );
    }

    #[cfg(unix)]
    #[test]
    fn private_folder_tightens_through_the_open_handle_not_a_swapped_link() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
        let (_dir, root) = temp_root();
        let quarantine = root.join("quarantine");
        std::fs::create_dir(&quarantine).expect("create quarantine");
        std::fs::set_permissions(&quarantine, std::fs::Permissions::from_mode(0o755))
            .expect("loosen quarantine");
        let elsewhere = root.join("elsewhere");
        std::fs::create_dir(&elsewhere).expect("create elsewhere");
        std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(0o755))
            .expect("loosen elsewhere");
        let moved = root.join("quarantine-moved");
        private_folder_with(&quarantine, &mut || {
            let _ = std::fs::rename(&quarantine, &moved);
            let _ = symlink(&elsewhere, &quarantine);
        })
        .expect("private_folder on real dir");
        assert_eq!(
            std::fs::symlink_metadata(&elsewhere).expect("meta").mode() & 0o777,
            0o755
        );
        assert_eq!(
            std::fs::symlink_metadata(&moved).expect("meta").mode() & 0o777,
            0o700
        );
    }

    #[cfg(all(unix, not(target_os = "linux")))]
    #[test]
    fn owner_only_folder_refuses_symlink_instead_of_chmodding_target() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
        let (_dir, root) = temp_root();
        let elsewhere = root.join("elsewhere");
        std::fs::create_dir(&elsewhere).expect("create elsewhere");
        std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(0o755))
            .expect("loosen elsewhere");
        let link = root.join("link");
        symlink(&elsewhere, &link).expect("symlink");
        assert!(owner_only_folder(&link).is_err());
        assert_eq!(
            std::fs::symlink_metadata(&elsewhere).expect("meta").mode() & 0o777,
            0o755
        );
    }

    #[test]
    fn pin_and_unpin_codex_updates_step3_switch_atomically() {
        let (_dir, root) = temp_root();
        let p = places(&root);
        let initial = switch();
        private_file(&p.ccs.join("logins-step3.json"), &encode(&initial).unwrap());

        let new_id = "f".repeat(64);
        let updated = pin_codex_as_agent(
            &p.ccs,
            "extra",
            CodexPin {
                identity: new_id.clone(),
                email: "extra@example.test".into(),
            },
        )
        .unwrap();
        let pins = updated.codex.as_ref().unwrap();
        assert_eq!(pins.len(), 2);
        assert_eq!(pins["extra"].identity, new_id);
        assert_eq!(pins["extra"].email, "extra@example.test");
        assert_eq!(read_switch(&p.ccs).unwrap(), Some(updated));

        assert_eq!(
            pin_codex_as_agent(
                &p.ccs,
                "extra",
                CodexPin {
                    identity: "e".repeat(64),
                    email: "other@example.test".into(),
                },
            ),
            Err(PinError::NameInUse)
        );
        assert_eq!(
            pin_codex_as_agent(
                &p.ccs,
                "extra2",
                CodexPin {
                    identity: new_id.clone(),
                    email: "other@example.test".into(),
                },
            ),
            Err(PinError::DuplicateIdentity)
        );
        assert_eq!(
            pin_codex_as_agent(
                &p.ccs,
                "extra2",
                CodexPin {
                    identity: "e".repeat(64),
                    email: "EXTRA@example.test".into(),
                },
            ),
            Err(PinError::DuplicateIdentity)
        );

        let after = unpin_codex_as_agent(&p.ccs, "extra").unwrap().unwrap();
        assert_eq!(after.codex.as_ref().unwrap().len(), 1);
        assert!(!after.codex.as_ref().unwrap().contains_key("extra"));
        assert_eq!(unpin_codex_as_agent(&p.ccs, "missing").unwrap(), None);
    }

    #[test]
    fn pin_codex_refuses_when_step3_is_off_or_damaged_or_invalid() {
        let (_dir, root) = temp_root();
        let p = places(&root);
        let pin = CodexPin {
            identity: "a".repeat(64),
            email: "new@example.test".into(),
        };
        assert_eq!(
            pin_codex_as_agent(&p.ccs, "newacct", pin.clone()),
            Err(PinError::Step3Off)
        );
        assert_eq!(
            pin_codex_as_agent(&p.ccs, "../bad", pin.clone()),
            Err(PinError::BadName)
        );
        assert_eq!(
            pin_codex_as_agent(
                &p.ccs,
                "newacct",
                CodexPin {
                    identity: "not-hex".into(),
                    email: "new@example.test".into(),
                },
            ),
            Err(PinError::BadPin)
        );
        private_file(&p.ccs.join("logins-step3.json"), b"not-json");
        assert!(matches!(
            pin_codex_as_agent(&p.ccs, "newacct", pin),
            Err(PinError::Failure(_))
        ));
    }

    #[test]
    fn quarantined_codex_name_is_detected_and_damaged_manifest_refuses() {
        #[cfg(unix)]
        use std::os::unix::fs::PermissionsExt;
        let (_dir, root) = temp_root();
        let p = places(&root);
        assert_eq!(has_quarantined_codex(&p.ccs, "work"), Ok(false));

        let manifest = Manifest {
            version: 1,
            at: "2026-11-29T22:41:20Z".into(),
            restore: "aac-agent --logins-restore".into(),
            moved: vec![Moved {
                id: "0001".into(),
                kind: Kind::CodexSaved,
                profile: "work".into(),
                from: p
                    .ccs
                    .join("codex-instances/work/auth.json")
                    .to_string_lossy()
                    .into_owned(),
                size: 12,
                digest: "a".repeat(16),
            }],
            set_aside: Vec::new(),
        };
        let manifest_path = p.ccs.join("disabled-rollback/manifest.json");
        std::fs::create_dir_all(manifest_path.parent().unwrap()).unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(
            manifest_path.parent().unwrap(),
            std::fs::Permissions::from_mode(0o700),
        )
        .unwrap();
        std::fs::write(
            &manifest_path,
            serde_json::to_vec_pretty(&manifest).unwrap(),
        )
        .unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&manifest_path, std::fs::Permissions::from_mode(0o600)).unwrap();

        assert_eq!(has_quarantined_codex(&p.ccs, "work"), Ok(true));
        assert_eq!(has_quarantined_codex(&p.ccs, "other"), Ok(false));

        std::fs::write(&manifest_path, b"not json").unwrap();
        assert!(has_quarantined_codex(&p.ccs, "work").is_err());
    }

    #[test]
    fn pin_and_unpin_refuse_mismatched_ccs_and_store_lease() {
        let (_dir_a, root_a) = temp_root();
        let (_dir_b, root_b) = temp_root();
        let pa = places(&root_a);
        let pb = places(&root_b);
        let make_switch = |email: &str, id: char| Switch {
            version: 1,
            since: "2026-11-29T22:41:20Z".into(),
            codex: Some(BTreeMap::from([(
                "work".into(),
                CodexPin {
                    identity: id.to_string().repeat(64),
                    email: email.into(),
                },
            )])),
            claude_renewal_host: Some("ubuntu".into()),
        };
        private_file(
            &pa.ccs.join("logins-step3.json"),
            &encode(&make_switch("a@example.test", 'a')).unwrap(),
        );
        private_file(
            &pb.ccs.join("logins-step3.json"),
            &encode(&make_switch("b@example.test", 'b')).unwrap(),
        );

        let store_b = registry::claim_as_agent(SWITCH_ROW, &pb.ccs, None).unwrap();
        let pin = CodexPin {
            identity: "c".repeat(64),
            email: "c@example.test".into(),
        };
        let pin_err = pin_codex_with(&pa.ccs, &store_b, "extra", pin).unwrap_err();
        assert!(matches!(pin_err, PinError::Failure(f) if f.cause == Cause::Refused));
        let unpin_err = unpin_codex_with(&pa.ccs, &store_b, "work").unwrap_err();
        assert_eq!(unpin_err.cause, Cause::Refused);

        let sw_a = read_switch(&pa.ccs).unwrap().unwrap().codex.unwrap();
        let sw_b = read_switch(&pb.ccs).unwrap().unwrap().codex.unwrap();
        assert!(sw_a.contains_key("work") && !sw_a.contains_key("extra"));
        assert!(sw_b.contains_key("work") && !sw_b.contains_key("extra"));
    }

    #[test]
    fn pin_codex_refuses_sixty_fifth_pin() {
        let (_dir, root) = temp_root();
        let p = places(&root);
        let mut pins = BTreeMap::new();
        for i in 0..64u8 {
            pins.insert(
                format!("acct-{i:02}"),
                CodexPin {
                    identity: format!("{i:02x}").repeat(32),
                    email: format!("acct-{i:02}@example.test"),
                },
            );
        }
        let sw = Switch {
            version: 1,
            since: "2026-11-29T22:41:20Z".into(),
            codex: Some(pins),
            claude_renewal_host: Some("ubuntu".into()),
        };
        private_file(&p.ccs.join("logins-step3.json"), &encode(&sw).unwrap());
        let err = pin_codex_as_agent(
            &p.ccs,
            "acct-64",
            CodexPin {
                identity: "ff".repeat(32),
                email: "acct-64@example.test".into(),
            },
        )
        .unwrap_err();
        assert_eq!(err, PinError::TooMany);
    }

    #[test]
    fn a_name_used_for_another_account_is_set_aside_and_never_put_back() {
        let (_dir, root) = temp_root();
        let p = quarantined_saved_login(&root);
        let codex = p.codex_copy("work").unwrap();
        let store = registry::claim_as_agent(MANIFEST_ROW, &p.ccs, None).unwrap();
        assert_eq!(
            set_aside_codex(&p.ccs, &store, "work", "2026-12-14T19:00:00Z"),
            Ok(true)
        );
        assert_eq!(has_quarantined_codex(&p.ccs, "work"), Ok(false));
        assert_eq!(
            set_aside_codex(&p.ccs, &store, "work", "2026-12-14T19:00:00Z"),
            Ok(false),
            "setting the same name aside twice changes nothing"
        );
        drop(store);

        let back = restore(&p, "2026-12-15T00:00:00Z").unwrap();
        assert_eq!(back.back.len(), 1, "the Claude sign-in comes back");
        assert_eq!(
            back.kept
                .iter()
                .filter(|(_, kept)| *kept == Kept::SetAside)
                .count(),
            1
        );
        assert!(
            !codex.exists(),
            "a used name never gets another account's login"
        );
        let left = read_manifest(&p.ccs).unwrap().unwrap();
        assert!(left.moved.is_empty());
        assert_eq!(left.set_aside.len(), 1);
        assert_eq!(left.set_aside[0].at, "2026-12-14T19:00:00Z");

        let again = restore(&p, "2026-12-16T00:00:00Z").unwrap();
        assert!(again.back.is_empty());
        assert_eq!(
            again.kept,
            vec![(left.set_aside[0].moved.clone(), Kept::SetAside)]
        );
        assert!(!codex.exists());
        assert!(p.folder().join("0001.moved").exists(), "the file stays put");
    }

    #[test]
    fn a_step_that_did_not_finish_takes_the_entry_back_only_while_the_list_does_not_name_it() {
        let (_dir, root) = temp_root();
        let p = quarantined_saved_login(&root);
        let store = registry::claim_as_agent(MANIFEST_ROW, &p.ccs, None).unwrap();
        assert_eq!(
            set_aside_codex(&p.ccs, &store, "work", "2026-12-14T19:00:00Z"),
            Ok(true)
        );

        listed(&p.ccs, &["work"]);
        assert_eq!(
            resume_codex(&p.ccs, &store, "work"),
            Ok(false),
            "the list names the account the failed step wrote, so the old login stays out of it"
        );
        let record = read_manifest(&p.ccs).unwrap().unwrap();
        assert!(
            !record
                .moved
                .iter()
                .any(|moved| moved.kind == Kind::CodexSaved && moved.profile == "work"),
            "the saved Codex login of that name is out of the restore list"
        );
        assert_eq!(record.set_aside.len(), 1);

        listed(&p.ccs, &[]);
        assert_eq!(resume_codex(&p.ccs, &store, "work"), Ok(true));
        let record = read_manifest(&p.ccs).unwrap().unwrap();
        assert!(
            record
                .moved
                .iter()
                .any(|moved| moved.kind == Kind::CodexSaved && moved.profile == "work"),
            "the entry is back in the restore list"
        );
        assert!(record.set_aside.is_empty());
    }

    #[test]
    fn a_record_that_holds_only_set_aside_entries_lets_step_three_go_on() {
        let (_dir, root) = temp_root();
        let p = quarantined_saved_login(&root);
        let second = p.claude_signin("second").unwrap();
        private_file(&second, b"{\"claudeAiOauth\":\"TESTONLY-second\"}");
        let plan = [Planned {
            kind: Kind::ClaudeSignin,
            profile: "second".into(),
        }];
        assert_eq!(
            quarantine(&p, &plan, None, "2026-12-14T00:00:00Z", "restore"),
            Err(Refused::AlreadyInPlace),
            "a record that still holds a login refuses another step 3"
        );

        let held = Moved {
            id: "0001".into(),
            kind: Kind::CodexSaved,
            profile: "work".into(),
            from: p.codex_copy("work").unwrap().to_string_lossy().into_owned(),
            size: 10,
            digest: "f".repeat(16),
        };
        let record = Manifest {
            version: 1,
            at: AT.into(),
            restore: "aac-agent --logins-restore".into(),
            moved: Vec::new(),
            set_aside: vec![SetAside {
                moved: held,
                at: "2026-12-14T19:00:00Z".into(),
            }],
        };
        let store = registry::claim_as_agent(MANIFEST_ROW, &p.ccs, None).unwrap();
        store.write(&encode(&record).unwrap()).unwrap();
        drop(store);

        let done = quarantine(&p, &plan, None, "2026-12-18T00:00:00Z", "restore").unwrap();
        assert_eq!(done.moved.len(), 1);
        assert_eq!(
            done.moved[0].id, "0003",
            "a number an entry holds or whose file is in the folder is skipped"
        );
        let after = read_manifest(&p.ccs).unwrap().unwrap();
        assert_eq!(after.set_aside.len(), 1, "the set-aside entry is kept");
        assert_eq!(after.set_aside[0].moved.id, "0001");
        assert_eq!(after.moved.len(), 1);
        assert_eq!(after.moved[0].id, "0003");
        assert!(!second.exists());
        assert!(p.folder().join("0003.moved").exists());
    }

    #[test]
    fn a_computer_without_a_codex_list_sets_nothing_aside_for_good() {
        let (_dir, root) = temp_root();
        let p = quarantined_saved_login(&root);
        let codex = p.codex_copy("work").unwrap();
        std::fs::remove_file(p.ccs.join("codex-profiles.yaml")).unwrap();

        let back = restore(&p, "2026-12-15T00:00:00Z").unwrap();
        assert_eq!(back.back.len(), 1, "the Claude sign-in comes back");
        assert_eq!(
            back.kept
                .iter()
                .find(|(moved, _)| moved.profile == "work")
                .map(|(_, kept)| *kept),
            Some(Kept::NoCodexList)
        );
        assert!(!codex.exists());
        let left = read_manifest(&p.ccs).unwrap().unwrap();
        assert_eq!(left.moved.len(), 1, "the login stays in the restore list");
        assert!(
            left.set_aside.is_empty(),
            "nobody knows the names, so nothing is set aside"
        );
        assert!(p.folder().join("0001.moved").exists());

        listed(&p.ccs, &[]);
        let again = restore(&p, "2026-12-16T00:00:00Z").unwrap();
        assert_eq!(
            again
                .kept
                .iter()
                .find(|(moved, _)| moved.profile == "work")
                .map(|(_, kept)| *kept),
            Some(Kept::NotListed),
            "a list that is there and empty still sets the name aside"
        );
        assert_eq!(read_manifest(&p.ccs).unwrap().unwrap().set_aside.len(), 1);

        let before = std::fs::read(p.ccs.join("disabled-rollback/manifest.json")).unwrap();
        std::fs::write(p.ccs.join("codex-profiles.yaml"), b"not a list\n").unwrap();
        assert!(
            restore(&p, "2026-12-17T00:00:00Z").is_err(),
            "a damaged list refuses and changes nothing"
        );
        assert_eq!(
            std::fs::read(p.ccs.join("disabled-rollback/manifest.json")).unwrap(),
            before
        );
    }

    #[test]
    fn a_saved_login_of_a_name_that_left_the_list_stays_and_is_never_put_back() {
        let (_dir, root) = temp_root();
        let p = quarantined_saved_login(&root);
        let codex = p.codex_copy("work").unwrap();
        listed(&p.ccs, &[]);
        let back = restore(&p, "2026-12-15T00:00:00Z").unwrap();
        assert_eq!(back.back.len(), 1, "the Claude sign-in still comes back");
        assert_eq!(
            back.kept
                .iter()
                .find(|(moved, _)| moved.profile == "work")
                .map(|(_, kept)| *kept),
            Some(Kept::NotListed)
        );
        assert!(!codex.exists());
        assert_eq!(
            has_quarantined_codex(&p.ccs, "work"),
            Ok(false),
            "the name is free for another account"
        );
        assert_eq!(read_manifest(&p.ccs).unwrap().unwrap().set_aside.len(), 1);

        listed(&p.ccs, &["work"]);
        let again = restore(&p, "2026-12-16T00:00:00Z").unwrap();
        assert!(
            again.back.is_empty(),
            "a name that comes back on the list does not take the old login back"
        );
        assert!(!codex.exists());
    }

    #[test]
    fn an_older_version_refuses_a_record_that_holds_a_set_aside_entry() {
        #[derive(serde::Deserialize, serde::Serialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct OlderRecord {
            version: u32,
            at: String,
            restore: String,
            moved: Vec<Moved>,
        }
        let old = OlderRecord {
            version: 1,
            at: AT.into(),
            restore: "aac-agent --logins-restore".into(),
            moved: vec![Moved {
                id: "0001".into(),
                kind: Kind::CodexSaved,
                profile: "work".into(),
                from: "/home/person/.ccs/codex-instances/work/auth.json".into(),
                size: 10,
                digest: "f".repeat(16),
            }],
        };
        let old_bytes = serde_json::to_vec_pretty(&old).unwrap();
        assert!(
            Manifest::parse(&old_bytes).is_some(),
            "a record written before the set-aside list is still read"
        );
        assert_eq!(
            serde_json::to_vec_pretty(&Manifest::parse(&old_bytes).unwrap()).unwrap(),
            old_bytes,
            "a record with nothing set aside is written exactly as before, so the way back stays open"
        );

        let mut manifest = Manifest::parse(&old_bytes).unwrap();
        manifest.set_aside.push(SetAside {
            moved: manifest.moved[0].clone(),
            at: "2026-12-14T19:00:00Z".into(),
        });
        manifest.moved.clear();
        let new_bytes = serde_json::to_vec_pretty(&manifest).unwrap();
        assert!(Manifest::parse(&new_bytes).is_some());
        assert!(
            serde_json::from_slice::<OlderRecord>(&new_bytes).is_err(),
            "an older version refuses the record, so it puts nothing back"
        );
    }
}
