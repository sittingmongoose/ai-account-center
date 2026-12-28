//! Native Antigravity profile host: live login proof, quota collection and registry reads.
//! `profile_reads.rs` answers `/api/antigravity/profiles(/quotas)` from here.
//!
//! Fixture tests use invented homes; production reads no script and starts no Python worker.

use crate::antigravity_quota::{Cooldowns, QuotaService, public_quotas};
use crate::antigravity_runtime::{LiveIdentity, inventory_from_state, sha256_hex};
use crate::collection::{AGY_BANKED, AGY_USAGE, Verb};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

struct IdentityCache {
    key: String,
    identity: LiveIdentity,
    expires: i64,
}

struct State {
    identity: Option<IdentityCache>,
    service: QuotaService,
    cooldowns: Cooldowns,
}

fn hosts() -> &'static Mutex<HashMap<PathBuf, Arc<Host>>> {
    static HOSTS: OnceLock<Mutex<HashMap<PathBuf, Arc<Host>>>> = OnceLock::new();
    HOSTS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn host_key(ccs: &Path) -> PathBuf {
    ccs.canonicalize().unwrap_or_else(|_| ccs.to_path_buf())
}

fn quota_agents(ccs: &Path) -> crate::agent_transport::Agents {
    crate::agent_transport::Agents::with_default(ccs.to_path_buf(), true)
}

#[cfg(test)]
pub(crate) fn fixture_shared(ccs: &Path, home: &Path) -> Arc<Host> {
    fixture_host(ccs, Host::native(ccs, home))
}

/// The shared host of a fixture whose only computer runs `agent`.
#[cfg(all(test, target_os = "linux"))]
pub(crate) fn fixture_shared_with(
    ccs: &Path,
    home: &Path,
    agent: &tests::QuotaFixture,
) -> Arc<Host> {
    let agents = Arc::new(agent.agents());
    fixture_host(
        ccs,
        Host {
            agents,
            ..Host::native(ccs, home)
        },
    )
}

#[cfg(test)]
fn fixture_host(ccs: &Path, host: Host) -> Arc<Host> {
    let host = Arc::new(host);
    let mut map = hosts().lock().unwrap_or_else(|poison| poison.into_inner());
    map.insert(host_key(ccs), Arc::clone(&host));
    host
}

/// The Antigravity profile host for one CCS scope.
pub struct Host {
    ccs: PathBuf,
    home: PathBuf,
    agents: Arc<crate::agent_transport::Agents>,
    collection: Arc<crate::collection::Collection>,
    state: Mutex<State>,
    lists: Mutex<HashMap<String, KeptList>>,
    #[cfg(test)]
    panic_reads: std::sync::atomic::AtomicBool,
}

/// The newest list the resets page read of one account, and when.
struct KeptList {
    fingerprint: String,
    answer: Value,
    observed_at_ms: i64,
    for_the_row: bool,
}

/// One saved login as it lies on disk now, with its own words for the page.
#[derive(PartialEq, Eq)]
pub(crate) struct Login {
    pub(crate) profile_id: String,
    pub(crate) identity_key: String,
    pub(crate) fingerprint: String,
    pub(crate) label: String,
    bytes: Vec<u8>,
}

impl Host {
    /// Native Rust host for one CCS scope and live user home (zero Python workers).
    pub fn native(ccs: &Path, home: &Path) -> Self {
        Self {
            ccs: ccs.to_path_buf(),
            home: home.to_path_buf(),
            agents: Arc::new(quota_agents(ccs)),
            collection: Arc::default(),
            state: Mutex::new(State {
                identity: None,
                service: QuotaService::default(),
                cooldowns: Cooldowns::default(),
            }),
            lists: Mutex::default(),
            #[cfg(test)]
            panic_reads: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// Ask for one account's banked list, on a server of its own. An ask that never answered is a
    /// failed try, so the next round does not wait again. `None` means nobody was asked.
    pub(crate) fn banked(&self, identity_key: &str) -> Option<Value> {
        let state = crate::antigravity_runtime::listed(&self.ccs).known()?;
        let record = state
            .profiles
            .iter()
            .find(|profile| profile.identity_key == identity_key)?;
        let bytes = read_credential_bytes(&self.ccs, record)?;
        let answer = crate::antigravity_agy::ask(
            &self.agents,
            &self.collection,
            &AGY_BANKED,
            &record.id,
            &bytes,
        );
        Some(answer.unwrap_or_else(|| json!({"status": "unavailable", "reason": "lost"})))
    }

    /// The login one profile holds now, read from disk and never from a list held before.
    pub(crate) fn login(&self, profile_id: &str) -> Option<Login> {
        let (_, state, _) = crate::antigravity_runtime::read_document(&self.ccs)?;
        let record = state.profile(profile_id)?;
        let bytes = read_credential_bytes(&self.ccs, record)?;
        Some(Login {
            profile_id: record.id.clone(),
            identity_key: record.identity_key.clone(),
            fingerprint: record.credential.fingerprint.clone(),
            label: record.label.clone().unwrap_or_else(|| record.email.clone()),
            bytes,
        })
    }

    /// Ask one question about a login on a request of its own: it never takes the answer of a
    /// request that was already on its way.
    pub(crate) fn ask_alone(
        &self,
        verb: &'static Verb,
        login: &Login,
        own: Value,
    ) -> Result<Value, &'static str> {
        crate::antigravity_agy::ask_alone(
            &self.agents,
            &self.collection,
            verb,
            (&login.profile_id, &login.bytes),
            own,
        )
    }

    fn lists(&self) -> std::sync::MutexGuard<'_, HashMap<String, KeptList>> {
        self.lists
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// Keep a list the resets page just read: for the account's row, which then needs no read of
    /// its own, and for the page itself when it is opened again at once.
    pub(crate) fn keep_list(&self, login: &Login, answer: Value, observed_at_ms: i64) {
        self.lists().insert(
            login.identity_key.clone(),
            KeptList {
                fingerprint: login.fingerprint.clone(),
                answer,
                observed_at_ms,
                for_the_row: true,
            },
        );
    }

    /// The list this very login was read with no longer ago than `max_age_ms`, and when.
    pub(crate) fn recent_list(
        &self,
        login: &Login,
        now_ms: i64,
        max_age_ms: i64,
    ) -> Option<(Value, i64)> {
        self.lists()
            .get(&login.identity_key)
            .filter(|kept| kept.fingerprint == login.fingerprint)
            .filter(|kept| (0..=max_age_ms).contains(&(now_ms - kept.observed_at_ms)))
            .map(|kept| (kept.answer.clone(), kept.observed_at_ms))
    }

    /// The list the resets page read since the account's row last took one.
    pub(crate) fn list_for_the_row(&self, identity_key: &str) -> Option<Value> {
        let mut lists = self.lists();
        let kept = lists
            .get_mut(identity_key)
            .filter(|kept| kept.for_the_row)?;
        kept.for_the_row = false;
        Some(kept.answer.clone())
    }

    #[cfg(test)]
    pub(crate) fn panic_on_reads_for_test(&self) {
        self.panic_reads
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// The long-lived host for this CCS root: Accounts and Profiles share one quota owner.
    pub fn shared(ccs: &Path) -> Option<Arc<Self>> {
        let key = host_key(ccs);
        {
            let map = hosts().lock().unwrap_or_else(|poison| poison.into_inner());
            if let Some(host) = map.get(&key) {
                return Some(Arc::clone(host));
            }
        }
        let host = Arc::new(Self::from_root(ccs)?);
        let mut map = hosts().lock().unwrap_or_else(|poison| poison.into_inner());
        if let Some(existing) = map.get(&key) {
            return Some(Arc::clone(existing));
        }
        map.insert(key, Arc::clone(&host));
        Some(host)
    }

    /// The service's own construction: the native Rust host for this CCS scope and home.
    pub fn from_root(ccs: &Path) -> Option<Self> {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))?;
        Some(Self::native(ccs, &home))
    }

    /// `readInventoryIdentity`: the live login's own identity, cached by the four stored paths'
    /// identity for two seconds. `None` is the TS safe failure.
    pub fn live_identity(&self, now: i64) -> Option<LiveIdentity> {
        let key = file_identity(&self.home)?;
        {
            let state = self.state.lock().ok()?;
            if let Some(cached) = &state.identity
                && cached.key == key
                && now < cached.expires
            {
                return Some(cached.identity.clone());
            }
        }
        let confirmed =
            aac_agent::failover_special::confirmed_native_login(&self.home, now as f64)?;
        let mut identity = LiveIdentity::from_value(&serde_json::json!({
            "email": confirmed.email,
            "subject": confirmed.subject,
            "verifiedAt": confirmed.verified_at,
            "source": "provider-userinfo",
        }))?;
        identity.read_at = aac_num::ecma::to_iso_string(now);
        if file_identity(&self.home)? != key {
            return None;
        }
        let mut state = self.state.lock().ok()?;
        state.identity = Some(IdentityCache {
            key,
            identity: identity.clone(),
            expires: now + 2000,
        });
        Some(identity)
    }

    pub(crate) fn read_native_credential(&self) -> Option<(Vec<u8>, String)> {
        let snap = aac_files::antigravity_store::UbuntuFileStore::new(&self.home)
            .read_current()
            .ok()?;
        let raw = snap.credential.raw().to_vec();
        let rev = snap.credential.revision().to_owned();
        if raw.is_empty() || raw.len() > 16_384 || sha256_hex(&raw) != rev {
            return None;
        }
        Some((raw, rev))
    }

    pub(crate) fn validate_credential(&self, credential: &[u8]) -> Option<LiveIdentity> {
        let confirmed = confirm_on_a_runtime(&self.home, credential)?;
        LiveIdentity::from_value(&serde_json::json!({
            "email": confirmed.email,
            "subject": confirmed.subject,
            "verifiedAt": confirmed.verified_at,
            "source": "provider-userinfo",
        }))
    }

    pub(crate) fn install_native_credential(&self, credential: &[u8], expected: &str) -> bool {
        let store = aac_files::antigravity_store::UbuntuFileStore::new(&self.home);
        let Ok(before) = store.read_current() else {
            return false;
        };
        if before.credential.revision() != expected {
            return false;
        }
        let Ok(replacement) =
            aac_files::antigravity_store::PrivateCredential::new(credential.to_vec())
        else {
            return false;
        };
        store
            .install(&replacement, &before)
            .is_ok_and(|r| r.installed.credential.revision() == sha256_hex(credential))
    }

    /// The public inventory of `state`, with this scope's live login.
    pub(crate) fn inventory(
        &self,
        state: &crate::antigravity_runtime::RegistryState,
        now: i64,
    ) -> Option<Value> {
        let live = self.live_identity(now);
        inventory_from_state(&self.ccs, state, live.as_ref(), now)
    }

    /// The public quotas answer from the runtime's own accounts.
    pub fn quotas(&self, refresh: bool, now: i64) -> Value {
        let Some(accounts) = self.accounts(refresh, now) else {
            return Value::Null;
        };
        public_quotas(&accounts, now, now).unwrap_or(Value::Null)
    }

    pub(crate) fn accounts(&self, refresh: bool, now: i64) -> Option<Vec<Value>> {
        #[cfg(test)]
        if self.panic_reads.load(std::sync::atomic::Ordering::SeqCst) {
            panic!("fixture antigravity read panic");
        }
        let state = crate::antigravity_runtime::listed(&self.ccs).known()?;
        if state.profiles.is_empty() {
            return Some(Vec::new());
        }
        let live = self.live_identity(now);
        let mut guard = self.state.lock().ok()?;
        let guard = &mut *guard;
        let registry = &state;
        let mut collect = |profile_id: &str| -> Option<Value> {
            let record = registry.profile(profile_id)?;
            let bytes = read_credential_bytes(&self.ccs, record)?;
            let ask = crate::antigravity_agy::ProfileAsk {
                profile_id: &record.id,
                email: &record.email,
                identity_key: &record.identity_key,
                credential_revision: &record.credential.fingerprint,
            };
            let reply = crate::antigravity_agy::ask(
                &self.agents,
                &self.collection,
                &AGY_USAGE,
                &record.id,
                &bytes,
            );
            Some(crate::antigravity_agy::snapshot(&ask, reply.as_ref(), now))
        };
        let read = crate::antigravity_quota::Read {
            ccs: &self.ccs,
            state: &state,
            live: live.as_ref(),
            now,
        };
        Some(
            guard
                .service
                .get_accounts(&read, &mut collect, &mut guard.cooldowns, refresh),
        )
    }
}

fn confirm_on_a_runtime(
    home: &Path,
    credential: &[u8],
) -> Option<aac_agent::failover_special::ConfirmedAccount> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;
    runtime.block_on(aac_agent::failover_special::confirm_login_account(
        home,
        credential,
        &aac_agent::failover_special::SpecialEnv::default(),
    ))
}

fn read_credential_bytes(
    ccs: &Path,
    record: &crate::antigravity_runtime::ProfileRecord,
) -> Option<Vec<u8>> {
    let file = ccs
        .join("antigravity-instances")
        .join(&record.id)
        .join("ubuntu")
        .join(format!("credential-{}.bin", record.credential.fingerprint));
    let bytes = match aac_files::read::read(
        &file,
        &aac_files::read::ReadPolicy::capped(16_384)
            .leaf(aac_files::read::Leaf::Refuse)
            .owner(aac_files::read::Owner::Mine)
            .mode(aac_files::read::Mode::Private),
    ) {
        aac_files::read::Read::Bytes(bytes, _) => bytes,
        _ => return None,
    };
    (sha256_hex(&bytes) == record.credential.fingerprint).then_some(bytes)
}

fn file_identity(home: &Path) -> Option<String> {
    let parts = [
        home.to_path_buf(),
        home.join(".gemini"),
        home.join(".gemini/antigravity-cli"),
        home.join(".gemini/antigravity-cli/antigravity-oauth-token"),
    ];
    let mut identities = Vec::with_capacity(parts.len());
    for (index, path) in parts.iter().enumerate() {
        let meta = std::fs::symlink_metadata(path).ok()?;
        let last = index == 3;
        if last {
            if !meta.is_file() || meta.file_type().is_symlink() {
                return None;
            }
            let size = meta.len();
            if size == 0 || size > 16_384 {
                return None;
            }
        } else if !meta.is_dir() {
            return None;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let uid = aac_files::path::uid();
            if meta.uid() != uid {
                return None;
            }
            if last {
                if meta.mode() & 0o777 != 0o600 || meta.nlink() != 1 {
                    return None;
                }
                identities.push(format!(
                    "{}:{}:{}:{}:{}:{}:{}:{}",
                    meta.dev(),
                    meta.ino(),
                    meta.len(),
                    meta.mtime(),
                    meta.mtime_nsec(),
                    meta.mode(),
                    meta.uid(),
                    meta.nlink()
                ));
            } else {
                if meta.mode() & 0o002 != 0 {
                    return None;
                }
                identities.push(format!(
                    "{}:{}:{}:{}",
                    meta.dev(),
                    meta.ino(),
                    meta.mode(),
                    meta.uid()
                ));
            }
            continue;
        }
        #[cfg(not(unix))]
        identities.push(format!("{}:{}", meta.is_dir(), meta.len()));
    }
    Some(identities.join("/"))
}

#[cfg(all(test, unix))]
pub(crate) mod tests {
    use super::*;
    use base64::Engine as _;
    use serde_json::json;

    impl QuotaFixture {
        pub(crate) fn agents(&self) -> crate::agent_transport::Agents {
            quota_agents(self.root.path()).with_fixture_package(self.package.path().to_path_buf())
        }
    }

    /// A computer whose agent is a program of the test's own: it notes each list it is asked for,
    /// then answers with the list the test last gave it. A claim is noted with its whole request
    /// and answered as the test said; the list the test named takes the place of the old one. The `silent` account's request gets no answer
    /// for five seconds.
    #[cfg(target_os = "linux")]
    pub(crate) struct ListingAgent {
        pub(crate) computer: QuotaFixture,
        notes: tempfile::TempDir,
    }

    #[cfg(target_os = "linux")]
    impl ListingAgent {
        pub(crate) fn new(silent: &str) -> Self {
            let notes = tempfile::tempdir().expect("notes");
            let script = format!(
                r#"#!/bin/sh
if [ "$1" = '--version' ]; then
  echo '{{"name":"aac-agent","version":"test1","protocol":1,"target":"x86_64-unknown-linux-gnu"}}'
  exit 0
fi
read -r request
case "$request" in
  *'"verb":"agy-banked"'*) ;;
  *'"verb":"agy-banked-claim"'*)
    printf '%s\n' "$request" >> '{notes}/claims'
    [ -f '{notes}/claimed' ] || exit 1
    cp '{notes}/after' '{notes}/answer'
    printf '{{"type":"result","protocol":1,"id":"native-account-usage","value":%s}}\n' "$(cat '{notes}/claimed')"
    exit 0 ;;
  *) exit 1 ;;
esac
printf x >> '{notes}/asked'
case "$request" in *'"profileId":"{silent}"'*) exec sleep 5 ;; esac
printf '{{"type":"result","protocol":1,"id":"native-account-usage","value":%s}}\n' "$(cat '{notes}/answer')"
"#,
                notes = notes.path().display()
            );
            let computer = quota_fixture_with_agent(
                false,
                json!({"ubuntu": {"label": "Ubuntu", "os": "linux"}}),
                script.as_bytes(),
            );
            Self { computer, notes }
        }

        pub(crate) fn answers(&self, answer: &Value) {
            write_file(
                &self.notes.path().join("answer"),
                answer.to_string().as_bytes(),
            );
        }

        pub(crate) fn takes_the_claim(&self, answer: &Value, list_after: &Value) {
            for (name, value) in [("claimed", answer), ("after", list_after)] {
                write_file(&self.notes.path().join(name), value.to_string().as_bytes());
            }
        }

        pub(crate) fn loses_the_claim(&self) {
            let _ = std::fs::remove_file(self.notes.path().join("claimed"));
        }

        pub(crate) fn claims(&self) -> Vec<Value> {
            std::fs::read_to_string(self.notes.path().join("claims"))
                .unwrap_or_default()
                .lines()
                .map(|line| serde_json::from_str(line).expect("request"))
                .collect()
        }

        pub(crate) fn asked(&self) -> usize {
            std::fs::read(self.notes.path().join("asked")).map_or(0, |marks| marks.len())
        }
    }

    pub(crate) struct QuotaFixture {
        root: tempfile::TempDir,
        package: tempfile::TempDir,
    }

    fn write_file(path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("fixture directory");
        }
        std::fs::write(path, bytes).expect("fixture file");
    }

    fn quota_fixture(transport_off: bool) -> QuotaFixture {
        quota_fixture_with_computers(
            transport_off,
            json!({
                "ubuntu": {"label": "Ubuntu", "os": "linux"},
                "nas1": {
                    "label": "Nas one",
                    "os": "linux",
                    "sshAlias": "nas1",
                    "transport": {
                        "kind": "ssh",
                        "host": "127.0.0.1",
                        "user": null,
                        "port": 1,
                        "key": ""
                    }
                }
            }),
        )
    }

    fn quota_fixture_with_computers(transport_off: bool, computers: Value) -> QuotaFixture {
        quota_fixture_with_agent(
            transport_off,
            computers,
            b"#!/bin/sh\nprintf x >> \"$(dirname \"$0\")/attempted\"\nexit 1\n",
        )
    }

    fn quota_fixture_with_agent(
        transport_off: bool,
        computers: Value,
        agent: &[u8],
    ) -> QuotaFixture {
        let root = tempfile::tempdir().expect("fixture root");
        let package = tempfile::tempdir().expect("fixture package");
        let computers = computers.to_string();
        write_file(&root.path().join("computers.json"), computers.as_bytes());
        write_file(
            &package.path().join("web-dashboard/public/computers.json"),
            computers.as_bytes(),
        );
        write_file(&root.path().join("fixture-key"), b"fixture identity");
        write_file(
            &root.path().join("fixture-known-hosts"),
            b"fixture host pin",
        );
        let mut config = json!({
            "agentTransportSsh": {
                "identityFile": root.path().join("fixture-key"),
                "knownHostsFile": root.path().join("fixture-known-hosts"),
            }
        });
        if transport_off {
            config["agentTransport"] = json!("off");
        }
        write_file(
            &root.path().join("config.yaml"),
            config.to_string().as_bytes(),
        );
        let agent_path = package.path().join("fake-agent");
        aac_test_support::write_executable(&agent_path, agent, 0o755).expect("fixture agent");
        let catalog = json!({
            "artifacts": [{
                "target": "x86_64-unknown-linux-gnu",
                "version": "test1",
                "sha256": sha256_hex(agent),
                "file": "fake-agent",
            }]
        });
        write_file(
            &package.path().join("config/agent-artifacts.json"),
            catalog.to_string().as_bytes(),
        );
        QuotaFixture { root, package }
    }

    fn agy_read_attempted(fixture: &QuotaFixture) -> bool {
        let _ = crate::antigravity_agy::ask(
            &Arc::new(fixture.agents()),
            &Arc::default(),
            &AGY_USAGE,
            "fixture",
            b"fixture-credential",
        );
        fixture.package.path().join("attempted").exists()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_non_definitive_owner_reply_never_hands_the_credential_to_another_computer() {
        let fixture = quota_fixture(false);
        let agents = Arc::new(fixture.agents());
        let collection: Arc<crate::collection::Collection> = Arc::default();
        let ask = crate::antigravity_agy::ProfileAsk {
            profile_id: "fixture",
            email: "fixture@example.invalid",
            identity_key: "identity-fixture",
            credential_revision: "revision-fixture",
        };
        let credential = b"fixture-private-credential";
        let candidates: Vec<String> = agents
            .usage_hosts()
            .await
            .into_iter()
            .filter(|host| host.agent_available && host.platform == "ubuntu")
            .map(|host| host.id)
            .collect();
        assert_eq!(candidates, ["ubuntu", "nas1"], "{candidates:?}");
        let reply = crate::antigravity_agy::ask(
            &agents,
            &collection,
            &AGY_USAGE,
            ask.profile_id,
            credential,
        );
        let snapshot = crate::antigravity_agy::snapshot(&ask, reply.as_ref(), 1_795_728_000_000);
        let sent = collection.dispatched();
        let credential_base64 = base64::engine::general_purpose::STANDARD.encode(credential);
        assert_eq!(snapshot["status"], "unavailable", "{snapshot}");
        assert_eq!(
            sent.len(),
            1,
            "the credential was handed to {:?}",
            sent.iter()
                .map(|dispatch| dispatch.ssh_host.clone())
                .collect::<Vec<_>>()
        );
        assert_eq!(sent[0].verb, "agy-usage");
        assert_eq!(sent[0].platform, "ubuntu");
        assert_eq!(sent[0].ssh_host, None);
        assert_eq!(sent[0].args["credentialBase64"], json!(credential_base64));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_quota_host_attempts_an_agy_read_without_an_agent_transport_setting() {
        let fixture = quota_fixture_with_computers(
            false,
            json!({"ubuntu": {"label": "Ubuntu", "os": "linux"}}),
        );
        assert!(agy_read_attempted(&fixture));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_quota_host_makes_no_agy_attempt_when_the_transport_is_off() {
        let fixture = quota_fixture_with_computers(
            true,
            json!({"ubuntu": {"label": "Ubuntu", "os": "linux"}}),
        );
        assert!(!agy_read_attempted(&fixture));
    }

    fn private(path: &Path, text: &str) {
        let parent = path.parent().expect("parent");
        std::fs::create_dir_all(parent).expect("folder");
        std::fs::set_permissions(parent, std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .expect("mode");
        std::fs::write(path, text).expect("file");
        std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o600))
            .expect("mode");
    }

    fn confirmed_by_the_terminal(email: Option<&str>) -> bool {
        let dir = tempfile::tempdir().expect("home");
        let home = dir.path().canonicalize().expect("home");
        std::fs::set_permissions(&home, std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .expect("mode");
        let mut login = json!({"auth_method": "consumer", "token": {
            "access_token": "a", "refresh_token": "r", "token_type": "Bearer",
            "expiry": "2030-01-01T00:00:00Z", "expires_in": 3599}});
        if let Some(email) = email {
            login["id_token_email"] = json!(email);
        }
        let proof = json!({"version": 2, "proofs": {
            (sha256_hex(b"antigravity-t3:native:r")): {
                "email": "person@example.com", "subject": "1234",
                "access": sha256_hex(b"antigravity-t3-access:a"),
                "verifiedAt": "2026-12-26T00:00:00Z"}}});
        private(
            &home.join(".cache/ai-account-center/antigravity-t3-identities.json"),
            &proof.to_string(),
        );
        Host::native(&home.join(".ccs"), &home)
            .validate_credential(login.to_string().as_bytes())
            .is_some()
    }

    fn r3_is_the_live_login(answered_minutes_ago: i64, copy_subject: &str) -> bool {
        let dir = tempfile::tempdir().expect("home");
        let home = dir.path().canonicalize().expect("home");
        std::fs::set_permissions(&home, std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .expect("mode");
        let now = i64::try_from(aac_core::UtcMs::now().expect("now").get()).expect("now");
        let answered =
            aac_num::ecma::to_iso_string(now - answered_minutes_ago * 60_000).expect("iso");
        private(
            &home.join(".gemini/antigravity-cli/antigravity-oauth-token"),
            &json!({"auth_method": "consumer", "id_token_email": "person@example.com", "token": {
                "access_token": "a", "refresh_token": "r", "token_type": "Bearer",
                "expiry": "2030-01-01T00:00:00Z", "expires_in": 3599}})
            .to_string(),
        );
        private(
            &home.join(".cache/ai-account-center/antigravity-t3-identities.json"),
            &json!({"version": 2, "proofs": {
                (sha256_hex(b"antigravity-t3:native:r")): {
                    "email": "person@example.com", "subject": "1234",
                    "access": sha256_hex(b"antigravity-t3-access:a"),
                    "verifiedAt": answered}}})
            .to_string(),
        );
        let key = sha256_hex(
            json!(["antigravity", "person@example.com", copy_subject])
                .to_string()
                .as_bytes(),
        );
        let state = crate::antigravity_runtime::validate_state(&json!({
            "version": 1, "revision": 1, "active": null, "transaction": null,
            "profiles": [{"id": "work", "email": "person@example.com", "identityKey": key,
                "credential": {"fingerprint": sha256_hex(b"copy"), "format": "antigravity-oauth",
                    "identity": {"email": "person@example.com", "subject": copy_subject,
                        "verifiedAt": "2026-12-01T00:00:00.000Z", "source": "provider-userinfo"},
                    "savedAt": "2026-12-01T00:00:00.000Z"}}]
        }))
        .expect("state")
        .0;
        let host = Host::native(&home.join(".ccs"), &home);
        let live = host.live_identity(now);
        assert!(live.is_some(), "the confirmed login is read");
        let listed = crate::antigravity_runtime::read_inventory(&state, live.as_ref(), now);
        listed[0]["hosts"][0]["selected"] == true
    }

    #[test]
    fn r3_s7_fault_a_login_confirmed_ten_minutes_ago_is_still_the_live_one() {
        assert!(
            r3_is_the_live_login(10, "1234"),
            "R3 S7: the login has not changed, and ten minutes after Google's answer it is no longer called the live one"
        );
    }

    #[test]
    fn r3_s7_neighbour_a_login_confirmed_a_minute_ago_is_the_live_one() {
        assert!(r3_is_the_live_login(1, "1234"));
    }

    #[test]
    fn r3_s7_neighbour_another_accounts_copy_is_not_the_live_one() {
        assert!(!r3_is_the_live_login(1, "9999"));
    }

    #[test]
    fn the_terminal_confirms_a_login_agy_writes() {
        assert!(confirmed_by_the_terminal(Some("person@example.com")));
    }

    #[test]
    fn the_terminal_refuses_a_login_that_names_nobody() {
        assert!(!confirmed_by_the_terminal(None));
    }
}
