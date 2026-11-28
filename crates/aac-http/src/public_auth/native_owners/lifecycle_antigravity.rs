//! Guarded writes to the shared Antigravity saved-profile registry.
use super::{
    NativeOwners, lifecycle_codex::RemoveError, lifecycle_maintenance,
    lifecycle_registry::antigravity_preflight, lifecycle_remove,
};
use crate::{
    antigravity_host::Host,
    antigravity_renewal::{self, Effect, Outcome},
    antigravity_runtime::{self as runtime, LiveIdentity, ProfileRecord, RegistryState},
    public_auth::storage,
    signin_callbacks,
};
use aac_core::signin::ErrorCode;
use aac_files::{profile_staging, profile_writes::AntigravityMaintenanceLease, read};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub(crate) const CREDENTIAL: &str = ".gemini/antigravity-cli/antigravity-oauth-token";
pub(crate) const FORMAT: &str = "antigravity-consumer-json";
pub(crate) const ORIGIN: &str = "https://accounts.google.com";
pub(crate) const BUS: &str = r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:tmpdir=/tmp</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#;

pub(super) struct Stage {
    root: PathBuf,
    directory: String,
    marker: String,
    device: u64,
    inode: u64,
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = profile_staging::cleanup_antigravity(&self.root, &self.directory);
        let _ = profile_staging::remove_antigravity_marker(
            &self.root,
            &self.marker,
            self.device,
            self.inode,
        );
    }
}

impl Stage {
    pub(super) fn prepare(
        root: PathBuf,
        job: &str,
        profile: &str,
    ) -> Result<(Self, Value), ErrorCode> {
        let home = std::env::home_dir().ok_or(ErrorCode::WriteFailed)?;
        if let Some(reason) = antigravity_preflight(Some(&home)) {
            return Err(if reason == "tool_missing" {
                ErrorCode::ToolMissing
            } else {
                ErrorCode::WriteFailed
            });
        }
        let directory = format!(
            ".staging-{}",
            job.strip_prefix("job_").ok_or(ErrorCode::WriteFailed)?
        );
        let marker = format!("{profile}.running");
        let parent = root.join("antigravity-signin");
        let path = parent.join(&marker);
        let temporary = format!(
            ".marker-{}",
            storage::hex(&storage::random::<8>().map_err(|_| ErrorCode::WriteFailed)?)
        );
        let holder = lifecycle_maintenance::holder_record().ok_or(ErrorCode::WriteFailed)?;
        profile_staging::antigravity_root(&root).map_err(|_| ErrorCode::WriteFailed)?;
        if let Ok((device, inode)) = profile_staging::marker_identity(&path)
            && !lifecycle_maintenance::antigravity_signin_running(&root, profile)
        {
            let _ = profile_staging::remove_antigravity_marker(&root, &marker, device, inode);
        }
        if !profile_staging::claim_antigravity_marker(&root, &marker, &temporary, holder.as_bytes())
            .map_err(|_| ErrorCode::WriteFailed)?
        {
            return Err(ErrorCode::WriteFailed);
        }
        let (device, inode) =
            profile_staging::marker_identity(&path).map_err(|_| ErrorCode::WriteFailed)?;
        let stage = Self {
            root,
            directory,
            marker,
            device,
            inode,
        };
        profile_staging::prepare_antigravity(&stage.root, &stage.directory, BUS.as_bytes())
            .map_err(|_| ErrorCode::WriteFailed)?;
        let args = stage.command(&home).ok_or(ErrorCode::WriteFailed)?;
        Ok((stage, args))
    }

    fn staging_home(&self) -> PathBuf {
        self.root
            .join("antigravity-signin")
            .join(&self.directory)
            .join("home")
    }

    fn command(&self, home: &Path) -> Option<Value> {
        let stage = self.staging_home();
        let parent = stage.parent()?;
        let leaf = "/sys/kernel/security/apparmor/.access";
        let runtime_dir = format!("/run/user/{}", crate::antigravity_probes::current_uid()?);
        let env = Value::Object(
            std::env::vars_os()
                .filter_map(|(key, value)| {
                    Some((key.into_string().ok()?, json!(value.into_string().ok()?)))
                })
                .collect(),
        );
        let sandbox = signin_callbacks::antigravity_sandbox(
            parent.join("session-bus.conf").to_str()?,
            stage.join(".gemini").to_str()?,
            parent.join("browser-stubs").to_str()?,
            home.to_str()?,
            home.join(".local/bin/agy").to_str()?,
            read::stat(Path::new(leaf))
                .is_ok_and(|stat| stat.file)
                .then_some(leaf),
            read::stat(Path::new(&runtime_dir))
                .is_ok_and(|stat| stat.dir)
                .then_some(runtime_dir.as_str()),
            &env,
        )?;
        let args = sandbox["sandboxArgs"].as_array()?;
        Some(json!({
            "file": "/usr/bin/bwrap",
            "args": args,
            "env": sandbox["env"],
            "pty": false,
            "antigravityDriver": {
                "tokenPath": stage.join(CREDENTIAL).to_str()?,
                "origin": ORIGIN,
            }
        }))
    }

    fn credential(&self) -> Option<Vec<u8>> {
        profile_staging::antigravity_token(&self.root, &self.directory)
    }
}

pub(super) fn current(root: &Path) -> Result<(Value, Option<RegistryState>), ErrorCode> {
    if let Some((document, parsed, _)) = runtime::read_document(root) {
        return Ok((document, Some(parsed)));
    }
    match runtime::newest_generation(&root.join("antigravity-profiles")) {
        Ok(None) => Ok((
            json!({"version":1,"revision":0,"profiles":[],"active":null,"transaction":null}),
            None,
        )),
        _ => Err(ErrorCode::WriteFailed),
    }
}

pub(super) fn install(
    native: &NativeOwners,
    stage: &Stage,
    profile: &str,
    add: bool,
    stopped: impl Fn() -> bool,
) -> Result<LiveIdentity, ErrorCode> {
    let root = native.agents.root();
    let host = native
        .usage
        .as_ref()
        .and_then(|usage| usage.antigravity.as_ref())
        .ok_or(ErrorCode::WriteFailed)?;
    let bytes = stage.credential().ok_or(ErrorCode::WriteFailed)?;
    let holder = lifecycle_maintenance::holder_record().ok_or(ErrorCode::WriteFailed)?;
    AntigravityMaintenanceLease::initialize(root).map_err(|_| ErrorCode::WriteFailed)?;
    let lease = AntigravityMaintenanceLease::claim(root, holder.as_bytes())
        .map_err(|_| ErrorCode::WriteFailed)?;
    let (previous, parsed) = current(root)?;
    if stopped() {
        return Err(ErrorCode::WriteFailed);
    }
    let profiles = parsed
        .as_ref()
        .map_or(&[][..], |parsed| parsed.profiles.as_slice());
    let existing = profiles.iter().find(|record| record.id == profile);
    if add && (existing.is_some() || profiles.len() >= 16) || !add && existing.is_none() {
        return Err(ErrorCode::WriteFailed);
    }
    let identity = host
        .validate_credential(&bytes)
        .ok_or(ErrorCode::WriteFailed)?;
    let now = storage::now();
    if identity
        .age_ms(now)
        .is_none_or(|age| !(-60_000..=300_000).contains(&age))
    {
        return Err(ErrorCode::WriteFailed);
    }
    let key = identity.identity_key();
    if existing.is_some_and(|profile| profile.identity_key != key) {
        return Err(ErrorCode::IdentityMismatch);
    }
    if profiles.iter().any(|record| {
        record.id != profile && (record.identity_key == key || record.email == identity.email)
    }) {
        return Err(ErrorCode::DuplicateIdentity);
    }
    let live = existing.and_then(|record| live_to_renew(root, host, record));
    if stopped() {
        return Err(ErrorCode::Timeout);
    }
    let started = storage::iso(now).ok_or(ErrorCode::WriteFailed)?;
    let fingerprint = runtime::sha256_hex(&bytes);
    let mut next = previous.clone();
    let rows = next["profiles"]
        .as_array_mut()
        .ok_or(ErrorCode::WriteFailed)?;
    runtime::replace_profile_row(
        rows,
        profile,
        json!({
            "id":profile,"email":identity.email,"identityKey":key,"plan":identity.plan,
            "credential":{"fingerprint":fingerprint,"format":FORMAT,
                "identity":{"email":identity.email,"subject":identity.subject,"plan":identity.plan,
                    "verifiedAt":identity.verified_at,"source":identity.source},
                "savedAt":started}
        }),
    );
    let save = || -> Result<bool, ErrorCode> {
        lease
            .writer()
            .antigravity_credential(root, profile, &fingerprint, &bytes)
            .map_err(|_| ErrorCode::WriteFailed)?;
        if stopped() {
            return Err(ErrorCode::Timeout);
        }
        publish(root, &lease, next.clone()).ok_or(ErrorCode::WriteFailed)?;
        let previous = existing.map(|record| record.credential.fingerprint.as_str());
        if let Ok(left) = lease
            .writer()
            .antigravity_prune(root, profile, &fingerprint, previous)
            && left > 0
        {
            eprintln!("accounts.antigravity.credentials.left_in_place count={left}");
        }
        Ok(true)
    };
    if let Some(expected) = live {
        let outcome =
            tokio::runtime::Handle::current().block_on(antigravity_renewal::run(|step| {
                std::future::ready(match step {
                    Effect::Save => save(),
                    Effect::Install => Ok(host.install_native_credential(&bytes, &expected)),
                    Effect::Verify => Ok(host
                        .read_native_credential()
                        .is_some_and(|(_, value)| value == fingerprint)),
                    Effect::Restore => {
                        if existing
                            .and_then(|record| runtime::read_credential_bytes(root, record))
                            .is_none()
                        {
                            return std::future::ready(Ok(false));
                        }
                        let mut restore = previous.clone();
                        restore["revision"] =
                            json!(next["revision"].as_i64().unwrap_or_default() + 1);
                        Ok(publish(root, &lease, restore).is_some())
                    }
                })
            }))?;
        match outcome {
            Outcome::Renewed => {}
            Outcome::Restored => return Err(ErrorCode::WriteFailed),
            Outcome::ProfileOnly => return Err(ErrorCode::LiveLoginNotUpdated),
        }
    } else {
        save()?;
    }
    Ok(identity)
}

fn live_to_renew(root: &Path, host: &Host, profile: &ProfileRecord) -> Option<String> {
    let (bytes, fingerprint) = host.read_native_credential()?;
    if fingerprint == profile.credential.fingerprint {
        return Some(fingerprint);
    }
    if let Some(identity) = host.validate_credential(&bytes) {
        return (identity.identity_key() == profile.identity_key).then_some(fingerprint);
    }
    let saved = runtime::read_credential_bytes(root, profile)?;
    storage::same(&grant_digest(&bytes)?, &grant_digest(&saved)?).then_some(fingerprint)
}

fn grant_digest(bytes: &[u8]) -> Option<String> {
    let json: Value = serde_json::from_slice(bytes).ok()?;
    let token = json["token"]["refresh_token"].as_str()?;
    (!token.is_empty()).then(|| storage::sha(token))
}

pub(super) fn review(native: &NativeOwners, name: &str) -> Result<String, RemoveError> {
    let root = native.agents.root();
    let (document, state, _) = document(root, name)?;
    if exists(&root.join("antigravity-profiles/.transaction-lock"))? {
        return Err(RemoveError::Busy);
    }
    guard(native, &document, &state, name)?;
    Ok(fingerprint(&document))
}

fn document(root: &Path, name: &str) -> Result<(Value, RegistryState, i64), RemoveError> {
    if !runtime::profile_id_ok(name) {
        return Err(RemoveError::Missing);
    }
    let (document, state, generation) = runtime::read_document(root).ok_or(RemoveError::Missing)?;
    if state.profile(name).is_none() {
        return Err(RemoveError::Missing);
    }
    Ok((document, state, generation))
}

fn exists(path: &Path) -> Result<bool, RemoveError> {
    read::entry_exists(path).map_err(|_| RemoveError::Failed)
}

// Tests pin the home `guard` checks on their own thread, so a real Antigravity sign-in on the
// computer running them can never change the outcome (or be read at all).
#[cfg(test)]
thread_local! {
    static TEST_HOME: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// The home whose native Antigravity sign-in `guard` compares with the profile being removed.
fn signed_in_home() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(home) = TEST_HOME.with(|pinned| pinned.borrow().clone()) {
        return Some(home);
    }
    std::env::home_dir()
}

fn guard(
    native: &NativeOwners,
    _document: &Value,
    state: &RegistryState,
    name: &str,
) -> Result<(), RemoveError> {
    if state.active_for(name).is_some() {
        return Err(RemoveError::Active);
    }
    let profile = state.profile(name).ok_or(RemoveError::Missing)?;
    let home = signed_in_home().ok_or(RemoveError::Failed)?;
    if exists(&home.join(CREDENTIAL))? {
        let host = native
            .usage
            .as_ref()
            .and_then(|usage| usage.antigravity.as_ref())
            .ok_or(RemoveError::Failed)?;
        let (credential, fingerprint) = host.read_native_credential().ok_or(RemoveError::Failed)?;
        if fingerprint == profile.credential.fingerprint {
            return Err(RemoveError::Active);
        }
        let identity = host
            .validate_credential(&credential)
            .ok_or(RemoveError::Failed)?;
        if identity.identity_key() == profile.identity_key {
            return Err(RemoveError::Active);
        }
    }
    let root = native.agents.root();
    if lifecycle_remove::running(native, &format!("antigravity:profile:{name}"))
        || lifecycle_maintenance::antigravity_signin_running(root, name)
    {
        return Err(RemoveError::Running);
    }
    Ok(())
}

fn fingerprint(document: &Value) -> String {
    storage::sha(&document.to_string())
}

pub(super) fn remove(native: &NativeOwners, name: &str, reviewed: &str) -> Result<(), RemoveError> {
    let root = native.agents.root();
    let record = lifecycle_maintenance::holder_record().ok_or(RemoveError::Failed)?;
    let lease = AntigravityMaintenanceLease::claim(root, record.as_bytes())
        .map_err(|_| RemoveError::Busy)?;
    let (mut document, state, _) = document(root, name)?;
    guard(native, &document, &state, name)?;
    if reviewed != fingerprint(&document) {
        return Err(RemoveError::Stale);
    }
    let profiles = document["profiles"]
        .as_array_mut()
        .ok_or(RemoveError::Failed)?;
    profiles.retain(|profile| profile["id"].as_str() != Some(name));
    publish(root, &lease, document).ok_or(RemoveError::Failed)?;
    let left = lease.writer().antigravity_discard(root, name).unwrap_or(1);
    if left > 0 {
        eprintln!("accounts.remove.left_in_place provider=antigravity count={left}");
    }
    Ok(())
}

/// Rename an Antigravity profile's display label. The profile id, its folders and its saved
/// sign-in never change; clearing the label shows the email again.
pub(super) fn rename(root: &Path, name: &str, label: Option<String>) -> Result<Value, RemoveError> {
    let holder = lifecycle_maintenance::holder_record().ok_or(RemoveError::Failed)?;
    AntigravityMaintenanceLease::initialize(root).map_err(|_| RemoveError::Failed)?;
    // The claim is the activation's own transaction lock: one already held answers Busy.
    let lease = AntigravityMaintenanceLease::claim(root, holder.as_bytes())
        .map_err(|_| RemoveError::Busy)?;
    let (mut document, state, _) = document(root, name)?;
    let email = state
        .profile(name)
        .ok_or(RemoveError::Missing)?
        .email
        .clone();
    let entry = document["profiles"]
        .as_array_mut()
        .and_then(|rows| rows.iter_mut().find(|row| row["id"].as_str() == Some(name)))
        .and_then(Value::as_object_mut)
        .ok_or(RemoveError::Missing)?;
    match &label {
        Some(text) => {
            entry.insert("label".to_owned(), json!(text));
        }
        None => {
            entry.remove("label");
        }
    }
    publish(root, &lease, document).ok_or(RemoveError::Failed)?;
    Ok(json!({
        "id": format!("antigravity:profile:{name}"),
        "provider": "antigravity",
        "label": label.unwrap_or(email),
    }))
}

fn publish(root: &Path, lease: &AntigravityMaintenanceLease, mut document: Value) -> Option<()> {
    let generation = document["revision"].as_i64()?.checked_add(1)?;
    document["revision"] = json!(generation);
    document["transaction"] = Value::Null;
    runtime::validate_state(&document)?;
    lease
        .writer()
        .antigravity_index(
            root,
            &format!("{generation:012}"),
            &aac_views::js_json::write(&document),
        )
        .ok()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::public_auth::{DashboardEvents, HubCache, native_owners::Groups};
    use std::fs;
    use std::sync::Weak;

    fn set_mode(path: &Path, mode: u32) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        }
        #[cfg(not(unix))]
        let _ = (path, mode);
    }

    fn write_private(path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
            set_mode(parent, 0o700);
        }
        fs::write(path, bytes).unwrap();
        set_mode(path, 0o600);
    }

    #[test]
    fn legacy_stuck_transaction_does_not_block_remove_and_is_cleared_while_lock_still_blocks() {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        set_mode(&root, 0o700);
        // A private, signed-out home: the host user's real sign-in must not decide the guard.
        let home = root.join("home");
        fs::create_dir(&home).unwrap();
        TEST_HOME.with(|pinned| *pinned.borrow_mut() = Some(home.clone()));
        let cred_a = b"fixture-credential-a";
        let cred_b = b"fixture-credential-b";
        let fp_a = runtime::sha256_hex(cred_a);
        let fp_b = runtime::sha256_hex(cred_b);
        let id_a = json!({
            "email": "alpha@example.com",
            "subject": "sub-alpha",
            "plan": "Google AI Pro",
            "verifiedAt": "2026-10-01T16:40:00.000Z",
            "source": "provider-userinfo"
        });
        let id_b = json!({
            "email": "beta@example.com",
            "subject": "sub-beta",
            "plan": "Google AI Pro",
            "verifiedAt": "2026-10-01T16:40:00.000Z",
            "source": "provider-userinfo"
        });
        let key_a = LiveIdentity::from_value(&id_a).unwrap().identity_key();
        let key_b = LiveIdentity::from_value(&id_b).unwrap().identity_key();
        let registry = json!({
            "version": 1,
            "revision": 1,
            "profiles": [
                {
                    "id": "alpha",
                    "email": "alpha@example.com",
                    "identityKey": key_a,
                    "plan": "Google AI Pro",
                    "credential": {
                        "fingerprint": fp_a,
                        "format": FORMAT,
                        "identity": id_a,
                        "savedAt": "2026-10-01T16:40:00.000Z"
                    }
                },
                {
                    "id": "beta",
                    "email": "beta@example.com",
                    "identityKey": key_b,
                    "plan": "Google AI Pro",
                    "credential": {
                        "fingerprint": fp_b,
                        "format": FORMAT,
                        "identity": id_b,
                        "savedAt": "2026-10-01T16:40:00.000Z"
                    }
                }
            ],
            "active": {"profileId": "alpha", "verifiedAt": "2026-10-01T16:40:00.000Z"},
            "transaction": {
                "id": "0123456789abcdef0123456789abcdef",
                "state": "recovery-required",
                "previousId": "alpha",
                "targetId": "beta",
                "startedAt": "2026-10-01T16:45:00.000Z"
            }
        });
        write_private(
            &root.join("antigravity-profiles/registry-000000000001.json"),
            registry.to_string().as_bytes(),
        );
        write_private(
            &root.join(format!(
                "antigravity-instances/alpha/ubuntu/credential-{fp_a}.bin"
            )),
            cred_a,
        );
        write_private(
            &root.join(format!(
                "antigravity-instances/beta/ubuntu/credential-{fp_b}.bin"
            )),
            cred_b,
        );
        let (tx, _rx) = tokio::sync::broadcast::channel(1);
        let (native, _jobs) = NativeOwners::start(
            root.clone(),
            Groups::default(),
            HubCache::default(),
            DashboardEvents(tx),
            Weak::new(),
            std::sync::Arc::new(crate::agent_transport::Agents::with_default(
                root.clone(),
                true,
            )),
        )
        .unwrap();

        // Real .transaction-lock still refuses review as Busy.
        let lock = root.join("antigravity-profiles/.transaction-lock");
        fs::create_dir(&lock).unwrap();
        set_mode(&lock, 0o700);
        assert!(matches!(review(&native, "beta"), Err(RemoveError::Busy)));
        fs::remove_dir(&lock).unwrap();

        // The guard reads the pinned home: a native sign-in there that no usage host can
        // compare refuses, and removing it lets the review through again.
        let native_token = home.join(CREDENTIAL);
        write_private(&native_token, b"{}");
        assert!(matches!(review(&native, "beta"), Err(RemoveError::Failed)));
        fs::remove_file(&native_token).unwrap();

        // Legacy stuck transaction does not block review/remove and is cleared to null on publish.
        let reviewed =
            review(&native, "beta").expect("stuck legacy transaction must not block review");
        remove(&native, "beta", &reviewed).expect("stuck legacy transaction must not block remove");
        let (next, parsed, rev) = runtime::read_document(&root).expect("updated registry");
        assert_eq!(rev, 2);
        assert!(
            next["transaction"].is_null(),
            "transaction must clear to null on write: {next}"
        );
        assert!(parsed.profile("beta").is_none());
        assert!(parsed.profile("alpha").is_some());
    }

    #[test]
    fn rename_changes_only_the_display_label_and_keeps_the_profile() {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        set_mode(&root, 0o700);
        let credential = b"fixture-credential-a";
        let fingerprint = runtime::sha256_hex(credential);
        let identity = json!({
            "email": "alpha@example.com",
            "subject": "sub-alpha",
            "plan": "Google AI Pro",
            "verifiedAt": "2026-10-01T16:40:00.000Z",
            "source": "provider-userinfo"
        });
        let key = LiveIdentity::from_value(&identity).unwrap().identity_key();
        let registry = json!({
            "version": 1, "revision": 1,
            "profiles": [{
                "id": "alpha", "email": "alpha@example.com", "identityKey": key, "plan": "Google AI Pro",
                "credential": {"fingerprint": fingerprint, "format": FORMAT, "identity": identity,
                    "savedAt": "2026-10-01T16:40:00.000Z"}
            }],
            "active": null, "transaction": null
        });
        write_private(
            &root.join("antigravity-profiles/registry-000000000001.json"),
            registry.to_string().as_bytes(),
        );
        let saved = root.join(format!(
            "antigravity-instances/alpha/ubuntu/credential-{fingerprint}.bin"
        ));
        write_private(&saved, credential);

        let account = rename(&root, "alpha", Some("Work Gemini".into())).unwrap();
        assert_eq!(
            account,
            json!({"id":"antigravity:profile:alpha","provider":"antigravity","label":"Work Gemini"})
        );
        let (next, parsed, revision) = runtime::read_document(&root).unwrap();
        assert_eq!(revision, 2);
        assert_eq!(next["profiles"][0]["id"], "alpha");
        assert_eq!(next["profiles"][0]["label"], "Work Gemini");
        let record = parsed.profile("alpha").unwrap();
        assert_eq!(record.label.as_deref(), Some("Work Gemini"));
        assert_eq!(record.credential.fingerprint, fingerprint);
        assert_eq!(fs::read(&saved).unwrap(), credential);

        // Clearing the name shows the email again; an unknown profile is missing.
        let account = rename(&root, "alpha", None).unwrap();
        assert_eq!(account["label"], "alpha@example.com");
        let (next, parsed, _) = runtime::read_document(&root).unwrap();
        assert!(next["profiles"][0].get("label").is_none());
        assert!(parsed.profile("alpha").unwrap().label.is_none());
        assert!(matches!(
            rename(&root, "ghost", Some("Nope".into())),
            Err(RemoveError::Missing)
        ));
        // A running activation refuses the rename.
        let lock = root.join("antigravity-profiles/.transaction-lock");
        fs::create_dir(&lock).unwrap();
        set_mode(&lock, 0o700);
        assert!(matches!(
            rename(&root, "alpha", Some("Later".into())),
            Err(RemoveError::Busy)
        ));
    }

    #[cfg(unix)]
    #[test]
    fn stage_command_uses_native_bwrap_and_antigravity_driver_with_zero_python() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let root = dir.path().join(".ccs");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&root).unwrap();
        let stage = Stage {
            root: root.clone(),
            directory: ".staging-0123456789abcdef".into(),
            marker: "work.running".into(),
            device: 0,
            inode: 0,
        };
        let cmd = stage.command(&home).expect("command built");
        assert_eq!(cmd["file"], "/usr/bin/bwrap");
        assert_eq!(cmd["pty"], false);
        assert!(
            !cmd.to_string().contains("python3") && !cmd.to_string().contains("signin_driver"),
            "unexpected python reference in command: {cmd}"
        );
        assert_eq!(cmd["antigravityDriver"]["origin"], ORIGIN);
        assert!(
            cmd["antigravityDriver"]["tokenPath"]
                .as_str()
                .unwrap()
                .ends_with(".gemini/antigravity-cli/antigravity-oauth-token")
        );
        // Prevent Drop from trying to clean nonexistent directories (it ignores errors cleanly).
        std::mem::forget(stage);
    }
}
