use crate::{public_auth::storage, signin_callbacks};
use aac_core::signin::ErrorCode;
use aac_files::{
    codex_identity::{self, Identity},
    codex_registry::{self, Field, Meta, Registry},
    login_rollback::{self, CodexPin, MANIFEST_ROW, PinError, SWITCH_ROW},
    profile_staging,
    profile_writes::{CodexLease, LoginInstallError},
    read,
    registry::Owners,
};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub(super) fn home() -> Option<PathBuf> {
    Some(std::env::home_dir()?.canonicalize().ok()?.join(".codex"))
}

fn auth(root: &Path, profile: &str) -> PathBuf {
    root.join("codex-instances").join(profile).join("auth.json")
}

pub(super) fn registry(root: &Path) -> Result<Registry, ErrorCode> {
    let file = root.join("codex-profiles.yaml");
    match read::entry_exists(&file) {
        Ok(false) => Ok(Registry::empty()),
        Ok(true) => codex_registry::read(&file).ok_or(ErrorCode::WriteFailed),
        Err(_) => Err(ErrorCode::WriteFailed),
    }
}

pub(super) fn name_in_use(root: &Path, name: &str, registry: &Registry) -> bool {
    if registry.has(name) {
        return true;
    }
    let folder = root.join("codex-instances").join(name);
    match std::fs::symlink_metadata(&folder) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => true,
        Ok(meta) => {
            if !meta.is_dir() || meta.file_type().is_symlink() {
                return true;
            }
            read::entry_exists(&folder.join("auth.json")).unwrap_or(true)
        }
    }
}

pub(super) fn prepare(root: &Path, job_id: &str, cli: &Path) -> Result<Value, ErrorCode> {
    let env: Map<String, Value> = std::env::vars_os()
        .filter_map(|(name, value)| {
            Some((
                name.into_string().ok()?,
                Value::String(value.into_string().ok()?),
            ))
        })
        .collect();
    let shared = home().ok_or(ErrorCode::WriteFailed)?.join("config.toml");
    let staging = format!(".staging-{job_id}");
    let prepared = signin_callbacks::codex_prepare(
        root,
        &staging,
        &shared,
        cli.to_str().ok_or(ErrorCode::ToolMissing)?,
        &Value::Object(env),
    )
    .filter(|reply| reply["status"] == "ok")
    .ok_or(ErrorCode::WriteFailed)?;
    Ok(prepared["command"].clone())
}

pub(super) fn cleanup(root: &Path, job_id: &str) {
    let _ = profile_staging::cleanup(root, &format!(".staging-{job_id}"));
}

pub(super) fn install(
    root: &Path,
    job_id: &str,
    name: &str,
    add: bool,
    stamp: &str,
    stopped: impl Fn() -> bool,
) -> Result<Identity, ErrorCode> {
    let staging = format!(".staging-{job_id}");
    let path = auth(root, &staging);
    let (fresh, bytes) = codex_identity::read_login(&path, true).ok_or(ErrorCode::WriteFailed)?;
    let home = home().ok_or(ErrorCode::WriteFailed)?;
    let activation = CodexLease::activation(&home).map_err(|_| ErrorCode::WriteFailed)?;
    let metadata = CodexLease::registry(root).map_err(|_| ErrorCode::WriteFailed)?;
    let mut registry = registry(root)?;
    if add {
        let quarantined = login_rollback::has_quarantined_codex(root, name).unwrap_or(true);
        if registry.profiles.len() >= 16 || name_in_use(root, name, &registry) || quarantined {
            return Err(ErrorCode::WriteFailed);
        }
    } else {
        let saved =
            codex_identity::read_login(&auth(root, name), false).map(|(identity, _)| identity);
        let profile = registry.get(name).ok_or(ErrorCode::WriteFailed)?;
        if !codex_identity::same_codex_identity(
            saved.as_ref(),
            word(profile, "email"),
            word(profile, "account_id"),
            &fresh,
        ) {
            return Err(ErrorCode::IdentityMismatch);
        }
    }
    for (other, meta) in &registry.profiles {
        if other == name {
            continue;
        }
        let saved =
            codex_identity::read_login(&auth(root, other), false).map(|(identity, _)| identity);
        if codex_identity::same_text(
            saved
                .as_ref()
                .map(|identity| identity.email.as_str())
                .or(word(meta, "email")),
            Some(&fresh.email),
        ) {
            return Err(ErrorCode::DuplicateIdentity);
        }
    }
    if stopped() {
        return Err(ErrorCode::Timeout);
    }
    if add {
        let (_, rechecked) =
            codex_identity::read_login(&path, true).ok_or(ErrorCode::WriteFailed)?;
        if rechecked != bytes || stopped() {
            return Err(ErrorCode::WriteFailed);
        }
        registry
            .create(name, stamp, display_fields(&fresh))
            .map_err(|_| ErrorCode::WriteFailed)?;
        let next = codex_registry::emit(&registry).ok_or(ErrorCode::WriteFailed)?;
        let folder = root.join("codex-instances").join(name);
        let signed_in = match std::fs::symlink_metadata(&folder) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(_) => return Err(ErrorCode::WriteFailed),
            Ok(meta) => {
                if !meta.is_dir() || meta.file_type().is_symlink() {
                    return Err(ErrorCode::WriteFailed);
                }
                true
            }
        };
        let filled = if signed_in {
            Some(
                activation
                    .writer()
                    .codex_fill(root, &home, &staging, name)
                    .map_err(|_| ErrorCode::WriteFailed)?,
            )
        } else {
            activation
                .writer()
                .codex_move(root, &home, &staging, name)
                .map_err(|_| ErrorCode::WriteFailed)?;
            None
        };
        if metadata
            .writer()
            .codex_metadata(root, next.as_bytes())
            .is_err()
        {
            let undo = match filled {
                Some(moved) => activation
                    .writer()
                    .codex_unfill(root, &home, name, &staging, moved),
                None => activation.writer().codex_move(root, &home, name, &staging),
            };
            let _ = undo;
            return Err(ErrorCode::WriteFailed);
        }
        return Ok(fresh);
    }
    let live = home.join("auth.json");
    let live_identity = codex_identity::read_login(&live, false).map(|(identity, _)| identity);
    let saved_live = codex_identity::saved_login_is_live_checked(&live, &auth(root, name))
        .ok_or(ErrorCode::WriteFailed)?;
    let remains_live = live_identity.as_ref().is_some_and(|current| {
        codex_identity::same_codex_identity(Some(current), None, None, &fresh)
    });
    if saved_live && !remains_live {
        return Err(ErrorCode::IdentityMismatch);
    }
    if stopped() {
        return Err(ErrorCode::Timeout);
    }
    activation
        .writer()
        .codex_login(root, &home, name, remains_live, &bytes)
        .map_err(|error| match error {
            LoginInstallError::LiveNotUpdated => ErrorCode::LiveLoginNotUpdated,
            LoginInstallError::Refused => ErrorCode::WriteFailed,
        })?;
    let mut fields = vec![("last_used".into(), Field::Str(stamp.into()))];
    fields.extend(display_fields(&fresh));
    if registry.update(name, fields).is_ok()
        && let Some(next) = codex_registry::emit(&registry)
    {
        let _ = metadata.writer().codex_metadata(root, next.as_bytes());
    }
    Ok(fresh)
}

fn word<'a>(meta: &'a Meta, key: &str) -> Option<&'a str> {
    meta.iter()
        .find(|(name, _)| name == key)
        .and_then(|(_, value)| {
            if let Field::Str(text) = value {
                Some(text.as_str())
            } else {
                None
            }
        })
}

fn display_fields(identity: &Identity) -> Meta {
    let mut fields = vec![
        ("email".into(), Field::Str(identity.email.clone())),
        (
            "plan_type".into(),
            identity.plan.clone().map_or(Field::Null, Field::Str),
        ),
    ];
    if let Some(id) = &identity.account_id {
        fields.push(("account_id".into(), Field::Str(id.clone())));
    }
    fields
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PinRollbackState {
    Unpinned,
    StillPinned,
    Unknown,
}

impl PinRollbackState {
    pub(super) fn word(self) -> &'static str {
        match self {
            Self::Unpinned => "unpinned",
            Self::StillPinned => "stillPinned",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RemoveRollbackState {
    Unpinned,
    Restored,
    Unknown,
}

impl RemoveRollbackState {
    pub(super) fn word(self) -> &'static str {
        match self {
            Self::Unpinned => "unpinned",
            Self::Restored => "restored",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RemoveError {
    Missing,
    Active,
    Default,
    Last,
    Busy,
    Running,
    Stale,
    Failed,
    RollbackFailed(RemoveRollbackState),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step3State {
    Off,
    Active,
    Damaged,
}

pub(super) fn step3_state(root: &Path) -> Step3State {
    match login_rollback::read_switch(root) {
        Ok(Some(switch)) if switch.codex.is_some() => Step3State::Active,
        Ok(_) => Step3State::Off,
        Err(_) => Step3State::Damaged,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Step3PinError {
    BadName,
    BadPin,
    Step3Off,
    Damaged,
    RollbackRecordDamaged,
    RegistryUnavailable,
    Busy,
    TooMany,
    NameInUse,
    QuarantinedName,
    DuplicateIdentity(Option<String>),
    WriteFailed,
    RollbackFailed(PinRollbackState),
}

fn pin_error_to_step3(err: PinError) -> Step3PinError {
    match err {
        PinError::BadName => Step3PinError::BadName,
        PinError::BadPin => Step3PinError::BadPin,
        PinError::Step3Off | PinError::CodexNotSwitched => Step3PinError::Step3Off,
        PinError::TooMany => Step3PinError::TooMany,
        PinError::NameInUse => Step3PinError::NameInUse,
        PinError::DuplicateIdentity => Step3PinError::DuplicateIdentity(None),
        PinError::Failure(failure) => match failure.cause {
            aac_core::Cause::Busy => Step3PinError::Busy,
            aac_core::Cause::Damaged => Step3PinError::Damaged,
            _ => Step3PinError::WriteFailed,
        },
    }
}

pub(super) fn pin_step3(
    root: &Path,
    owners: &Owners,
    name: &str,
    identity: &str,
    email: &str,
    plan: Option<&str>,
    stamp: &str,
) -> Result<(), Step3PinError> {
    pin_step3_ops(
        root,
        owners,
        name,
        identity,
        email,
        plan,
        stamp,
        |metadata, ccs, bytes| metadata.writer().codex_metadata(ccs, bytes),
        login_rollback::pin_codex_with,
        login_rollback::unpin_codex_with,
    )
}

#[allow(clippy::too_many_arguments)]
fn pin_step3_ops<FReg, FPin, FUnpin>(
    root: &Path,
    owners: &Owners,
    name: &str,
    identity: &str,
    email: &str,
    plan: Option<&str>,
    stamp: &str,
    mut write_registry: FReg,
    mut write_pin: FPin,
    mut unpin_fn: FUnpin,
) -> Result<(), Step3PinError>
where
    FReg: FnMut(&CodexLease, &Path, &[u8]) -> std::io::Result<()>,
    FPin: FnMut(
        &Path,
        &aac_files::OwnedStore,
        &str,
        CodexPin,
    ) -> Result<login_rollback::Switch, PinError>,
    FUnpin: FnMut(
        &Path,
        &aac_files::OwnedStore,
        &str,
    ) -> Result<Option<login_rollback::Switch>, aac_core::Failure>,
{
    if !login_rollback::valid_name(name) || codex_registry::profile_name_error(name).is_err() {
        return Err(Step3PinError::BadName);
    }
    if !login_rollback::valid_codex_identity(identity) || !login_rollback::valid_codex_email(email)
    {
        return Err(Step3PinError::BadPin);
    }
    let metadata = CodexLease::registry(root).map_err(|err| {
        if err.kind() == std::io::ErrorKind::WouldBlock {
            Step3PinError::Busy
        } else {
            Step3PinError::WriteFailed
        }
    })?;
    let rows = aac_files::registry::rows().map_err(|_| Step3PinError::WriteFailed)?;
    let manifest_store = owners
        .claim(rows, MANIFEST_ROW, root, None)
        .map_err(|failure| match failure.cause {
            aac_core::Cause::Busy => Step3PinError::Busy,
            aac_core::Cause::Damaged => Step3PinError::RollbackRecordDamaged,
            _ => Step3PinError::WriteFailed,
        })?;
    let switch_store =
        owners
            .claim(rows, SWITCH_ROW, root, None)
            .map_err(|failure| match failure.cause {
                aac_core::Cause::Busy => Step3PinError::Busy,
                aac_core::Cause::Damaged => Step3PinError::Damaged,
                _ => Step3PinError::WriteFailed,
            })?;
    let mut current = registry(root).map_err(|_| Step3PinError::RegistryUnavailable)?;
    if current.profiles.len() >= 16 {
        return Err(Step3PinError::TooMany);
    }
    if name_in_use(root, name, &current) {
        return Err(Step3PinError::NameInUse);
    }
    for (_, meta) in &current.profiles {
        if codex_identity::same_text(word(meta, "email"), Some(email)) {
            return Err(Step3PinError::DuplicateIdentity(None));
        }
    }
    let switch = login_rollback::read_switch(root)
        .map_err(|failure| match failure.cause {
            aac_core::Cause::Busy => Step3PinError::Busy,
            aac_core::Cause::Damaged => Step3PinError::Damaged,
            _ => Step3PinError::WriteFailed,
        })?
        .ok_or(Step3PinError::Step3Off)?;
    let Some(pins) = switch.codex.as_ref() else {
        return Err(Step3PinError::Step3Off);
    };
    let aside = match login_rollback::has_quarantined_codex(root, name) {
        Ok(true) if pins.contains_key(name) => return Err(Step3PinError::QuarantinedName),
        Ok(true) => true,
        Ok(false) => false,
        Err(_) => return Err(Step3PinError::RollbackRecordDamaged),
    };
    let repair = match pins.get(name) {
        Some(existing)
            if existing.identity == identity && existing.email.eq_ignore_ascii_case(email) =>
        {
            true
        }
        Some(_) => return Err(Step3PinError::NameInUse),
        None => {
            if let Some((other_name, _)) = pins.iter().find(|(_, existing)| {
                existing.identity == identity || existing.email.eq_ignore_ascii_case(email)
            }) {
                return Err(Step3PinError::DuplicateIdentity(Some(other_name.clone())));
            }
            if pins.len() >= 64 {
                return Err(Step3PinError::TooMany);
            }
            false
        }
    };
    let prior = codex_registry::emit(&current).ok_or(Step3PinError::WriteFailed)?;
    let fields = vec![
        ("email".into(), Field::Str(email.to_owned())),
        (
            "plan_type".into(),
            plan.map_or(Field::Null, |p| Field::Str(p.to_owned())),
        ),
    ];
    current
        .create(name, stamp, fields)
        .map_err(|_| Step3PinError::WriteFailed)?;
    let next = codex_registry::emit(&current).ok_or(Step3PinError::WriteFailed)?;
    let resumed = |error: Step3PinError| -> Step3PinError {
        if aside {
            let _ = login_rollback::resume_codex(root, &manifest_store, name);
        }
        error
    };
    if aside
        && let Err(failure) = login_rollback::set_aside_codex(root, &manifest_store, name, stamp)
    {
        return Err(match failure.cause {
            aac_core::Cause::Busy => Step3PinError::Busy,
            aac_core::Cause::Damaged => Step3PinError::RollbackRecordDamaged,
            _ => Step3PinError::WriteFailed,
        });
    }
    write_registry(&metadata, root, next.as_bytes())
        .map_err(|_| resumed(Step3PinError::WriteFailed))?;
    if repair {
        return Ok(());
    }
    let pin = CodexPin {
        identity: identity.to_owned(),
        email: email.to_owned(),
    };
    if let Err(err) = write_pin(root, &switch_store, name, pin) {
        let mapped = pin_error_to_step3(err);
        match login_rollback::read_switch(root) {
            Ok(Some(sw))
                if sw
                    .codex
                    .as_ref()
                    .is_some_and(|existing_pins| existing_pins.contains_key(name)) =>
            {
                if unpin_fn(root, &switch_store, name).is_err() {
                    match login_rollback::read_switch(root) {
                        Ok(Some(after_unpin))
                            if after_unpin
                                .codex
                                .as_ref()
                                .is_some_and(|p| p.contains_key(name)) =>
                        {
                            return Err(resumed(Step3PinError::RollbackFailed(
                                PinRollbackState::StillPinned,
                            )));
                        }
                        Err(_) => {
                            return Err(resumed(Step3PinError::RollbackFailed(
                                PinRollbackState::Unknown,
                            )));
                        }
                        Ok(_) => {}
                    }
                }
                if write_registry(&metadata, root, prior.as_bytes()).is_err() {
                    return Err(resumed(Step3PinError::RollbackFailed(
                        PinRollbackState::Unpinned,
                    )));
                }
                return Err(resumed(mapped));
            }
            Err(_) => {
                return Err(resumed(Step3PinError::RollbackFailed(
                    PinRollbackState::Unknown,
                )));
            }
            Ok(_) => {
                if write_registry(&metadata, root, prior.as_bytes()).is_err() {
                    return Err(resumed(Step3PinError::RollbackFailed(
                        PinRollbackState::Unpinned,
                    )));
                }
                return Err(resumed(mapped));
            }
        }
    }
    Ok(())
}

fn switch_pin(root: &Path, name: &str) -> Result<Option<CodexPin>, RemoveError> {
    Ok(login_rollback::read_switch(root)
        .map_err(|_| RemoveError::Failed)?
        .and_then(|sw| sw.codex)
        .and_then(|pins| pins.get(name).cloned()))
}

fn step3_review_current(name: &str, current: &Registry, has_pin: bool) -> Result<(), RemoveError> {
    if !current.has(name) {
        return if has_pin {
            Ok(())
        } else {
            Err(RemoveError::Missing)
        };
    }
    if current.default.as_deref() == Some(name) && current.profiles.len() > 1 {
        return Err(RemoveError::Default);
    }
    if current.profiles.len() <= 1 {
        return Err(RemoveError::Last);
    }
    Ok(())
}

fn step3_fingerprint(root: &Path, current: &Registry) -> Result<String, RemoveError> {
    let switch = login_rollback::read_switch(root)
        .map_err(|_| RemoveError::Failed)?
        .ok_or(RemoveError::Failed)?;
    let registry_text = codex_registry::emit(current).ok_or(RemoveError::Failed)?;
    let switch_text = serde_json::to_string(&switch).map_err(|_| RemoveError::Failed)?;
    Ok(storage::sha(
        &serde_json::json!(["step3", registry_text, switch_text]).to_string(),
    ))
}

fn remove_step3(
    root: &Path,
    owners: &Owners,
    name: &str,
    reviewed: &str,
) -> Result<(), RemoveError> {
    remove_step3_ops(
        root,
        owners,
        name,
        reviewed,
        login_rollback::unpin_codex_with,
        login_rollback::pin_codex_with,
        |metadata, ccs, bytes| metadata.writer().codex_metadata(ccs, bytes),
    )
}

fn remove_step3_ops<FUnpin, FRepin, FReg>(
    root: &Path,
    owners: &Owners,
    name: &str,
    reviewed: &str,
    mut unpin_fn: FUnpin,
    mut repin_fn: FRepin,
    mut write_registry: FReg,
) -> Result<(), RemoveError>
where
    FUnpin: FnMut(
        &Path,
        &aac_files::OwnedStore,
        &str,
    ) -> Result<Option<login_rollback::Switch>, aac_core::Failure>,
    FRepin: FnMut(
        &Path,
        &aac_files::OwnedStore,
        &str,
        CodexPin,
    ) -> Result<login_rollback::Switch, PinError>,
    FReg: FnMut(&CodexLease, &Path, &[u8]) -> std::io::Result<()>,
{
    let metadata = CodexLease::registry(root).map_err(|err| {
        if err.kind() == std::io::ErrorKind::WouldBlock {
            RemoveError::Busy
        } else {
            RemoveError::Failed
        }
    })?;
    let rows = aac_files::registry::rows().map_err(|_| RemoveError::Failed)?;
    let switch_store = owners
        .claim(rows, SWITCH_ROW, root, None)
        .map_err(|failure| {
            if failure.cause == aac_core::Cause::Busy {
                RemoveError::Busy
            } else {
                RemoveError::Failed
            }
        })?;
    let mut current = registry(root).map_err(|_| RemoveError::Failed)?;
    let prior_pin = switch_pin(root, name)?;
    step3_review_current(name, &current, prior_pin.is_some())?;
    if step3_fingerprint(root, &current)? != reviewed {
        return Err(RemoveError::Stale);
    }
    let next = if current.has(name) {
        current
            .remove(name, false)
            .map_err(|_| RemoveError::Failed)?;
        Some(codex_registry::emit(&current).ok_or(RemoveError::Failed)?)
    } else {
        None
    };
    if let Err(failure) = unpin_fn(root, &switch_store, name) {
        match login_rollback::read_switch(root) {
            Ok(Some(sw))
                if sw
                    .codex
                    .as_ref()
                    .is_some_and(|pins| pins.contains_key(name)) =>
            {
                return Err(if failure.cause == aac_core::Cause::Busy {
                    RemoveError::Busy
                } else {
                    RemoveError::Failed
                });
            }
            Err(_) => {
                return Err(RemoveError::RollbackFailed(RemoveRollbackState::Unknown));
            }
            Ok(_) => {}
        }
    }
    if let Some(next) = next
        && write_registry(&metadata, root, next.as_bytes()).is_err()
    {
        if let Some(pin) = prior_pin {
            if repin_fn(root, &switch_store, name, pin).is_err() {
                let state = match login_rollback::read_switch(root) {
                    Ok(Some(sw))
                        if sw
                            .codex
                            .as_ref()
                            .is_some_and(|pins| pins.contains_key(name)) =>
                    {
                        RemoveRollbackState::Restored
                    }
                    Ok(_) => RemoveRollbackState::Unpinned,
                    Err(_) => RemoveRollbackState::Unknown,
                };
                return Err(RemoveError::RollbackFailed(state));
            }
            return Err(RemoveError::Failed);
        }
        return Err(RemoveError::Failed);
    }
    clear_step3_instance(root, name);
    Ok(())
}

fn clear_step3_instance(root: &Path, name: &str) {
    let folder = root.join("codex-instances").join(name);
    let Ok(meta) = std::fs::symlink_metadata(&folder) else {
        return;
    };
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return;
    }
    let link = folder.join("config.toml");
    if let Ok(link_meta) = std::fs::symlink_metadata(&link)
        && link_meta.file_type().is_symlink()
        && let Ok(target) = std::fs::read_link(&link)
        && target
            .file_name()
            .is_some_and(|file| file == std::ffi::OsStr::new("config.toml"))
    {
        let _ = std::fs::remove_file(&link);
    }
    let _ = std::fs::remove_dir(&folder);
}

pub(super) fn review(root: &Path, name: &str, running: bool) -> Result<String, RemoveError> {
    match step3_state(root) {
        Step3State::Active => {
            let current = registry(root).map_err(|_| RemoveError::Failed)?;
            let has_pin = switch_pin(root, name)?.is_some();
            step3_review_current(name, &current, has_pin)?;
            if running {
                return Err(RemoveError::Running);
            }
            return step3_fingerprint(root, &current);
        }
        Step3State::Damaged => return Err(RemoveError::Failed),
        Step3State::Off => {}
    }
    let home = home().ok_or(RemoveError::Failed)?;
    let current = registry(root).map_err(|_| RemoveError::Failed)?;
    review_current(root, &home, name, &current)?;
    if read::stat(&home.join(".ccs-activation.lock"))
        .is_ok_and(|stat| storage::now() as f64 - stat.mtime_ms <= 120_000.0)
    {
        return Err(RemoveError::Busy);
    }
    if running {
        return Err(RemoveError::Running);
    }
    fingerprint(root, &home, name, &current)
}

fn review_current(
    root: &Path,
    home: &Path,
    name: &str,
    current: &Registry,
) -> Result<(), RemoveError> {
    if !current.has(name) {
        return Err(RemoveError::Missing);
    }
    inactive(&home.join("auth.json"), &auth(root, name))?;
    if current.default.as_deref() == Some(name) && current.profiles.len() > 1 {
        return Err(RemoveError::Default);
    }
    if current.profiles.len() <= 1 {
        return Err(RemoveError::Last);
    }
    Ok(())
}

fn inactive(live: &Path, saved: &Path) -> Result<(), RemoveError> {
    match codex_identity::saved_login_is_live_checked(live, saved) {
        Some(false) => Ok(()),
        Some(true) => Err(RemoveError::Active),
        None => Err(RemoveError::Failed),
    }
}

fn fingerprint(
    root: &Path,
    home: &Path,
    name: &str,
    current: &Registry,
) -> Result<String, RemoveError> {
    let policy = |base| {
        read::ReadPolicy::capped(codex_identity::MAX_AUTH_BYTES as u64)
            .owner(read::Owner::Mine)
            .ancestors(read::Ancestors::NoLinkBelow(base))
    };
    let hash = |path: &Path, policy| match read::read(path, &policy) {
        read::Read::Bytes(bytes, _) => Ok(Some(storage::hex(&Sha256::digest(bytes)))),
        read::Read::Absent => Ok(None),
        _ => Err(RemoveError::Failed),
    };
    let live = hash(&home.join("auth.json"), policy(home))?;
    let saved = hash(&auth(root, name), policy(root))?;
    let registry = codex_registry::emit(current).ok_or(RemoveError::Failed)?;
    Ok(storage::sha(
        &serde_json::json!([registry, live, saved]).to_string(),
    ))
}

pub(super) fn remove(
    root: &Path,
    owners: &Owners,
    name: &str,
    reviewed: &str,
) -> Result<(), RemoveError> {
    match step3_state(root) {
        Step3State::Active => return remove_step3(root, owners, name, reviewed),
        Step3State::Damaged => return Err(RemoveError::Failed),
        Step3State::Off => {}
    }
    let home = home().ok_or(RemoveError::Failed)?;
    remove_in(root, &home, name, reviewed)
}

fn remove_in(root: &Path, home: &Path, name: &str, reviewed: &str) -> Result<(), RemoveError> {
    let activation = CodexLease::activation(home).map_err(|_| RemoveError::Busy)?;
    let metadata = CodexLease::registry(root).map_err(|_| RemoveError::Failed)?;
    let mut current = registry(root).map_err(|_| RemoveError::Failed)?;
    review_current(root, home, name, &current)?;
    if fingerprint(root, home, name, &current)? != reviewed {
        return Err(RemoveError::Stale);
    }
    let original = codex_registry::emit(&current).ok_or(RemoveError::Failed)?;
    current
        .remove(name, false)
        .map_err(|_| RemoveError::Failed)?;
    let next = codex_registry::emit(&current).ok_or(RemoveError::Failed)?;
    let publish = |bytes: &str| metadata.writer().codex_metadata(root, bytes.as_bytes());
    let parent = root.join("codex-instances");
    if !read::entry_exists(&parent.join(name)).map_err(|_| RemoveError::Failed)? {
        return publish(&next).map_err(|_| RemoveError::Failed);
    }
    let tail = storage::hex(&storage::random::<8>().map_err(|_| RemoveError::Failed)?);
    let pid = std::process::id();
    let staged = format!("{name}.deleting.{pid}.{tail}");
    let backup = format!("{name}.preserved.{pid}.{tail}");
    let writer = activation.writer();
    writer
        .codex_move(root, home, name, &staged)
        .map_err(|_| RemoveError::Failed)?;
    let prepare = || {
        writer
            .codex_preserve(root, home, &staged, &backup)
            .map_err(|_| RemoveError::Failed)?;
        inactive(&home.join("auth.json"), &auth(root, &staged))?;
        publish(&next).map_err(|_| RemoveError::Failed)
    };
    if let Err(error) = prepare() {
        if writer.codex_move(root, home, &staged, name).is_ok() {
            let _ = writer.codex_discard(root, home, &backup);
        }
        return Err(error);
    }
    if writer.codex_discard(root, home, &staged).is_err()
        || writer.codex_discard(root, home, &backup).is_err()
    {
        let restore_from = if read::entry_exists(&parent.join(&backup)).unwrap_or_default() {
            &backup
        } else {
            &staged
        };
        if writer.codex_move(root, home, restore_from, name).is_ok() {
            let _ = writer.codex_discard(root, home, &staged);
        }
        let _ = publish(&original);
        return Err(RemoveError::Failed);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn lifecycle_remove_compares_the_review_again_under_the_provider_locks() {
        let scope = tempfile::tempdir().unwrap();
        let base = scope.path().canonicalize().unwrap();
        let root = base.join("ccs");
        let home = base.join("native-home");
        let profile = root.join("codex-instances/work");
        let other = root.join("codex-instances/keep");
        for folder in [&home, &profile, &other] {
            std::fs::create_dir_all(folder).unwrap();
        }
        std::fs::write(profile.join("data"), b"work-profile").unwrap();
        std::fs::write(other.join("data"), b"other-profile").unwrap();
        let file = root.join("codex-profiles.yaml");
        let mut current = Registry::empty();
        for name in ["work", "keep"] {
            current
                .create(name, "2026-11-19T17:00:00Z", vec![])
                .unwrap();
        }
        std::fs::write(&file, codex_registry::emit(&current).unwrap()).unwrap();
        let reviewed = fingerprint(&root, &home, "work", &current).unwrap();
        current.default = Some("keep".into());
        std::fs::write(&file, codex_registry::emit(&current).unwrap()).unwrap();
        assert!(matches!(
            remove_in(&root, &home, "work", &reviewed),
            Err(RemoveError::Stale)
        ));
        assert!(profile.is_dir());
        let refreshed = fingerprint(&root, &home, "work", &current).unwrap();
        remove_in(&root, &home, "work", &refreshed).unwrap();
        assert!(!profile.exists());
        assert_eq!(std::fs::read(other.join("data")).unwrap(), b"other-profile");
        let saved = codex_registry::read(&file).unwrap();
        assert_eq!(saved.list(), vec!["keep"]);
        assert_eq!(saved.default.as_deref(), Some("keep"));
    }

    #[test]
    fn step3_pin_and_remove_update_switch_and_registry_without_local_codex_home() {
        let scope = tempfile::tempdir().unwrap();
        let root = scope.path().canonicalize().unwrap().join("ccs");
        std::fs::create_dir_all(&root).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let mut pins = std::collections::BTreeMap::new();
        pins.insert(
            "existing".into(),
            CodexPin {
                identity: "a".repeat(64),
                email: "existing@example.test".into(),
            },
        );
        let sw = aac_files::login_rollback::Switch {
            version: 1,
            since: "2026-11-29T22:41:20Z".into(),
            codex: Some(pins),
            claude_renewal_host: Some("ubuntu".into()),
        };
        let sw_path = root.join("logins-step3.json");
        std::fs::write(&sw_path, serde_json::to_vec_pretty(&sw).unwrap()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&sw_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        let mut reg = Registry::empty();
        reg.create(
            "existing",
            "2026-11-01T00:00:00Z",
            vec![("email".into(), Field::Str("existing@example.test".into()))],
        )
        .unwrap();
        let reg_path = root.join("codex-profiles.yaml");
        std::fs::write(&reg_path, codex_registry::emit(&reg).unwrap()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&reg_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }

        let rows = aac_files::registry::rows().unwrap();
        let files: std::collections::BTreeMap<String, String> = rows
            .iter()
            .map(|r| {
                let role = if r.moves_with.as_deref() == Some("writes") {
                    "rust-service"
                } else {
                    r.owner.word()
                };
                (r.id.clone(), role.to_owned())
            })
            .collect();
        let owners = aac_files::registry::Owners::from_boot(rows, &files).unwrap();
        assert_eq!(step3_state(&root), Step3State::Active);

        let new_id = "b".repeat(64);
        pin_step3(
            &root,
            &owners,
            "extra",
            &new_id,
            "extra@example.test",
            Some("pro"),
            "2026-12-14T19:00:00Z",
        )
        .unwrap();

        let sw_after = login_rollback::read_switch(&root).unwrap().unwrap();
        assert_eq!(sw_after.codex.as_ref().unwrap()["extra"].identity, new_id);
        let reg_after = codex_registry::read(&reg_path).unwrap();
        assert!(reg_after.has("extra"));

        assert_eq!(
            pin_step3(
                &root,
                &owners,
                "extra",
                &"c".repeat(64),
                "other@example.test",
                Some("pro"),
                "2026-12-14T19:01:00Z",
            ),
            Err(Step3PinError::NameInUse)
        );
        assert_eq!(
            pin_step3(
                &root,
                &owners,
                "extra2",
                &new_id,
                "other@example.test",
                Some("pro"),
                "2026-12-14T19:01:00Z",
            ),
            Err(Step3PinError::DuplicateIdentity(Some("extra".into())))
        );

        let fp = review(&root, "extra", false).unwrap();
        remove(&root, &owners, "extra", &fp).unwrap();
        assert!(!codex_registry::read(&reg_path).unwrap().has("extra"));
        assert!(
            !login_rollback::read_switch(&root)
                .unwrap()
                .unwrap()
                .codex
                .unwrap()
                .contains_key("extra")
        );
    }

    fn step3_fixture_with_owners(root: &Path) -> (PathBuf, Owners) {
        let ccs = root.join("ccs");
        std::fs::create_dir_all(&ccs).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&ccs, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let mut pins = std::collections::BTreeMap::new();
        pins.insert(
            "existing".into(),
            CodexPin {
                identity: "a".repeat(64),
                email: "existing@example.test".into(),
            },
        );
        let sw = aac_files::login_rollback::Switch {
            version: 1,
            since: "2026-11-29T22:41:20Z".into(),
            codex: Some(pins),
            claude_renewal_host: Some("ubuntu".into()),
        };
        let sw_path = ccs.join("logins-step3.json");
        std::fs::write(&sw_path, serde_json::to_vec_pretty(&sw).unwrap()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&sw_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        let mut reg = Registry::empty();
        reg.create(
            "existing",
            "2026-11-01T00:00:00Z",
            vec![("email".into(), Field::Str("existing@example.test".into()))],
        )
        .unwrap();
        let reg_path = ccs.join("codex-profiles.yaml");
        std::fs::write(&reg_path, codex_registry::emit(&reg).unwrap()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&reg_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        let rows = aac_files::registry::rows().unwrap();
        let files: std::collections::BTreeMap<String, String> = rows
            .iter()
            .map(|r| {
                let role = if r.moves_with.as_deref() == Some("writes") {
                    "rust-service"
                } else {
                    r.owner.word()
                };
                (r.id.clone(), role.to_owned())
            })
            .collect();
        let owners = aac_files::registry::Owners::from_boot(rows, &files).unwrap();
        (ccs, owners)
    }

    #[test]
    fn step3_pin_takes_a_removed_name_and_refuses_a_listed_one_and_a_folder_with_a_login() {
        let scope = tempfile::tempdir().unwrap();
        let root = scope.path().canonicalize().unwrap();
        let (ccs, owners) = step3_fixture_with_owners(&root);

        let folder = ccs.join("codex-instances/foldername");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("auth.json"), b"{}").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();
            std::fs::set_permissions(
                folder.join("auth.json"),
                std::fs::Permissions::from_mode(0o600),
            )
            .unwrap();
        }
        assert_eq!(
            pin_step3(
                &ccs,
                &owners,
                "foldername",
                &"b".repeat(64),
                "folder@example.test",
                Some("pro"),
                "2026-12-14T19:00:00Z",
            ),
            Err(Step3PinError::NameInUse)
        );

        let manifest = login_rollback::Manifest {
            version: 1,
            at: "2026-11-29T22:41:20Z".into(),
            restore: "aac-agent --logins-restore".into(),
            moved: vec![login_rollback::Moved {
                id: "0001".into(),
                kind: login_rollback::Kind::CodexSaved,
                profile: "quarantined".into(),
                from: ccs
                    .join("codex-instances/quarantined/auth.json")
                    .to_string_lossy()
                    .into_owned(),
                size: 10,
                digest: "f".repeat(16),
            }],
            set_aside: Vec::new(),
        };
        let mpath = ccs.join("disabled-rollback/manifest.json");
        std::fs::create_dir_all(mpath.parent().unwrap()).unwrap();
        let held = mpath.with_file_name("0001.moved");
        std::fs::write(&held, b"old-login-bytes").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&held, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(
                mpath.parent().unwrap(),
                std::fs::Permissions::from_mode(0o700),
            )
            .unwrap();
        }
        std::fs::write(&mpath, serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&mpath, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        assert_eq!(
            pin_step3(
                &ccs,
                &owners,
                "quarantined",
                &"b".repeat(64),
                "q@example.test",
                Some("pro"),
                "2026-12-14T19:00:00Z",
            ),
            Ok(()),
            "a name that left the list takes another account while its old login stays"
        );
        assert!(
            codex_registry::read(&ccs.join("codex-profiles.yaml"))
                .unwrap()
                .has("quarantined")
        );
        assert!(
            login_rollback::read_switch(&ccs)
                .unwrap()
                .unwrap()
                .codex
                .unwrap()
                .contains_key("quarantined")
        );
        let record = login_rollback::read_manifest(&ccs).unwrap().unwrap();
        assert!(
            record.moved.is_empty(),
            "the old login is out of the restore list"
        );
        assert_eq!(record.set_aside.len(), 1);
        assert_eq!(record.set_aside[0].moved.profile, "quarantined");
        assert_eq!(record.set_aside[0].at, "2026-12-14T19:00:00Z");
        assert_eq!(
            login_rollback::has_quarantined_codex(&ccs, "quarantined"),
            Ok(false)
        );
        assert_eq!(
            std::fs::read(&held).unwrap(),
            b"old-login-bytes",
            "the old login stays where it is"
        );

        let mut ghost_switch = login_rollback::read_switch(&ccs).unwrap().unwrap();
        ghost_switch.codex.as_mut().unwrap().insert(
            "ghost".into(),
            login_rollback::CodexPin {
                identity: "c".repeat(64),
                email: "ghost@example.test".into(),
            },
        );
        std::fs::write(
            ccs.join("logins-step3.json"),
            serde_json::to_vec_pretty(&ghost_switch).unwrap(),
        )
        .unwrap();
        let mut ghost_record = record.clone();
        ghost_record.moved.push(login_rollback::Moved {
            id: "0002".into(),
            kind: login_rollback::Kind::CodexSaved,
            profile: "ghost".into(),
            from: ccs
                .join("codex-instances/ghost/auth.json")
                .to_string_lossy()
                .into_owned(),
            size: 10,
            digest: "e".repeat(16),
        });
        std::fs::write(&mpath, serde_json::to_vec_pretty(&ghost_record).unwrap()).unwrap();
        assert_eq!(
            pin_step3(
                &ccs,
                &owners,
                "ghost",
                &"d".repeat(64),
                "ghost2@example.test",
                Some("pro"),
                "2026-12-14T19:00:00Z",
            ),
            Err(Step3PinError::QuarantinedName),
            "a name the switch still lists keeps the refusal"
        );

        pin_step3(
            &ccs,
            &owners,
            "removed",
            &"9".repeat(64),
            "removed@example.test",
            Some("pro"),
            "2026-12-14T19:00:00Z",
        )
        .unwrap();
        let removed_folder = ccs.join("codex-instances/removed");
        std::fs::create_dir_all(&removed_folder).unwrap();
        let fp = review(&ccs, "removed", false).unwrap();
        remove(&ccs, &owners, "removed", &fp).unwrap();
        assert!(!removed_folder.exists());
        pin_step3(
            &ccs,
            &owners,
            "removed",
            &"d".repeat(64),
            "newowner@example.test",
            Some("pro"),
            "2026-12-14T19:00:00Z",
        )
        .unwrap();
        pin_step3(
            &ccs,
            &owners,
            "filled",
            &"e".repeat(64),
            "filled@example.test",
            Some("pro"),
            "2026-12-14T19:00:00Z",
        )
        .unwrap();
        let filled = ccs.join("codex-instances/filled");
        std::fs::create_dir_all(&filled).unwrap();
        std::fs::write(filled.join("notes"), b"keep").unwrap();
        let fp = review(&ccs, "filled", false).unwrap();
        remove(&ccs, &owners, "filled", &fp).unwrap();
        assert_eq!(
            pin_step3(
                &ccs,
                &owners,
                "filled",
                &"f".repeat(64),
                "filled2@example.test",
                Some("pro"),
                "2026-12-14T19:00:00Z",
            ),
            Ok(()),
            "a folder that holds no saved login does not keep the name"
        );
        assert_eq!(std::fs::read(filled.join("notes")).unwrap(), b"keep");
    }

    #[test]
    fn a_folder_with_the_product_config_link_frees_its_name_after_remove() {
        let scope = tempfile::tempdir().unwrap();
        let root = scope.path().canonicalize().unwrap();
        let (ccs, owners) = step3_fixture_with_owners(&root);
        pin_step3(
            &ccs,
            &owners,
            "other",
            &"1".repeat(64),
            "other@example.test",
            Some("pro"),
            "2026-12-14T19:00:00Z",
        )
        .unwrap();
        pin_step3(
            &ccs,
            &owners,
            "older",
            &"2".repeat(64),
            "older@example.test",
            Some("pro"),
            "2026-12-14T19:00:00Z",
        )
        .unwrap();
        let shared = root.join("config.toml");
        std::fs::write(&shared, b"model = \"x\"\n").unwrap();
        profile_staging::prepare(&ccs, ".staging-job_0123456789abcdef", &shared).unwrap();
        let folder = ccs.join("codex-instances/older");
        std::fs::rename(
            ccs.join("codex-instances/.staging-job_0123456789abcdef"),
            &folder,
        )
        .unwrap();
        let fp = review(&ccs, "older", false).unwrap();
        remove(&ccs, &owners, "older", &fp).unwrap();
        assert!(shared.exists());
        let pin_again = pin_step3(
            &ccs,
            &owners,
            "older",
            &"3".repeat(64),
            "older3@example.test",
            Some("pro"),
            "2026-12-14T19:00:00Z",
        );
        let left: Vec<_> = std::fs::read_dir(&folder)
            .map(|entries| entries.map(|entry| entry.unwrap().file_name()).collect())
            .unwrap_or_default();
        assert_eq!(pin_again, Ok(()), "left in folder: {left:?}");
    }

    #[test]
    fn a_folder_with_a_real_config_file_or_extra_entries_takes_its_name_again() {
        let scope = tempfile::tempdir().unwrap();
        let root = scope.path().canonicalize().unwrap();
        let (ccs, owners) = step3_fixture_with_owners(&root);
        for (name, digit) in [("real", "4"), ("extra", "5")] {
            pin_step3(
                &ccs,
                &owners,
                name,
                &digit.repeat(64),
                &format!("{name}@example.test"),
                Some("pro"),
                "2026-12-14T19:00:00Z",
            )
            .unwrap();
        }
        let real = ccs.join("codex-instances/real");
        std::fs::create_dir_all(&real).unwrap();
        std::fs::write(real.join("config.toml"), b"model = \"real\"\n").unwrap();
        let fp = review(&ccs, "real", false).unwrap();
        remove(&ccs, &owners, "real", &fp).unwrap();
        assert_eq!(
            std::fs::read(real.join("config.toml")).unwrap(),
            b"model = \"real\"\n"
        );
        assert_eq!(
            pin_step3(
                &ccs,
                &owners,
                "real",
                &"6".repeat(64),
                "real2@example.test",
                Some("pro"),
                "2026-12-14T19:00:00Z",
            ),
            Ok(()),
            "a folder with no saved login does not keep the name"
        );
        assert_eq!(
            std::fs::read(real.join("config.toml")).unwrap(),
            b"model = \"real\"\n",
            "a config file that is not the product's stays"
        );

        let shared = root.join("config.toml");
        std::fs::write(&shared, b"model = \"shared\"\n").unwrap();
        profile_staging::prepare(&ccs, ".staging-job_0123456789abcdef", &shared).unwrap();
        let extra = ccs.join("codex-instances/extra");
        std::fs::rename(
            ccs.join("codex-instances/.staging-job_0123456789abcdef"),
            &extra,
        )
        .unwrap();
        std::fs::write(extra.join("notes"), b"keep").unwrap();
        let fp = review(&ccs, "extra", false).unwrap();
        remove(&ccs, &owners, "extra", &fp).unwrap();
        assert!(shared.exists());
        assert_eq!(std::fs::read(extra.join("notes")).unwrap(), b"keep");
        assert!(
            std::fs::symlink_metadata(extra.join("config.toml")).is_err(),
            "the product link is gone after Remove"
        );
        assert_eq!(
            pin_step3(
                &ccs,
                &owners,
                "extra",
                &"7".repeat(64),
                "extra2@example.test",
                Some("pro"),
                "2026-12-14T19:00:00Z",
            ),
            Ok(()),
            "an entry that is not a saved login does not keep the name"
        );
        assert_eq!(std::fs::read(extra.join("notes")).unwrap(), b"keep");
    }

    #[test]
    fn removing_an_unpinned_account_needs_another_account_first() {
        let scope = tempfile::tempdir().unwrap();
        let root = scope.path().canonicalize().unwrap();
        let (ccs, owners) = step3_fixture_with_owners(&root);
        pin_step3(
            &ccs,
            &owners,
            "solo",
            &"1".repeat(64),
            "solo@example.test",
            Some("pro"),
            "2026-12-14T19:00:00Z",
        )
        .unwrap();
        let fp = review(&ccs, "existing", false).unwrap();
        remove(&ccs, &owners, "existing", &fp).unwrap();
        login_rollback::unpin_codex_as_agent(&ccs, "solo").unwrap();
        assert_eq!(review(&ccs, "solo", false), Err(RemoveError::Last));
        pin_step3(
            &ccs,
            &owners,
            "other",
            &"2".repeat(64),
            "other@example.test",
            Some("pro"),
            "2026-12-14T19:00:00Z",
        )
        .unwrap();
        let fp = review(&ccs, "solo", false).unwrap();
        remove(&ccs, &owners, "solo", &fp).unwrap();
        assert_eq!(
            pin_step3(
                &ccs,
                &owners,
                "solo",
                &"3".repeat(64),
                "solo3@example.test",
                Some("pro"),
                "2026-12-14T19:00:00Z",
            ),
            Ok(())
        );
    }

    #[test]
    fn only_a_link_to_a_file_named_config_toml_is_removed() {
        let scope = tempfile::tempdir().unwrap();
        let root = scope.path().canonicalize().unwrap();
        let (ccs, owners) = step3_fixture_with_owners(&root);
        for (name, digit) in [("named", "8"), ("other", "9")] {
            pin_step3(
                &ccs,
                &owners,
                name,
                &digit.repeat(64),
                &format!("{name}@example.test"),
                Some("pro"),
                "2026-12-14T19:00:00Z",
            )
            .unwrap();
        }
        let elsewhere = root.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let named_target = elsewhere.join("config.toml");
        std::fs::write(&named_target, b"model = \"named\"\n").unwrap();
        let other_target = elsewhere.join("other.toml");
        std::fs::write(&other_target, b"model = \"other\"\n").unwrap();
        let link = |folder: &Path, target: &Path| {
            let folder = ccs.join("codex-instances").join(folder);
            std::fs::create_dir_all(&folder).unwrap();
            #[cfg(unix)]
            std::os::unix::fs::symlink(target, folder.join("config.toml")).unwrap();
            #[cfg(windows)]
            std::os::windows::fs::symlink_file(target, folder.join("config.toml")).unwrap();
            folder
        };
        let named = link(Path::new("named"), &named_target);
        let other = link(Path::new("other"), &other_target);

        let fp = review(&ccs, "named", false).unwrap();
        remove(&ccs, &owners, "named", &fp).unwrap();
        assert!(
            std::fs::symlink_metadata(named.join("config.toml")).is_err(),
            "the product's own link is gone after Remove"
        );
        assert_eq!(
            std::fs::read(&named_target).unwrap(),
            b"model = \"named\"\n",
            "the file the product link named is untouched"
        );

        let fp = review(&ccs, "other", false).unwrap();
        remove(&ccs, &owners, "other", &fp).unwrap();
        assert!(
            std::fs::symlink_metadata(other.join("config.toml"))
                .is_ok_and(|meta| meta.file_type().is_symlink()),
            "a link to a file called other.toml is not the product's link"
        );
        assert_eq!(
            std::fs::read(other.join("config.toml")).unwrap(),
            b"model = \"other\"\n"
        );
        assert_eq!(
            pin_step3(
                &ccs,
                &owners,
                "other",
                &"d".repeat(64),
                "other2@example.test",
                Some("pro"),
                "2026-12-14T19:00:00Z",
            ),
            Ok(()),
            "a folder that holds no saved login does not keep the name"
        );
        assert!(
            std::fs::symlink_metadata(other.join("config.toml"))
                .is_ok_and(|meta| meta.file_type().is_symlink()),
            "the pin leaves the link it did not write alone"
        );
        assert_eq!(
            std::fs::read(&other_target).unwrap(),
            b"model = \"other\"\n"
        );
    }

    #[test]
    fn a_linked_instance_folder_is_never_followed() {
        let scope = tempfile::tempdir().unwrap();
        let root = scope.path().canonicalize().unwrap();
        let (ccs, owners) = step3_fixture_with_owners(&root);
        pin_step3(
            &ccs,
            &owners,
            "linked",
            &"b".repeat(64),
            "linked@example.test",
            Some("pro"),
            "2026-12-14T19:00:00Z",
        )
        .unwrap();
        let elsewhere = root.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let product = elsewhere.join("config.toml");
        std::fs::write(&product, b"model = \"elsewhere\"\n").unwrap();
        let shared = root.join("shared-profile");
        std::fs::create_dir_all(&shared).unwrap();
        std::fs::write(shared.join("auth.json"), b"{\"shared\":true}\n").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&product, shared.join("config.toml")).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_file(&product, shared.join("config.toml")).unwrap();
        let instances = ccs.join("codex-instances");
        std::fs::create_dir_all(&instances).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&instances, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let linked = ccs.join("codex-instances/linked");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&shared, &linked).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(&shared, &linked).unwrap();

        let fp = review(&ccs, "linked", false).unwrap();
        remove(&ccs, &owners, "linked", &fp).unwrap();
        assert!(
            std::fs::symlink_metadata(&linked).is_ok_and(|meta| meta.file_type().is_symlink()),
            "Remove must not follow or replace the link"
        );
        assert!(
            std::fs::symlink_metadata(shared.join("config.toml"))
                .is_ok_and(|meta| meta.file_type().is_symlink()),
            "a link inside the folder the link points at is not this profile's"
        );
        assert_eq!(
            std::fs::read(shared.join("auth.json")).unwrap(),
            b"{\"shared\":true}\n"
        );
        assert_eq!(std::fs::read(&product).unwrap(), b"model = \"elsewhere\"\n");
        assert_eq!(
            pin_step3(
                &ccs,
                &owners,
                "linked",
                &"c".repeat(64),
                "linked2@example.test",
                Some("pro"),
                "2026-12-14T19:00:00Z",
            ),
            Err(Step3PinError::NameInUse)
        );
    }

    fn account_home(root: &Path) -> PathBuf {
        let home = root.join("home");
        std::fs::create_dir_all(&home).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        home
    }

    fn signed_in_login(email: &str) -> Vec<u8> {
        use base64::Engine;
        let part = |value: &Value| {
            base64::engine::general_purpose::URL_SAFE_NO_PAD
                .encode(serde_json::to_vec(value).unwrap())
        };
        let payload = serde_json::json!({
            "email": email,
            "https://api.openai.com/auth": {"chatgpt_plan_type": "pro"}
        });
        let id_token = format!(
            "{}.{}.sig",
            part(&serde_json::json!({"alg": "none"})),
            part(&payload)
        );
        serde_json::to_vec(&serde_json::json!({
            "tokens": {
                "id_token": id_token,
                "access_token": "access",
                "refresh_token": "refresh",
                "account_id": "acct-1"
            }
        }))
        .unwrap()
    }

    #[test]
    #[allow(unsafe_code)]
    fn a_signed_in_folder_without_a_login_takes_the_new_one_and_keeps_what_is_there() {
        let _guard = crate::TEST_ENV_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let scope = tempfile::tempdir().unwrap();
        let root = scope.path().canonicalize().unwrap();
        let (ccs, _owners) = step3_fixture_with_owners(&root);
        let folder = ccs.join("codex-instances/held");
        std::fs::create_dir_all(folder.join("log")).unwrap();
        std::fs::create_dir_all(folder.join("sessions")).unwrap();
        std::fs::write(folder.join("log/codex-login.log"), b"login log\n").unwrap();
        std::fs::write(folder.join("sessions/s1.json"), b"{\"session\":1}\n").unwrap();
        let job = "job_0123456789abcdef";
        let staging = ccs.join("codex-instances").join(format!(".staging-{job}"));
        std::fs::create_dir_all(&staging).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&staging, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let login = signed_in_login("held@example.test");
        std::fs::write(staging.join("auth.json"), &login).unwrap();

        let registry = registry(&ccs).unwrap();
        assert!(
            !name_in_use(&ccs, "held", &registry),
            "a folder that holds no saved login does not keep the name"
        );
        let taken = ccs.join("codex-instances/taken");
        std::fs::create_dir_all(&taken).unwrap();
        std::fs::write(taken.join("auth.json"), b"{\"tokens\":\"TESTONLY-old\"}").unwrap();
        assert!(
            name_in_use(&ccs, "taken", &registry),
            "a folder that holds a saved login keeps the name"
        );
        std::fs::write(ccs.join("codex-instances/blocked"), b"not a folder").unwrap();
        assert!(name_in_use(&ccs, "blocked", &registry));
        let elsewhere = root.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&elsewhere, ccs.join("codex-instances/linked")).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(&elsewhere, ccs.join("codex-instances/linked")).unwrap();
        assert!(
            name_in_use(&ccs, "linked", &registry),
            "a link in the name's place keeps the name"
        );

        let home = account_home(&root);
        let previous = std::env::var_os("HOME");
        unsafe { std::env::set_var("HOME", &home) };
        let added = install(&ccs, job, "held", true, "2026-12-14T19:00:00Z", || false);
        unsafe {
            match previous {
                Some(value) => std::env::set_var("HOME", value),
                None => std::env::remove_var("HOME"),
            }
        }
        assert_eq!(
            added.map(|identity| identity.email),
            Ok("held@example.test".to_owned()),
            "the name that was free signs in"
        );
        assert_eq!(
            std::fs::read(folder.join("auth.json")).unwrap(),
            login,
            "the new login is in the folder the name already had"
        );
        assert_eq!(
            std::fs::read(folder.join("log/codex-login.log")).unwrap(),
            b"login log\n"
        );
        assert_eq!(
            std::fs::read(folder.join("sessions/s1.json")).unwrap(),
            b"{\"session\":1}\n"
        );
    }

    #[test]
    #[allow(unsafe_code)]
    fn a_signed_in_add_is_refused_while_the_name_holds_a_quarantined_login() {
        let _guard = crate::TEST_ENV_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let scope = tempfile::tempdir().unwrap();
        let root = scope.path().canonicalize().unwrap();
        let (ccs, _owners) = step3_fixture_with_owners(&root);
        let job = "job_0123456789abcdef";
        let staging = ccs.join("codex-instances").join(format!(".staging-{job}"));
        std::fs::create_dir_all(&staging).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&staging, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let login = signed_in_login("held@example.test");
        std::fs::write(staging.join("auth.json"), &login).unwrap();
        let manifest = ccs.join("disabled-rollback/manifest.json");
        std::fs::create_dir_all(manifest.parent().unwrap()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(
                manifest.parent().unwrap(),
                std::fs::Permissions::from_mode(0o700),
            )
            .unwrap();
        }
        let held = serde_json::json!({
            "version": 1,
            "at": "2026-12-14T19:00:00Z",
            "restore": "aac-agent --logins-restore",
            "moved": [{
                "id": "0001",
                "kind": "codex-saved",
                "profile": "held",
                "from": ccs.join("codex-instances/held/auth.json").to_string_lossy(),
                "size": 10,
                "digest": "f".repeat(16)
            }]
        });
        std::fs::write(&manifest, serde_json::to_vec_pretty(&held).unwrap()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&manifest, std::fs::Permissions::from_mode(0o600)).unwrap();
        }

        let home = account_home(&root);
        let previous = std::env::var_os("HOME");
        unsafe { std::env::set_var("HOME", &home) };
        let refused = install(&ccs, job, "held", true, "2026-12-14T19:00:00Z", || false);
        let recorded = codex_registry::read(&ccs.join("codex-profiles.yaml")).unwrap();
        std::fs::remove_file(&manifest).unwrap();
        let retry = "job_0123456789abcdf0";
        let second = ccs
            .join("codex-instances")
            .join(format!(".staging-{retry}"));
        std::fs::create_dir_all(&second).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&second, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        std::fs::write(second.join("auth.json"), &login).unwrap();
        assert_eq!(
            login_rollback::has_quarantined_codex(&ccs, "held"),
            Ok(false),
            "the record no longer holds the name"
        );
        let added = install(&ccs, retry, "held", true, "2026-12-14T19:00:00Z", || false);
        unsafe {
            match previous {
                Some(value) => std::env::set_var("HOME", value),
                None => std::env::remove_var("HOME"),
            }
        }

        assert_eq!(
            refused.map(|identity| identity.email),
            Err(ErrorCode::WriteFailed),
            "a name whose saved login is in quarantine is not signed in again"
        );
        assert!(!recorded.has("held"), "the refused add wrote no profile");
        assert!(
            staging.is_dir(),
            "the refused add kept the signed-in folder"
        );
        assert_eq!(
            added.map(|identity| identity.email),
            Ok("held@example.test".to_owned()),
            "the same add goes through once the record no longer holds the name"
        );
        assert_eq!(
            std::fs::read(ccs.join("codex-instances/held/auth.json")).unwrap(),
            login,
            "the retry put the signed-in login in the name's folder"
        );
        assert!(!second.exists(), "the retry moved its own folder in");
    }

    #[test]
    fn a_list_that_could_not_be_written_back_keeps_the_old_login_out_of_the_restore_list() {
        let scope = tempfile::tempdir().unwrap();
        let root = scope.path().canonicalize().unwrap();
        let (ccs, owners) = step3_fixture_with_owners(&root);
        let folder = ccs.join("disabled-rollback");
        std::fs::create_dir_all(&folder).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let from = ccs.join("codex-instances/held/auth.json");
        let old = b"{\"tokens\":\"TESTONLY-old\"}";
        std::fs::write(folder.join("0001.moved"), old).unwrap();
        let record = serde_json::json!({
            "version": 1,
            "at": "2026-12-14T19:00:00Z",
            "restore": "aac-agent --logins-restore",
            "moved": [{
                "id": "0001",
                "kind": "codex-saved",
                "profile": "held",
                "from": from.to_string_lossy(),
                "size": old.len(),
                "digest": "f".repeat(16)
            }]
        });
        let manifest = folder.join("manifest.json");
        std::fs::write(&manifest, serde_json::to_vec_pretty(&record).unwrap()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&manifest, std::fs::Permissions::from_mode(0o600)).unwrap();
        }

        let mut writes = 0usize;
        let refused = pin_step3_ops(
            &ccs,
            &owners,
            "held",
            &"b".repeat(64),
            "held@example.test",
            Some("pro"),
            "2026-12-14T19:00:00Z",
            |metadata, dir, bytes| {
                writes += 1;
                if writes == 1 {
                    metadata.writer().codex_metadata(dir, bytes)
                } else {
                    Err(std::io::Error::other("enospc"))
                }
            },
            |dir, store, name, pin| {
                login_rollback::pin_codex_with(dir, store, name, pin).unwrap();
                Err(PinError::Failure(aac_core::Failure::new(
                    aac_core::Cause::NotWritable,
                    "folder sync failed",
                )))
            },
            login_rollback::unpin_codex_with,
        );
        assert_eq!(
            refused,
            Err(Step3PinError::RollbackFailed(PinRollbackState::Unpinned))
        );
        assert_eq!(writes, 2, "the list was written back once and refused");
        assert!(
            codex_registry::read(&ccs.join("codex-profiles.yaml"))
                .unwrap()
                .has("held"),
            "the list on disk names the new account"
        );
        let left = login_rollback::read_manifest(&ccs).unwrap().unwrap();
        assert!(
            left.moved.is_empty(),
            "the old login is out of the restore list"
        );
        assert_eq!(left.set_aside.len(), 1);

        let home = account_home(&root);
        let back = login_rollback::restore(
            &login_rollback::Places {
                home,
                ccs: ccs.clone(),
            },
            "2026-12-15T00:00:00Z",
        )
        .unwrap();
        assert!(
            !from.exists(),
            "a failed write back never puts the old login under the new account"
        );
        assert_eq!(
            std::fs::read(folder.join("0001.moved")).unwrap(),
            old.to_vec(),
            "the old login stays in the quarantine folder"
        );
        assert_eq!(
            back.kept
                .iter()
                .find(|(moved, _)| moved.profile == "held")
                .map(|(_, kept)| *kept),
            Some(login_rollback::Kept::SetAside)
        );
    }

    #[test]
    fn a_failed_write_back_that_restored_the_list_takes_the_entry_back() {
        let scope = tempfile::tempdir().unwrap();
        let root = scope.path().canonicalize().unwrap();
        let (ccs, owners) = step3_fixture_with_owners(&root);
        let folder = ccs.join("disabled-rollback");
        std::fs::create_dir_all(&folder).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let from = ccs.join("codex-instances/held/auth.json");
        let old = b"{\"tokens\":\"TESTONLY-old\"}";
        std::fs::write(folder.join("0001.moved"), old).unwrap();
        let record = serde_json::json!({
            "version": 1,
            "at": "2026-12-14T19:00:00Z",
            "restore": "aac-agent --logins-restore",
            "moved": [{
                "id": "0001",
                "kind": "codex-saved",
                "profile": "held",
                "from": from.to_string_lossy(),
                "size": old.len(),
                "digest": "f".repeat(16)
            }]
        });
        std::fs::write(
            folder.join("manifest.json"),
            serde_json::to_vec_pretty(&record).unwrap(),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(
                folder.join("manifest.json"),
                std::fs::Permissions::from_mode(0o600),
            )
            .unwrap();
        }

        let refused = pin_step3_ops(
            &ccs,
            &owners,
            "held",
            &"b".repeat(64),
            "held@example.test",
            Some("pro"),
            "2026-12-14T19:00:00Z",
            |_, _, _| Err(std::io::Error::other("enospc")),
            login_rollback::pin_codex_with,
            login_rollback::unpin_codex_with,
        );
        assert_eq!(refused, Err(Step3PinError::WriteFailed));
        assert!(
            !codex_registry::read(&ccs.join("codex-profiles.yaml"))
                .unwrap()
                .has("held"),
            "the list never named the new account"
        );
        let left = login_rollback::read_manifest(&ccs).unwrap().unwrap();
        assert_eq!(left.moved.len(), 1, "the entry is back in the restore list");
        assert!(left.set_aside.is_empty());

        let repeated = pin_step3_ops(
            &ccs,
            &owners,
            "held",
            &"b".repeat(64),
            "held@example.test",
            Some("pro"),
            "2026-12-14T19:00:00Z",
            |metadata, dir, bytes| metadata.writer().codex_metadata(dir, bytes),
            login_rollback::pin_codex_with,
            login_rollback::unpin_codex_with,
        );
        assert_eq!(repeated, Ok(()), "the add can be repeated");
        assert!(
            codex_registry::read(&ccs.join("codex-profiles.yaml"))
                .unwrap()
                .has("held")
        );
        let after = login_rollback::read_manifest(&ccs).unwrap().unwrap();
        assert!(after.moved.is_empty());
        assert_eq!(after.set_aside.len(), 1);
    }

    #[test]
    fn a_second_account_lets_an_unpinned_account_be_removed_and_added_again() {
        let scope = tempfile::tempdir().unwrap();
        let root = scope.path().canonicalize().unwrap();
        let (ccs, owners) = step3_fixture_with_owners(&root);
        pin_step3(
            &ccs,
            &owners,
            "other",
            &"2".repeat(64),
            "other@example.test",
            Some("pro"),
            "2026-12-14T19:00:00Z",
        )
        .unwrap();
        pin_step3(
            &ccs,
            &owners,
            "solo",
            &"1".repeat(64),
            "solo@example.test",
            Some("pro"),
            "2026-12-14T19:00:00Z",
        )
        .unwrap();
        login_rollback::unpin_codex_as_agent(&ccs, "solo").unwrap();
        let fp = review(&ccs, "solo", false).unwrap();
        remove(&ccs, &owners, "solo", &fp).unwrap();
        assert_eq!(
            pin_step3(
                &ccs,
                &owners,
                "solo",
                &"3".repeat(64),
                "solo3@example.test",
                Some("pro"),
                "2026-12-14T19:00:00Z",
            ),
            Ok(())
        );
    }

    #[test]
    fn a_default_unpinned_account_stays_refused_after_adding_another() {
        let scope = tempfile::tempdir().unwrap();
        let root = scope.path().canonicalize().unwrap();
        let (ccs, owners) = step3_fixture_with_owners(&root);
        pin_step3(
            &ccs,
            &owners,
            "solo",
            &"1".repeat(64),
            "solo@example.test",
            Some("pro"),
            "2026-12-14T19:00:00Z",
        )
        .unwrap();
        pin_step3(
            &ccs,
            &owners,
            "other",
            &"2".repeat(64),
            "other@example.test",
            Some("pro"),
            "2026-12-14T19:00:00Z",
        )
        .unwrap();
        let mut reg = registry(&ccs).unwrap();
        reg.default = Some("solo".into());
        std::fs::write(
            ccs.join("codex-profiles.yaml"),
            codex_registry::emit(&reg).unwrap(),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(
                ccs.join("codex-profiles.yaml"),
                std::fs::Permissions::from_mode(0o600),
            )
            .unwrap();
        }
        login_rollback::unpin_codex_as_agent(&ccs, "solo").unwrap();
        assert_eq!(review(&ccs, "solo", false), Err(RemoveError::Default));
        pin_step3(
            &ccs,
            &owners,
            "third",
            &"3".repeat(64),
            "third@example.test",
            Some("pro"),
            "2026-12-14T19:00:00Z",
        )
        .unwrap();
        assert_eq!(review(&ccs, "solo", false), Err(RemoveError::Default));
    }

    #[test]
    fn step3_pin_rolls_back_registry_on_switch_failure_and_reports_failed_undo() {
        let scope = tempfile::tempdir().unwrap();
        let root = scope.path().canonicalize().unwrap();
        let (ccs, owners) = step3_fixture_with_owners(&root);
        let reg_path = ccs.join("codex-profiles.yaml");

        let err = pin_step3_ops(
            &ccs,
            &owners,
            "extra",
            &"b".repeat(64),
            "extra@example.test",
            Some("pro"),
            "2026-12-14T19:00:00Z",
            |metadata, dir, bytes| metadata.writer().codex_metadata(dir, bytes),
            |_, _, _, _| {
                Err(PinError::Failure(aac_core::Failure::new(
                    aac_core::Cause::Busy,
                    "locked",
                )))
            },
            login_rollback::unpin_codex_with,
        );
        assert_eq!(err, Err(Step3PinError::Busy));
        assert!(!codex_registry::read(&reg_path).unwrap().has("extra"));
        assert!(
            !login_rollback::read_switch(&ccs)
                .unwrap()
                .unwrap()
                .codex
                .unwrap()
                .contains_key("extra")
        );

        let mut reg_writes = 0usize;
        let err = pin_step3_ops(
            &ccs,
            &owners,
            "extra",
            &"b".repeat(64),
            "extra@example.test",
            Some("pro"),
            "2026-12-14T19:00:00Z",
            |metadata, dir, bytes| {
                reg_writes += 1;
                if reg_writes == 1 {
                    metadata.writer().codex_metadata(dir, bytes)
                } else {
                    Err(std::io::Error::other("enospc"))
                }
            },
            |_, _, _, _| {
                Err(PinError::Failure(aac_core::Failure::new(
                    aac_core::Cause::NotWritable,
                    "enospc",
                )))
            },
            login_rollback::unpin_codex_with,
        );
        assert_eq!(
            err,
            Err(Step3PinError::RollbackFailed(PinRollbackState::Unpinned))
        );
        assert!(codex_registry::read(&reg_path).unwrap().has("extra"));
        assert!(
            !login_rollback::read_switch(&ccs)
                .unwrap()
                .unwrap()
                .codex
                .unwrap()
                .contains_key("extra")
        );
    }

    #[test]
    fn step3_remove_unpins_first_restores_pin_on_registry_failure_and_reports_failed_undo() {
        let scope = tempfile::tempdir().unwrap();
        let root = scope.path().canonicalize().unwrap();
        let (ccs, owners) = step3_fixture_with_owners(&root);
        let reg_path = ccs.join("codex-profiles.yaml");
        let new_id = "b".repeat(64);
        pin_step3(
            &ccs,
            &owners,
            "extra",
            &new_id,
            "extra@example.test",
            Some("pro"),
            "2026-12-14T19:00:00Z",
        )
        .unwrap();

        let fp = review(&ccs, "extra", false).unwrap();
        let err = remove_step3_ops(
            &ccs,
            &owners,
            "extra",
            &fp,
            login_rollback::unpin_codex_with,
            login_rollback::pin_codex_with,
            |_, _, _| Err(std::io::Error::other("enospc")),
        );
        assert_eq!(err, Err(RemoveError::Failed));
        assert!(codex_registry::read(&reg_path).unwrap().has("extra"));
        assert_eq!(
            login_rollback::read_switch(&ccs)
                .unwrap()
                .unwrap()
                .codex
                .unwrap()["extra"]
                .identity,
            new_id
        );

        let fp2 = review(&ccs, "extra", false).unwrap();
        let err = remove_step3_ops(
            &ccs,
            &owners,
            "extra",
            &fp2,
            login_rollback::unpin_codex_with,
            |_, _, _, _| {
                Err(PinError::Failure(aac_core::Failure::new(
                    aac_core::Cause::NotWritable,
                    "enospc",
                )))
            },
            |_, _, _| Err(std::io::Error::other("enospc")),
        );
        assert_eq!(
            err,
            Err(RemoveError::RollbackFailed(RemoveRollbackState::Unpinned))
        );
        assert!(codex_registry::read(&reg_path).unwrap().has("extra"));
        assert!(
            !login_rollback::read_switch(&ccs)
                .unwrap()
                .unwrap()
                .codex
                .unwrap()
                .contains_key("extra")
        );
    }

    #[test]
    fn step3_pin_handles_post_rename_sync_error_and_unpin_failure() {
        let scope = tempfile::tempdir().unwrap();
        let root = scope.path().canonicalize().unwrap();
        let (ccs, owners) = step3_fixture_with_owners(&root);
        let reg_path = ccs.join("codex-profiles.yaml");

        let err = pin_step3_ops(
            &ccs,
            &owners,
            "extra",
            &"b".repeat(64),
            "extra@example.test",
            Some("pro"),
            "2026-12-14T19:00:00Z",
            |metadata, dir, bytes| metadata.writer().codex_metadata(dir, bytes),
            |dir, store, name, pin| {
                login_rollback::pin_codex_with(dir, store, name, pin).unwrap();
                Err(PinError::Failure(aac_core::Failure::new(
                    aac_core::Cause::NotWritable,
                    "folder sync failed",
                )))
            },
            login_rollback::unpin_codex_with,
        );
        assert_eq!(err, Err(Step3PinError::WriteFailed));
        assert!(!codex_registry::read(&reg_path).unwrap().has("extra"));
        assert!(
            !login_rollback::read_switch(&ccs)
                .unwrap()
                .unwrap()
                .codex
                .unwrap()
                .contains_key("extra")
        );

        let err = pin_step3_ops(
            &ccs,
            &owners,
            "extra",
            &"b".repeat(64),
            "extra@example.test",
            Some("pro"),
            "2026-12-14T19:00:00Z",
            |metadata, dir, bytes| metadata.writer().codex_metadata(dir, bytes),
            |dir, store, name, pin| {
                login_rollback::pin_codex_with(dir, store, name, pin).unwrap();
                Err(PinError::Failure(aac_core::Failure::new(
                    aac_core::Cause::NotWritable,
                    "folder sync failed",
                )))
            },
            |_, _, _| {
                Err(aac_core::Failure::new(
                    aac_core::Cause::NotWritable,
                    "enospc",
                ))
            },
        );
        assert_eq!(
            err,
            Err(Step3PinError::RollbackFailed(PinRollbackState::StillPinned))
        );
        assert!(codex_registry::read(&reg_path).unwrap().has("extra"));
        assert!(
            login_rollback::read_switch(&ccs)
                .unwrap()
                .unwrap()
                .codex
                .unwrap()
                .contains_key("extra")
        );

        let scope2 = tempfile::tempdir().unwrap();
        let root2 = scope2.path().canonicalize().unwrap();
        let (ccs2, owners2) = step3_fixture_with_owners(&root2);
        let reg_path2 = ccs2.join("codex-profiles.yaml");
        let err = pin_step3_ops(
            &ccs2,
            &owners2,
            "extra",
            &"b".repeat(64),
            "extra@example.test",
            Some("pro"),
            "2026-12-14T19:00:00Z",
            |metadata, dir, bytes| metadata.writer().codex_metadata(dir, bytes),
            |dir, store, name, pin| {
                login_rollback::pin_codex_with(dir, store, name, pin).unwrap();
                Err(PinError::Failure(aac_core::Failure::new(
                    aac_core::Cause::NotWritable,
                    "folder sync failed",
                )))
            },
            |dir, store, name| {
                login_rollback::unpin_codex_with(dir, store, name).unwrap();
                Err(aac_core::Failure::new(
                    aac_core::Cause::NotWritable,
                    "unpin folder sync failed",
                ))
            },
        );
        assert_eq!(err, Err(Step3PinError::WriteFailed));
        assert!(!codex_registry::read(&reg_path2).unwrap().has("extra"));
        assert!(
            !login_rollback::read_switch(&ccs2)
                .unwrap()
                .unwrap()
                .codex
                .unwrap()
                .contains_key("extra")
        );
    }

    #[test]
    fn step3_pin_repairs_orphan_pin_and_remove_cleans_orphan_pin() {
        let scope = tempfile::tempdir().unwrap();
        let root = scope.path().canonicalize().unwrap();
        let (ccs, owners) = step3_fixture_with_owners(&root);
        let reg_path = ccs.join("codex-profiles.yaml");
        let orphan_id = "b".repeat(64);
        login_rollback::pin_codex_as_agent(
            &ccs,
            "extra",
            CodexPin {
                identity: orphan_id.clone(),
                email: "extra@example.test".into(),
            },
        )
        .unwrap();
        assert!(!codex_registry::read(&reg_path).unwrap().has("extra"));

        assert_eq!(
            pin_step3(
                &ccs,
                &owners,
                "extra",
                &"c".repeat(64),
                "other@example.test",
                Some("pro"),
                "2026-12-14T19:00:00Z",
            ),
            Err(Step3PinError::NameInUse)
        );
        assert_eq!(
            pin_step3(
                &ccs,
                &owners,
                "othername",
                &orphan_id,
                "extra@example.test",
                Some("pro"),
                "2026-12-14T19:00:00Z",
            ),
            Err(Step3PinError::DuplicateIdentity(Some("extra".into())))
        );

        pin_step3(
            &ccs,
            &owners,
            "extra",
            &orphan_id,
            "EXTRA@example.test",
            Some("pro"),
            "2026-12-14T19:00:00Z",
        )
        .unwrap();
        assert!(codex_registry::read(&reg_path).unwrap().has("extra"));
        assert_eq!(
            login_rollback::read_switch(&ccs)
                .unwrap()
                .unwrap()
                .codex
                .unwrap()["extra"]
                .identity,
            orphan_id
        );

        let orphan2_id = "d".repeat(64);
        login_rollback::pin_codex_as_agent(
            &ccs,
            "orphan",
            CodexPin {
                identity: orphan2_id,
                email: "orphan@example.test".into(),
            },
        )
        .unwrap();
        assert!(!codex_registry::read(&reg_path).unwrap().has("orphan"));
        let fp = review(&ccs, "orphan", false).unwrap();
        remove_step3_ops(
            &ccs,
            &owners,
            "orphan",
            &fp,
            login_rollback::unpin_codex_with,
            login_rollback::pin_codex_with,
            |_, _, _| panic!("pin-only remove must not write codex-profiles.yaml"),
        )
        .unwrap();
        assert!(
            !login_rollback::read_switch(&ccs)
                .unwrap()
                .unwrap()
                .codex
                .unwrap()
                .contains_key("orphan")
        );
        let reg_after = codex_registry::read(&reg_path).unwrap();
        assert!(reg_after.has("existing") && reg_after.has("extra"));
    }

    #[test]
    fn step3_remove_rereads_switch_after_unpin_and_repin_errors() {
        let scope = tempfile::tempdir().unwrap();
        let root = scope.path().canonicalize().unwrap();
        let (ccs, owners) = step3_fixture_with_owners(&root);
        let reg_path = ccs.join("codex-profiles.yaml");
        pin_step3(
            &ccs,
            &owners,
            "extra",
            &"b".repeat(64),
            "extra@example.test",
            Some("pro"),
            "2026-12-14T19:00:00Z",
        )
        .unwrap();

        let fp = review(&ccs, "extra", false).unwrap();
        remove_step3_ops(
            &ccs,
            &owners,
            "extra",
            &fp,
            |dir, store, name| {
                login_rollback::unpin_codex_with(dir, store, name).unwrap();
                Err(aac_core::Failure::new(
                    aac_core::Cause::NotWritable,
                    "folder sync failed",
                ))
            },
            login_rollback::pin_codex_with,
            |metadata, dir, bytes| metadata.writer().codex_metadata(dir, bytes),
        )
        .unwrap();
        assert!(!codex_registry::read(&reg_path).unwrap().has("extra"));
        assert!(
            !login_rollback::read_switch(&ccs)
                .unwrap()
                .unwrap()
                .codex
                .unwrap()
                .contains_key("extra")
        );

        pin_step3(
            &ccs,
            &owners,
            "extra2",
            &"c".repeat(64),
            "extra2@example.test",
            Some("pro"),
            "2026-12-14T19:05:00Z",
        )
        .unwrap();
        let fp2 = review(&ccs, "extra2", false).unwrap();
        let err = remove_step3_ops(
            &ccs,
            &owners,
            "extra2",
            &fp2,
            login_rollback::unpin_codex_with,
            |dir, store, name, pin| {
                login_rollback::pin_codex_with(dir, store, name, pin).unwrap();
                Err(PinError::Failure(aac_core::Failure::new(
                    aac_core::Cause::NotWritable,
                    "repin folder sync failed",
                )))
            },
            |_, _, _| Err(std::io::Error::other("enospc")),
        );
        assert_eq!(
            err,
            Err(RemoveError::RollbackFailed(RemoveRollbackState::Restored))
        );
        assert!(codex_registry::read(&reg_path).unwrap().has("extra2"));
        assert!(
            login_rollback::read_switch(&ccs)
                .unwrap()
                .unwrap()
                .codex
                .unwrap()
                .contains_key("extra2")
        );
    }

    #[test]
    fn step3_pin_reports_rollback_record_damaged_for_corrupt_manifest() {
        let scope = tempfile::tempdir().unwrap();
        let root = scope.path().canonicalize().unwrap();
        let (ccs, owners) = step3_fixture_with_owners(&root);
        let manifest = ccs.join("disabled-rollback/manifest.json");
        std::fs::create_dir_all(manifest.parent().unwrap()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(
                manifest.parent().unwrap(),
                std::fs::Permissions::from_mode(0o700),
            )
            .unwrap();
        }
        std::fs::write(&manifest, b"{not valid json").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&manifest, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        assert_eq!(
            pin_step3(
                &ccs,
                &owners,
                "extra",
                &"b".repeat(64),
                "extra@example.test",
                Some("pro"),
                "2026-12-14T19:00:00Z",
            ),
            Err(Step3PinError::RollbackRecordDamaged)
        );
    }

    #[test]
    fn step3_pin_holds_manifest_lease_against_restore_between_guard_and_registry_write() {
        let scope = tempfile::tempdir().unwrap();
        let root = scope.path().canonicalize().unwrap();
        let (ccs, owners) = step3_fixture_with_owners(&root);
        let places = login_rollback::Places {
            home: root.join("home"),
            ccs: ccs.clone(),
        };
        std::fs::create_dir_all(&places.home).unwrap();
        let auth_path = ccs.join("codex-instances/fresh/auth.json");
        std::fs::create_dir_all(auth_path.parent().unwrap()).unwrap();
        std::fs::write(&auth_path, b"{\"tokens\":\"old-fresh-login\"}").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&auth_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        login_rollback::quarantine(
            &places,
            &[login_rollback::Planned {
                kind: login_rollback::Kind::CodexSaved,
                profile: "fresh".into(),
            }],
            None,
            "2026-12-14T19:00:00Z",
            "aac-agent --logins-restore",
        )
        .unwrap();
        let manifest_path = ccs.join("disabled-rollback/manifest.json");
        let manifest_bytes = std::fs::read(&manifest_path).unwrap();
        std::fs::remove_file(&manifest_path).unwrap();
        std::fs::remove_dir(auth_path.parent().unwrap()).unwrap();

        let mut restore_refused = false;
        let err = pin_step3_ops(
            &ccs,
            &owners,
            "fresh",
            &"b".repeat(64),
            "fresh@example.test",
            Some("pro"),
            "2026-12-14T19:00:00Z",
            |metadata, dir, bytes| {
                std::fs::write(&manifest_path, &manifest_bytes).unwrap();
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::set_permissions(
                        &manifest_path,
                        std::fs::Permissions::from_mode(0o600),
                    )
                    .unwrap();
                }
                restore_refused = login_rollback::restore(&places, "2026-12-14T19:00:00Z").is_err();
                metadata.writer().codex_metadata(dir, bytes)
            },
            login_rollback::pin_codex_with,
            login_rollback::unpin_codex_with,
        );
        assert_eq!(err, Ok(()));
        assert!(restore_refused);
        assert!(!auth_path.exists());
        assert!(ccs.join("disabled-rollback/0001.moved").exists());
    }
}
