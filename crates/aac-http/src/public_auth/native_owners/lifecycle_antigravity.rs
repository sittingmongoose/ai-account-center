use super::{
    NativeOwners,
    lifecycle_codex::RemoveError,
    lifecycle_held::{self, Held, Step},
    lifecycle_jobs::Jobs,
    lifecycle_maintenance, lifecycle_remove,
};
use crate::{
    agent_transport::{Agents, Selector},
    antigravity_agy::OWNER_HOST_ID,
    antigravity_runtime::{self as runtime, LiveIdentity, RegistryState},
    public_auth::storage,
};
use aac_agent::antigravity_profile;
use aac_core::signin::{ErrorCode, Remark};
use aac_files::{
    profile_staging,
    profile_writes::{AntigravityMaintenanceLease, antigravity_holder_record},
    read,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Arc,
};

pub(crate) const CREDENTIAL: &str = ".gemini/antigravity-cli/antigravity-oauth-token";
pub(crate) const ORIGIN: &str = "https://accounts.google.com";
const VERB: &str = "antigravity-signin";

struct Marker {
    root: PathBuf,
    name: String,
    device: u64,
    inode: u64,
}

impl Drop for Marker {
    fn drop(&mut self) {
        let _ = profile_staging::remove_antigravity_marker(
            &self.root,
            &self.name,
            self.device,
            self.inode,
        );
    }
}

impl Marker {
    fn claim(root: PathBuf, profile: &str) -> Result<Self, ErrorCode> {
        let name = format!("{profile}.running");
        let path = root.join("antigravity-signin").join(&name);
        let temporary = format!(
            ".marker-{}",
            storage::hex(&storage::random::<8>().map_err(|_| ErrorCode::WriteFailed)?)
        );
        let holder = antigravity_holder_record().ok_or(ErrorCode::WriteFailed)?;
        profile_staging::antigravity_root(&root).map_err(|_| ErrorCode::WriteFailed)?;
        if let Ok((device, inode)) = profile_staging::marker_identity(&path)
            && !lifecycle_maintenance::antigravity_signin_running(&root, profile)
        {
            let _ = profile_staging::remove_antigravity_marker(&root, &name, device, inode);
        }
        if !profile_staging::claim_antigravity_marker(&root, &name, &temporary, holder.as_bytes())
            .map_err(|_| ErrorCode::WriteFailed)?
        {
            return Err(ErrorCode::WriteFailed);
        }
        let (device, inode) =
            profile_staging::marker_identity(&path).map_err(|_| ErrorCode::WriteFailed)?;
        Ok(Self {
            root,
            name,
            device,
            inode,
        })
    }
}

pub(super) fn computer_configured(here: Option<&str>, root: &Path) -> bool {
    if crate::dashboard_host::names(here, OWNER_HOST_ID) {
        return crate::dashboard_host::this_os() == "linux";
    }
    aac_status::computers::resolve_ssh_route(root, OWNER_HOST_ID)
        .is_ok_and(|route| route.os == "linux")
}

#[derive(Clone)]
pub(super) struct SignIn {
    pub(super) name: String,
    pub(super) add: bool,
    held: Held,
    marker: Option<Arc<Marker>>,
}

impl SignIn {
    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn on_this_computer(name: &str, ccs: &Path) -> Self {
        Self {
            name: name.to_owned(),
            add: false,
            held: Held::new(
                VERB,
                false,
                Selector::usage("ubuntu", None),
                ccs,
                json!({"account": "a".repeat(64), "identity": "a".repeat(64)}),
            ),
            marker: None,
        }
    }

    pub(super) async fn locate(
        native: &NativeOwners,
        name: &str,
        add: bool,
        identity: Option<String>,
    ) -> Option<Self> {
        let account = format!("antigravity:profile:{name}");
        let row_host = match (&native.usage, add) {
            (Some(usage), false) => {
                let cache = usage.cache.clone();
                let account = account.clone();
                tokio::task::spawn_blocking(move || lifecycle_held::row_host(&cache, &account))
                    .await
                    .ok()
                    .flatten()
            }
            _ => None,
        };
        let host = row_host.unwrap_or_else(|| OWNER_HOST_ID.to_owned());
        Self::on(native, name, add, identity, host).await
    }

    pub(super) async fn discard_on_every_computer(native: &NativeOwners, name: &str, job: &str) {
        let mut hosts: BTreeSet<String> = native
            .agents
            .linux_usage_computers()
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        hosts.insert(OWNER_HOST_ID.to_owned());
        futures_util::future::join_all(hosts.into_iter().map(|host| async move {
            if let Some(signin) = Self::on(native, name, false, None, host).await {
                signin.discard(&native.agents, job).await;
            }
        }))
        .await;
    }

    async fn on(
        native: &NativeOwners,
        name: &str,
        add: bool,
        identity: Option<String>,
        host: String,
    ) -> Option<Self> {
        let account = format!("antigravity:profile:{name}");
        let named = Selector::usage("ubuntu", Some(&host));
        let here = native.usage.as_ref().map_or_else(
            || {
                named.ssh_host.as_deref().is_none_or(|alias| {
                    crate::dashboard_host::names(crate::dashboard_host::this_computer(), alias)
                })
            },
            |usage| usage.producer.is_this_computer(&named),
        );
        let computer = if here {
            (crate::dashboard_host::this_os() == "linux")
                .then(|| Selector::usage("ubuntu", None))?
        } else {
            let root = native.agents.root().to_owned();
            let route = tokio::task::spawn_blocking(move || {
                aac_status::computers::resolve_ssh_route(&root, &host)
            })
            .await
            .ok()?
            .ok()?;
            (route.os == "linux").then(|| Selector::usage("ubuntu", Some(&route.id)))?
        };
        let mut request = json!({"account": aac_core::sha256_hex(&account)});
        if let Some(identity) = identity {
            request["identity"] = json!(identity);
        }
        Some(Self {
            name: name.to_owned(),
            add,
            held: Held::new(VERB, false, computer, native.agents.root(), request),
            marker: None,
        })
    }

    pub(super) fn computer_name(&self) -> String {
        self.held.computer_name()
    }

    pub(super) async fn command(
        &mut self,
        agents: &Arc<Agents>,
        job: &str,
    ) -> Result<Value, ErrorCode> {
        let root = agents.root().to_owned();
        let name = self.name.clone();
        let marker = tokio::task::spawn_blocking(move || Marker::claim(root, &name))
            .await
            .map_err(|_| ErrorCode::WriteFailed)??;
        self.marker = Some(Arc::new(marker));
        self.held.command(agents, job).await
    }

    pub(super) async fn install(
        &self,
        native: &NativeOwners,
        jobs: Arc<Jobs>,
        job: &str,
    ) -> Result<(Value, Option<Remark>), ErrorCode> {
        if !self.add && !jobs.commit(job) {
            return Err(ErrorCode::Timeout);
        }
        let reply = self.held.ask(&native.agents, Step::Install, job).await?;
        let proven = reply["credential"]
            .as_str()
            .and_then(|encoded| STANDARD.decode(encoded).ok())
            .zip(LiveIdentity::from_value(&json!({
                "email": reply["email"],
                "subject": reply["subject"],
                "verifiedAt": reply["verifiedAt"],
                "source": "provider-userinfo",
            })));
        let after = |code: ErrorCode| {
            if self.add {
                code
            } else {
                ErrorCode::SavedCopyNotUpdated
            }
        };
        let (bytes, identity) = proven.ok_or_else(|| after(ErrorCode::UnexpectedOutput))?;
        let email = identity.email.clone();
        let root = native.agents.root().to_owned();
        let name = self.name.clone();
        let add = self.add;
        let id = job.to_owned();
        tokio::task::spawn_blocking(move || {
            save(&root, &name, add, &identity, &bytes, || jobs.commit(&id))
        })
        .await
        .map_err(|_| after(ErrorCode::WriteFailed))?
        .map_err(after)?;
        Ok((
            json!({"accountId":format!("antigravity:profile:{}", self.name), "email":email}),
            reply["notRenewed"].as_str().and_then(Remark::from_word),
        ))
    }

    pub(super) async fn discard(self, agents: &Arc<Agents>, job: &str) {
        self.held.discard(agents, job).await;
        let marker = self.marker;
        let _ = tokio::task::spawn_blocking(move || drop(marker)).await;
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

fn save(
    root: &Path,
    profile: &str,
    add: bool,
    identity: &LiveIdentity,
    bytes: &[u8],
    commit: impl Fn() -> bool,
) -> Result<(), ErrorCode> {
    let holder = antigravity_holder_record().ok_or(ErrorCode::WriteFailed)?;
    AntigravityMaintenanceLease::initialize(root).map_err(|_| ErrorCode::WriteFailed)?;
    let lease = AntigravityMaintenanceLease::claim(root, holder.as_bytes())
        .map_err(|_| ErrorCode::WriteFailed)?;
    let (previous, parsed) = current(root)?;
    let profiles = parsed
        .as_ref()
        .map_or(&[][..], |parsed| parsed.profiles.as_slice());
    let existing = profiles.iter().find(|record| record.id == profile);
    if add && (existing.is_some() || profiles.len() >= 16) || !add && existing.is_none() {
        return Err(ErrorCode::WriteFailed);
    }
    aac_files::antigravity_store::parse_credential(bytes).map_err(|_| ErrorCode::WriteFailed)?;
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
    let started = storage::iso(now).ok_or(ErrorCode::WriteFailed)?;
    let fingerprint = runtime::sha256_hex(bytes);
    let mut next = previous.clone();
    let rows = next["profiles"]
        .as_array_mut()
        .ok_or(ErrorCode::WriteFailed)?;
    antigravity_profile::replace_profile_row(
        rows,
        profile,
        json!({
            "id":profile,"email":identity.email,"identityKey":key,
            "credential": antigravity_profile::credential_record(
                &json!({"email":identity.email,"subject":identity.subject,
                    "verifiedAt":identity.verified_at,"source":identity.source}),
                bytes,
                &started,
            ),
        }),
    );
    if !commit() {
        return Err(ErrorCode::Timeout);
    }
    lease
        .writer()
        .antigravity_credential(root, profile, &fingerprint, bytes)
        .map_err(|_| ErrorCode::WriteFailed)?;
    publish(root, &lease, next).ok_or(ErrorCode::WriteFailed)?;
    let previous = existing.map(|record| record.credential.fingerprint.as_str());
    if let Ok(left) = lease
        .writer()
        .antigravity_prune(root, profile, &fingerprint, previous)
        && left > 0
    {
        eprintln!("accounts.antigravity.credentials.left_in_place count={left}");
    }
    Ok(())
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

#[cfg(test)]
thread_local! {
    static TEST_HOME: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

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
        if holds_the_account(
            &credential,
            &fingerprint,
            &profile.email,
            &profile.credential.fingerprint,
        )? {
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

fn holds_the_account(
    signed_in: &[u8],
    signed_in_fingerprint: &str,
    email: &str,
    saved_fingerprint: &str,
) -> Result<bool, RemoveError> {
    if signed_in_fingerprint == saved_fingerprint {
        return Ok(true);
    }
    let named = aac_files::antigravity_store::named_email(signed_in).ok_or(RemoveError::Failed)?;
    Ok(named.eq_ignore_ascii_case(email))
}

fn fingerprint(document: &Value) -> String {
    storage::sha(&document.to_string())
}

pub(super) fn remove(native: &NativeOwners, name: &str, reviewed: &str) -> Result<(), RemoveError> {
    let root = native.agents.root();
    let record = antigravity_holder_record().ok_or(RemoveError::Failed)?;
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

pub(super) fn rename(root: &Path, name: &str, label: Option<String>) -> Result<Value, RemoveError> {
    let holder = antigravity_holder_record().ok_or(RemoveError::Failed)?;
    AntigravityMaintenanceLease::initialize(root).map_err(|_| RemoveError::Failed)?;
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

fn publish(root: &Path, lease: &AntigravityMaintenanceLease, document: Value) -> Option<()> {
    let document = antigravity_profile::next_generation(document)?;
    runtime::validate_state(&document)?;
    antigravity_profile::write_generation(
        root,
        lease,
        &document,
        &aac_views::js_json::write(&document),
    )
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

    #[cfg(target_os = "linux")]
    #[test]
    fn remove_tells_whose_the_login_is_that_agy_itself_wrote() {
        let dir = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(dir.path()).unwrap();
        set_mode(&home, 0o700);
        let written = json!({"auth_method":"consumer","id_token_email":"Alpha@Example.com",
            "token":{"access_token":"a","refresh_token":"r","token_type":"Bearer",
                "expiry":"2026-01-01T00:00:00Z","expires_in":3599}})
        .to_string();
        write_private(&home.join(CREDENTIAL), written.as_bytes());

        let read = aac_files::antigravity_store::UbuntuFileStore::with_probe(&home, || {
            aac_files::antigravity_store::UbuntuBackendProbe {
                store: "fallback-file",
                service_running: false,
                unlocked_matches: 0,
                locked_matches: 0,
            }
        })
        .read_current()
        .expect("the file as agy writes it");
        let bytes = read.credential.raw();
        let revision = read.credential.revision();

        assert!(holds_the_account(bytes, revision, "alpha@example.com", "other").unwrap());
        assert!(!holds_the_account(bytes, revision, "beta@example.com", "other").unwrap());
        assert!(holds_the_account(bytes, revision, "beta@example.com", revision).unwrap());
        assert!(matches!(
            holds_the_account(b"{}", "a", "alpha@example.com", "b"),
            Err(RemoveError::Failed)
        ));
    }

    #[test]
    fn legacy_stuck_transaction_does_not_block_remove_and_is_cleared_while_lock_still_blocks() {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        set_mode(&root, 0o700);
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
                        "format": "antigravity-consumer-json",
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
                        "format": "antigravity-consumer-json",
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

        let lock = root.join("antigravity-profiles/.transaction-lock");
        fs::create_dir(&lock).unwrap();
        set_mode(&lock, 0o700);
        assert!(matches!(review(&native, "beta"), Err(RemoveError::Busy)));
        fs::remove_dir(&lock).unwrap();

        let native_token = home.join(CREDENTIAL);
        write_private(&native_token, b"{}");
        assert!(matches!(review(&native, "beta"), Err(RemoveError::Failed)));
        fs::remove_file(&native_token).unwrap();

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
                "credential": {"fingerprint": fingerprint, "format": "antigravity-consumer-json", "identity": identity,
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

        let account = rename(&root, "alpha", None).unwrap();
        assert_eq!(account["label"], "alpha@example.com");
        let (next, parsed, _) = runtime::read_document(&root).unwrap();
        assert!(next["profiles"][0].get("label").is_none());
        assert!(parsed.profile("alpha").unwrap().label.is_none());
        assert!(matches!(
            rename(&root, "ghost", Some("Nope".into())),
            Err(RemoveError::Missing)
        ));
        let lock = root.join("antigravity-profiles/.transaction-lock");
        fs::create_dir(&lock).unwrap();
        set_mode(&lock, 0o700);
        assert!(matches!(
            rename(&root, "alpha", Some("Later".into())),
            Err(RemoveError::Busy)
        ));
    }
}
