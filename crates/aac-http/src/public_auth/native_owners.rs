use super::{
    DashboardAccess, DashboardEvent, DashboardEvents, DashboardPrincipal, HubCache, Reply,
};
use crate::{
    account_usage::{
        AccountUsageCache,
        producer::{CompanionInputs, Producer},
    },
    agent_transport::Agents,
    collection::Collection,
    limits::Limits,
    table::Pool,
};
use aac_files::registry::{self, Owners, Role};
use aac_providers::ProviderId;
use aac_renewal::claude::ClaudeSignInRenewalReader;
use aac_transport::CancellationToken;
use axum::{
    extract::Request,
    http::{Method, Uri},
};
use serde_json::{Map, Value, json};
use std::{
    io,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio::task::JoinHandle;

mod lifecycle_antigravity;
mod lifecycle_codex;
mod lifecycle_jobs;
mod lifecycle_keys;
mod lifecycle_label;
mod lifecycle_login;
mod lifecycle_maintenance;
mod lifecycle_open;
mod lifecycle_registry;
mod lifecycle_remove;
mod lifecycle_sessions;
mod lifecycle_trash;
mod login_delivery;
mod logins;
pub(crate) use login_delivery::{
    DAY_MS as DELIVERED_DAY_MS, EXPIRING_DAYS as DELIVERED_EXPIRING_DAYS, LoginAttention,
};
pub(super) mod recheck;

pub(crate) fn static_claude_logins(
    root: &std::path::Path,
) -> Option<std::collections::BTreeMap<(String, String), crate::signins::Delivered>> {
    login_delivery::static_logins(root).ok()
}

pub(crate) fn login_attention(root: &std::path::Path, at: i64) -> LoginAttention {
    login_delivery::attention(root, at)
}

#[derive(Clone, Copy, Default)]
pub(super) struct Groups {
    pub(super) collection: bool,
    pub(super) lifecycle: bool,
    writes: bool,
    pub(super) home: bool,
    pub(super) renewal: bool,
    #[cfg(unix)]
    store: bool,
}

impl Groups {
    pub(super) fn from_config(config: &Value) -> Self {
        let on = |name: &str, env: &str| match std::env::var_os(env) {
            Some(value) => value == "on",
            None => {
                let groups = &config["rustService"]["groups"];
                groups.get(name).is_none() || groups[name] == "on"
            }
        };
        #[cfg(unix)]
        let store = match std::env::var_os("AAC_RUST_STORE") {
            Some(value) => value == "on",
            None => {
                config["rustService"].get("store").is_none()
                    || config["rustService"]["store"] == "on"
            }
        };
        Self {
            lifecycle: false,
            #[cfg(unix)]
            store,
            collection: on("collection", "AAC_RUST_GROUP_COLLECTION"),
            writes: on("writes", "AAC_RUST_GROUP_WRITES"),
            renewal: on("renewal", "AAC_RUST_GROUP_RENEWAL"),
            home: on("home", "AAC_RUST_GROUP_HOME")
                || std::env::var("AAC_RUST_HOME_VIEW").as_deref() == Ok("on"),
        }
    }
}

#[derive(Clone)]
pub(crate) struct NativeOwners {
    agents: Arc<Agents>,
    owners: Owners,
    queues: Arc<crate::lifecycle_queue::LifecycleQueues>,
    lifecycle_jobs: Option<Arc<lifecycle_jobs::Jobs>>,
    trash: Option<Arc<lifecycle_trash::Trash>>,
    events: DashboardEvents,
    usage: Option<Arc<Usage>>,
    login_event_sink: Option<LoginEventSink>,
    writes: bool,
    limits: Limits,
}

#[derive(Clone)]
enum LoginEventSink {
    Public(std::sync::Weak<super::owner_host::OwnerHost>),
    #[cfg(unix)]
    Private(Arc<crate::store_host::StoreHost>),
}

impl LoginEventSink {
    async fn record(&self, records: &[aac_store::logins::Record]) -> bool {
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            match self {
                Self::Public(host) => match host.upgrade() {
                    Some(host) => host.record_login_events(records).await,
                    None => false,
                },
                #[cfg(unix)]
                Self::Private(store) => store.submit_login_events(records).await,
            }
        })
        .await
        .unwrap_or(false)
    }
}

pub(crate) struct Jobs {
    cancel: CancellationToken,
    sampling: Option<JoinHandle<()>>,
    signins: Option<JoinHandle<()>>,
    maintenance: Option<JoinHandle<()>>,
    login_activity: Option<JoinHandle<()>>,
}

impl Jobs {
    pub(crate) async fn stop(self) {
        self.cancel.cancel();
        if let Some(task) = self.signins {
            task.abort();
            let _ = task.await;
        }
        if let Some(task) = self.sampling {
            let _ = task.await;
        }
        if let Some(task) = self.maintenance {
            let _ = task.await;
        }
        if let Some(task) = self.login_activity {
            let _ = task.await;
        }
    }
}

struct Usage {
    root: PathBuf,
    producer: Arc<Producer>,
    cache: AccountUsageCache,
    publication: Publication,
    events: DashboardEvents,
    jobs: Option<Arc<lifecycle_jobs::Jobs>>,
    recheck_limit: Mutex<recheck::Limit>,
    antigravity: Option<Arc<crate::antigravity_host::Host>>,
    owners: Owners,
    agents: Arc<Agents>,
    signin_cache: Mutex<Option<SignInHealth>>,
    signin_rows: Mutex<Option<Vec<Value>>>,
}

#[cfg(unix)]
type Published = Arc<dyn Fn(&AccountUsageCache) + Send + Sync>;

enum Publication {
    Public(HubCache),
    #[cfg(unix)]
    Private(Published),
}

#[derive(Clone)]
struct SignInHealth {
    since: i64,
    expires: i64,
    machines: Map<String, Value>,
}

impl SignInHealth {
    fn current(&self, now: i64) -> bool {
        now < self.expires
            && self
                .machines
                .values()
                .filter_map(Value::as_array)
                .flatten()
                .all(|row| crate::signins::crossed(row, self.since, now) == Ok(false))
    }
}

fn desktop_profile_from_row_name(name: &str) -> Option<&str> {
    if name == "Claude Desktop" {
        Some("default")
    } else {
        name.strip_prefix("Claude Desktop ")
            .filter(|id| !id.is_empty())
    }
}

struct DesktopAccountProof {
    host: String,
    email: String,
    profiles: Vec<String>,
    asked_at: i64,
}

fn timestamp_ms(value: Option<&Value>) -> Option<i64> {
    let text = value?.as_str()?;
    aac_views::js::parse_date(text).ok().flatten()
}

fn desktop_account_proofs(accounts: &[Value]) -> Vec<DesktopAccountProof> {
    accounts
        .iter()
        .filter_map(|row| {
            if row.get("provider").and_then(Value::as_str) != Some("claude")
                || row.get("status").and_then(Value::as_str) != Some("ok")
            {
                return None;
            }
            let read = row.get("claudeDesktop")?.as_object()?;
            let host = read.get("host")?.as_str()?.trim();
            if host.is_empty() {
                return None;
            }
            let profiles: Vec<String> = read
                .get("profiles")?
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
                .collect();
            if profiles.is_empty() {
                return None;
            }
            let email = row.get("email").and_then(Value::as_str)?;
            let asked_at = timestamp_ms(read.get("askedAt"))?;
            Some(DesktopAccountProof {
                host: host.to_owned(),
                email: email.to_owned(),
                profiles,
                asked_at,
            })
        })
        .collect()
}

pub(crate) fn drop_accounted_desktop_rows(
    mut machines: Map<String, Value>,
    accounts: &[Value],
) -> Map<String, Value> {
    let fresh = desktop_account_proofs(accounts);
    if fresh.is_empty() {
        return machines;
    }
    for (host, value) in machines.iter_mut() {
        let Some(rows) = value.as_array_mut() else {
            continue;
        };
        rows.retain(|row| {
            if row.get("provider").and_then(Value::as_str) != Some("claude")
                || row.get("error").and_then(Value::as_str)
                    != Some(aac_core::signin::CLAUDE_DESKTOP_UNREADABLE_STEP)
            {
                return true;
            }
            let Some(email) = row.get("email").and_then(Value::as_str) else {
                return true;
            };
            let row_host = row
                .get("machine")
                .and_then(Value::as_str)
                .unwrap_or(host.as_str());
            let Some(profile) = row
                .get("name")
                .and_then(Value::as_str)
                .and_then(desktop_profile_from_row_name)
            else {
                return true;
            };
            let Some(checked_at) = timestamp_ms(row.get("checkedAt")) else {
                return true;
            };
            !fresh.iter().any(|proof| {
                proof.host == row_host
                    && proof.email.eq_ignore_ascii_case(email)
                    && proof.profiles.iter().any(|id| id == profile)
                    && proof.asked_at > checked_at
            })
        });
    }
    machines
}

#[cfg(test)]
fn desktop_step_row(name: &str, email: &str, host: &str, checked_at: Option<&str>) -> Value {
    let mut row = json!({
        "name": name, "provider": "claude", "email": email,
        "machine": host, "platform": "windows",
        "state": "unavailable",
        "error": aac_core::signin::CLAUDE_DESKTOP_UNREADABLE_STEP
    });
    if let Some(checked_at) = checked_at {
        row["checkedAt"] = json!(checked_at);
    }
    row
}

#[cfg(test)]
fn desktop_reading_row(
    status: &str,
    host: &str,
    profiles: &[&str],
    email: &str,
    asked_at: Option<&str>,
) -> Value {
    let mut row = json!({
        "provider": "claude", "status": status, "email": email,
        "platform": "windows",
        "capabilities": {
            "claudeProfileId": profiles.first().copied().unwrap_or("account-row-id"),
            "claudePlatforms": []
        }
    });
    if !profiles.is_empty() {
        let mut desktop = json!({"host": host, "profiles": profiles});
        if let Some(asked_at) = asked_at {
            desktop["askedAt"] = json!(asked_at);
        }
        row["claudeDesktop"] = desktop;
    }
    row
}

#[cfg(test)]
fn machine_names(value: &Map<String, Value>) -> std::collections::BTreeSet<String> {
    value
        .iter()
        .flat_map(|(host, rows)| {
            rows.as_array()
                .into_iter()
                .flatten()
                .filter_map(move |row| Some(format!("{host}:{}", row["name"].as_str()?)))
        })
        .collect()
}

#[cfg(test)]
#[test]
fn a_desktop_account_reading_drops_only_the_profiles_its_computer_really_read() {
    let checked_at = Some("2026-12-20T09:00:00Z");
    let asked_at = Some("2026-12-20T09:01:00Z");
    let machines = Map::from_iter([
        (
            "windows".to_owned(),
            json!([
                desktop_step_row(
                    "Claude Desktop work",
                    "work@example.test",
                    "windows",
                    checked_at
                ),
                desktop_step_row(
                    "Claude Desktop other",
                    "work@example.test",
                    "windows",
                    checked_at
                )
            ]),
        ),
        (
            "alexis".to_owned(),
            json!([
                desktop_step_row(
                    "Claude Desktop work",
                    "work@example.test",
                    "alexis",
                    checked_at
                ),
                desktop_step_row(
                    "Claude Desktop other",
                    "work@example.test",
                    "alexis",
                    checked_at
                )
            ]),
        ),
        (
            "mac".to_owned(),
            json!([desktop_step_row(
                "Claude Desktop work",
                "work@example.test",
                "mac",
                checked_at
            )]),
        ),
    ]);
    assert_eq!(machine_names(&machines).len(), 5);
    let dropped = drop_accounted_desktop_rows(
        machines.clone(),
        &[desktop_reading_row(
            "ok",
            "alexis",
            &["work"],
            "work@example.test",
            asked_at,
        )],
    );
    assert_eq!(
        machine_names(&dropped),
        std::collections::BTreeSet::from([
            "alexis:Claude Desktop other".to_owned(),
            "mac:Claude Desktop work".to_owned(),
            "windows:Claude Desktop other".to_owned(),
            "windows:Claude Desktop work".to_owned(),
        ])
    );
    let dropped = drop_accounted_desktop_rows(
        machines.clone(),
        &[desktop_reading_row(
            "ok",
            "alexis",
            &["other"],
            "work@example.test",
            asked_at,
        )],
    );
    assert!(!machine_names(&dropped).contains("alexis:Claude Desktop other"));
    assert!(machine_names(&dropped).contains("alexis:Claude Desktop work"));
    let dropped = drop_accounted_desktop_rows(
        machines.clone(),
        &[desktop_reading_row(
            "ok",
            "alexis",
            &["work"],
            "WORK@example.test",
            asked_at,
        )],
    );
    assert_eq!(machine_names(&dropped).len(), 4);
    let dropped = drop_accounted_desktop_rows(
        machines.clone(),
        &[desktop_reading_row(
            "ok",
            "mac",
            &["work"],
            "work@example.test",
            asked_at,
        )],
    );
    assert!(!machine_names(&dropped).contains("mac:Claude Desktop work"));
    assert!(machine_names(&dropped).contains("alexis:Claude Desktop work"));
    let mut wrong_profile =
        desktop_reading_row("ok", "alexis", &["default"], "work@example.test", asked_at);
    wrong_profile["capabilities"]["claudeProfileId"] = json!("work");
    assert_eq!(
        drop_accounted_desktop_rows(machines.clone(), &[wrong_profile]),
        machines
    );
    for accounts in [
        vec![desktop_reading_row(
            "ok",
            "alexis",
            &[],
            "work@example.test",
            asked_at,
        )],
        vec![desktop_reading_row(
            "cached",
            "alexis",
            &["work"],
            "work@example.test",
            asked_at,
        )],
        vec![desktop_reading_row(
            "ok",
            "alexis",
            &["work"],
            "other@example.test",
            asked_at,
        )],
        vec![desktop_reading_row(
            "unavailable",
            "alexis",
            &["work"],
            "work@example.test",
            asked_at,
        )],
        vec![desktop_reading_row(
            "ok",
            "alexis",
            &["work"],
            "work@example.test",
            None,
        )],
    ] {
        assert_eq!(
            drop_accounted_desktop_rows(machines.clone(), &accounts),
            machines
        );
    }
}

#[cfg(test)]
#[test]
fn a_desktop_reading_clears_a_step_only_when_taken_after_it_was_found() {
    let machines = Map::from_iter([(
        "alexis".to_owned(),
        json!([
            desktop_step_row(
                "Claude Desktop work",
                "work@example.test",
                "alexis",
                Some("2026-12-20T09:00:00Z")
            ),
            desktop_step_row("Claude Desktop other", "work@example.test", "alexis", None),
            desktop_step_row(
                "Claude Desktop bad",
                "work@example.test",
                "alexis",
                Some("not-a-time")
            )
        ]),
    )]);
    let names = |asked_at: Option<&str>, profiles: &[&str]| {
        machine_names(&drop_accounted_desktop_rows(
            machines.clone(),
            &[desktop_reading_row(
                "ok",
                "alexis",
                profiles,
                "work@example.test",
                asked_at,
            )],
        ))
    };
    assert_eq!(names(Some("2026-12-20T08:59:59Z"), &["work"]).len(), 3);
    assert_eq!(names(Some("2026-12-20T09:00:00Z"), &["work"]).len(), 3);
    let after = names(Some("2026-12-20T09:00:01Z"), &["work", "other", "bad"]);
    assert_eq!(
        after,
        std::collections::BTreeSet::from([
            "alexis:Claude Desktop bad".to_owned(),
            "alexis:Claude Desktop other".to_owned(),
        ])
    );
    assert_eq!(names(None, &["work", "other", "bad"]).len(), 3);
}

#[cfg(test)]
#[test]
fn a_desktop_reading_is_judged_by_the_servers_ask_not_the_computers_clock() {
    let machines = Map::from_iter([(
        "alexis".to_owned(),
        json!([desktop_step_row(
            "Claude Desktop work",
            "work@example.test",
            "alexis",
            Some("2026-12-20T09:00:30Z")
        )]),
    )]);
    let mut off_clock = desktop_reading_row(
        "ok",
        "alexis",
        &["work"],
        "work@example.test",
        Some("2026-12-20T09:00:00Z"),
    );
    off_clock["sampledAt"] = json!("2026-12-20T10:00:30Z");
    assert_eq!(
        drop_accounted_desktop_rows(machines.clone(), &[off_clock]),
        machines,
        "a computer whose clock is off cannot clear a newer step"
    );
    let after = desktop_reading_row(
        "ok",
        "alexis",
        &["work"],
        "work@example.test",
        Some("2026-12-20T09:00:31Z"),
    );
    assert!(
        !machine_names(&drop_accounted_desktop_rows(machines.clone(), &[after]))
            .contains("alexis:Claude Desktop work"),
        "a reading asked after the step clears it"
    );
    let together = desktop_reading_row(
        "ok",
        "alexis",
        &["work"],
        "work@example.test",
        Some("2026-12-20T09:00:30Z"),
    );
    assert_eq!(
        drop_accounted_desktop_rows(machines.clone(), &[together]),
        machines,
        "a reading asked at the same instant as the step clears nothing"
    );
}

#[cfg(test)]
#[test]
fn signin_health_cache_uses_the_earlier_of_crossed_expiry_and_ttl() {
    let mut health = SignInHealth {
        since: 1_000,
        expires: 31_000,
        machines: Map::from_iter([(
            "ubuntu".into(),
            json!([{"state": "ok", "accessExpiresAt": "1970-01-01T00:00:02.000Z"}]),
        )]),
    };
    assert!(health.current(1_999));
    assert!(!health.current(2_000));
    health.since = 2_001;
    assert!(health.current(30_999));
    assert!(!health.current(31_000));
}

#[cfg(test)]
#[test]
fn signins_read_the_dashboard_host_in_place_and_the_vm_over_ssh_elsewhere() {
    let table = aac_status::computers::registry();
    let route = |hosts: &[crate::signins::poll::Host]| -> Vec<(String, Option<String>)> {
        hosts
            .iter()
            .map(|host| (host.host.clone(), host.ssh_host.clone()))
            .collect()
    };
    let on_vm = signin_hosts(table, Some("ubuntu"));
    assert_eq!(route(&on_vm)[0], ("ubuntu".to_owned(), None));
    assert_eq!(on_vm.len(), 7);
    assert!(on_vm[1..].iter().all(|host| host.ssh_host.is_some()));
    let elsewhere = signin_hosts(table, None);
    assert_eq!(
        elsewhere.len(),
        7,
        "all seven computers, none read in place"
    );
    assert!(elsewhere.iter().all(|host| host.ssh_host.is_some()));
    assert_eq!(
        route(&elsewhere)[0],
        ("ubuntu".to_owned(), Some("ubuntu-vm".to_owned()))
    );
    assert_eq!(elsewhere[0].platform, "ubuntu");
    let on_nas1 = signin_hosts(table, Some("nas1"));
    assert_eq!(route(&on_nas1)[0], ("nas1".to_owned(), None));
    assert!(route(&on_nas1).contains(&("ubuntu".to_owned(), Some("ubuntu-vm".to_owned()))));
}

#[cfg(test)]
#[test]
fn the_shared_snapshot_block_carries_the_renewal_switch() {
    let full = json!({
        "runner": "ubuntu", "runnerVersion": "2.0.0", "generatedAt": "2026-12-03T18:40:38.761Z",
        "stale": true, "enabled": false, "renewWithinHours": 12, "needsYou": [],
        "hosts": [], "signIns": [], "browserSessions": []
    });
    let block = renewal_block(&full);
    assert_eq!(block["runner"], "ubuntu");
    assert_eq!(block["generatedAt"], full["generatedAt"]);
    assert_eq!(block["stale"], true);
    assert_eq!(
        block["enabled"], false,
        "the snapshot carries the renewal switch"
    );
    assert_eq!(block.as_object().expect("block").len(), 5);
}

#[cfg(test)]
#[test]
fn the_logins_read_is_a_lifecycle_route_and_reads_only() {
    assert!(NativeOwners::owns_lifecycle(
        &Method::GET,
        "/api/accounts/logins"
    ));
    assert!(NativeOwners::owns_lifecycle(
        &Method::HEAD,
        "/api/accounts/logins/"
    ));
    assert!(!NativeOwners::owns_lifecycle(
        &Method::POST,
        "/api/accounts/logins"
    ));
    assert!(!NativeOwners::owns_lifecycle(
        &Method::PUT,
        "/api/accounts/logins"
    ));
}

#[cfg(test)]
#[test]
fn the_login_delivery_routes_are_lifecycle_routes() {
    for (method, path) in [
        (Method::GET, "/api/accounts/logins/delivery"),
        (Method::POST, "/api/accounts/logins/delivery/check"),
        (Method::POST, "/api/accounts/logins/delivery/put"),
        (Method::POST, "/api/accounts/logins/delivery/copy"),
        (Method::POST, "/api/accounts/logins/delivery/remove"),
        (Method::POST, "/api/accounts/logins/delivery/trust"),
        (Method::POST, "/api/accounts/logins/delivery/never-deliver"),
        (Method::POST, "/api/accounts/logins/delivery/apply"),
        (Method::POST, "/api/accounts/logins/delivery/unapply"),
    ] {
        assert!(NativeOwners::owns_lifecycle(&method, path), "{path}");
    }
    assert!(!NativeOwners::owns_lifecycle(
        &Method::GET,
        "/api/accounts/logins/delivery/put"
    ));
    assert!(!NativeOwners::owns_lifecycle(
        &Method::DELETE,
        "/api/accounts/logins/delivery"
    ));
}

struct PublicSampling {
    signins: ClaudeSignInRenewalReader,
    server: Value,
    status: std::sync::Weak<super::owner_host::OwnerHost>,
    #[cfg(unix)]
    store: bool,
    #[cfg(unix)]
    share_without_store: Option<crate::usage_snapshot::UsageSnapshot>,
    #[cfg(windows)]
    share: crate::usage_snapshot::UsageSnapshot,
}

impl PublicSampling {
    async fn publish_share(&self, root: &std::path::Path, payload: Value) {
        #[cfg(unix)]
        if let Some(writer) = &self.share_without_store {
            writer.accept_native(payload);
        } else if let Some(host) = self.status.upgrade() {
            super::native_reads::usage_sample(&host, payload).await;
        }
        #[cfg(unix)]
        let _ = root;
        #[cfg(windows)]
        {
            let accounts = payload["event"]["accounts"].as_array().map_or(0, Vec::len);
            if crate::usage_snapshot::sample_active(root, accounts)
                && let Some(host) = self.status.upgrade()
                && let Some(store) = host.local().await.and_then(|owners| owners.store.clone())
            {
                self.share.attach_store(store);
            }
            self.share.accept_native(payload);
        }
    }
}

async fn companion_blocking<T: Send + 'static>(
    codex: impl FnOnce() -> (lifecycle_codex::Step3State, Option<usize>) + Send + 'static,
    other: impl FnOnce() -> T + Send + 'static,
) -> (
    (lifecycle_codex::Step3State, Option<usize>),
    Result<T, tokio::task::JoinError>,
) {
    let codex_task = tokio::task::spawn_blocking(codex);
    let other_task = tokio::task::spawn_blocking(other);
    let codex_facts = codex_task
        .await
        .unwrap_or((lifecycle_codex::Step3State::Damaged, None));
    (codex_facts, other_task.await)
}

fn lifecycle_facts() -> crate::account_usage::dashboard::Lifecycle {
    use ProviderId::{Antigravity, Claude, Codex, Muse};
    let claude = std::env::var("CCS_CLAUDE_HOST_LIFECYCLE").as_deref() == Ok("on");
    let mut lifecycle = crate::account_usage::dashboard::Lifecycle {
        mounted: true,
        recheck_disabled: vec![Codex, Claude, Antigravity],
        ..Default::default()
    };
    if !claude {
        lifecycle.remove_disabled.push(Claude);
        lifecycle
            .blocked
            .insert("claude".into(), json!("not_implemented"));
    }
    if std::env::var("CCS_MUSE_SIGNIN").as_deref() != Ok("on") {
        lifecycle
            .blocked
            .insert(Muse.as_str().into(), json!("not_implemented"));
    }
    lifecycle
}

impl NativeOwners {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn start(
        root: PathBuf,
        groups: Groups,
        hub: HubCache,
        events: DashboardEvents,
        status: std::sync::Weak<super::owner_host::OwnerHost>,
        agents: Arc<Agents>,
    ) -> io::Result<(Self, Jobs)> {
        let root = root.canonicalize()?;
        let cancel = CancellationToken::new();
        let mut jobs = Jobs {
            cancel: cancel.clone(),
            sampling: None,
            signins: None,
            maintenance: None,
            login_activity: None,
        };
        let rows = registry::rows().map_err(io::Error::other)?;
        let files = rows
            .iter()
            .map(|row| {
                let owner = if (groups.collection
                    && row.moves_with.as_deref() == Some("collection"))
                    || (groups.writes && row.moves_with.as_deref() == Some("writes"))
                    || (groups.lifecycle
                        && (row.moves_with.as_deref() == Some("lifecycle")
                            || matches!(
                                row.id.as_str(),
                                "account-registry"
                                    | "account-keys"
                                    | "web-sessions"
                                    | "claude-desktop-profiles"
                                    | "claude-pending"
                                    | "claude-trash"
                            ))) {
                    Role::RustService
                } else {
                    row.owner
                };
                (row.id.clone(), owner.word().to_owned())
            })
            .collect();
        let owners = Owners::from_boot(rows, &files).map_err(io::Error::other)?;
        let collection_lease = groups
            .collection
            .then(|| aac_files::OwnedStore::claim_collection(&root).map_err(std::io::Error::other))
            .transpose()?;
        let queues = Arc::new(crate::lifecycle_queue::LifecycleQueues::new(root.clone()));
        let lifecycle_jobs = groups
            .lifecycle
            .then(|| Arc::new(lifecycle_jobs::Jobs::default()));
        let trash = groups.lifecycle.then(|| {
            Arc::new(lifecycle_trash::Trash::new(
                root.clone(),
                owners.clone(),
                agents.clone(),
                queues.clone(),
            ))
        });
        if let Some(trash) = trash.clone() {
            jobs.maintenance = Some(lifecycle_maintenance::start(
                root.clone(),
                owners.clone(),
                trash,
                cancel.clone(),
            ));
        }
        let login_event_sink = (groups.lifecycle
            && status.strong_count() > 0
            && !crate::store_host::disabled_for_public(&root))
        .then(|| LoginEventSink::Public(status.clone()));
        let usage = if groups.collection {
            let build = env!("AAC_BUILD_COMMIT");
            let commit = build.get(..8).filter(|_| {
                build.len() == 40 && build.bytes().all(|byte| byte.is_ascii_hexdigit())
            });
            let mut server = json!({"version":env!("AAC_VERSION"),"commit":commit});
            if groups.home {
                server["views"] = json!(["home"]);
            }
            let collection = Arc::new(Collection::default());
            #[cfg(unix)]
            let cursor = Arc::default();
            #[cfg(not(unix))]
            let cursor = status
                .upgrade()
                .map_or_else(Arc::default, |host| host.cursor());
            let usage = Arc::new(Usage {
                producer: Arc::new(Producer::shared(
                    root.clone(),
                    owners.clone(),
                    agents.clone(),
                    collection,
                    cursor,
                )),
                cache: AccountUsageCache::default(),
                publication: Publication::Public(hub),
                events: events.clone(),
                jobs: lifecycle_jobs.clone(),
                recheck_limit: Mutex::default(),
                antigravity: crate::antigravity_host::Host::shared(&root),
                owners: owners.clone(),
                agents: agents.clone(),
                root: root.clone(),
                signin_cache: Mutex::default(),
                signin_rows: Mutex::default(),
            });
            let sampling = PublicSampling {
                signins: ClaudeSignInRenewalReader::new(root.clone(), Default::default()),
                server,
                status,
                #[cfg(unix)]
                store: groups.store,
                #[cfg(unix)]
                share_without_store: (!groups.store)
                    .then(|| crate::usage_snapshot::UsageSnapshot::new(root, None)),
                #[cfg(windows)]
                share: crate::usage_snapshot::UsageSnapshot::new(root, None),
            };
            let sampler = usage.clone();
            let sampling_cancel = cancel.clone();
            jobs.sampling = Some(tokio::spawn(async move {
                let _lease = collection_lease;
                sampler.sample(sampling_cancel, Arc::new(sampling)).await;
            }));
            Some(usage)
        } else {
            None
        };
        let native = Self {
            agents,
            owners,
            queues,
            lifecycle_jobs,
            trash,
            events,
            usage,
            login_event_sink,
            writes: groups.writes,
            limits: Limits::new(),
        };
        native.start_login_activity(&mut jobs);
        Ok((native, jobs))
    }

    #[cfg(test)]
    pub(super) fn with_test_producer(mut self, producer: Arc<Producer>) -> Self {
        self.usage = Some(Arc::new(Usage {
            root: self.agents.root().to_owned(),
            producer,
            cache: AccountUsageCache::default(),
            publication: Publication::Public(HubCache::default()),
            events: self.events.clone(),
            jobs: self.lifecycle_jobs.clone(),
            recheck_limit: Mutex::default(),
            antigravity: None,
            owners: self.owners.clone(),
            agents: self.agents.clone(),
            signin_cache: Mutex::default(),
            signin_rows: Mutex::default(),
        }));
        self
    }

    pub(crate) fn owns_lifecycle(method: &Method, path: &str) -> bool {
        let path = path.trim_end_matches('/');
        super::lifecycle::Route::of(method, path).is_some()
            || lifecycle_open::route(method, path).is_some()
            || lifecycle_label::route(method, path).is_some()
            || lifecycle_jobs::route(method, path).is_some()
            || lifecycle_registry::route(method, path)
            || logins::route(method, path)
            || login_delivery::route(method, path).is_some()
            || lifecycle_keys::route(method, path).is_some()
            || lifecycle_sessions::route(method, path).is_some()
            || lifecycle_remove::route(method, path).is_some()
            || lifecycle_login::route(method, path).is_some()
            || lifecycle_login::candidates_route(method, path)
            || lifecycle_trash::route(method, path).is_some()
    }

    #[cfg(test)]
    pub(super) fn attach_test_codex_inventory(
        &mut self,
        computer: Option<&'static str>,
        ask: crate::account_usage::producer::AskFixture,
    ) {
        let collection = Arc::new(Collection::default());
        let cursor = Arc::default();
        let mut prod = Producer::shared(
            self.agents.root().to_path_buf(),
            self.owners.clone(),
            self.agents.clone(),
            collection,
            cursor,
        );
        prod.set_test_codex_inventory_fixture(computer, ask);
        let usage = Arc::new(Usage {
            root: self.agents.root().to_path_buf(),
            producer: Arc::new(prod),
            cache: AccountUsageCache::default(),
            publication: Publication::Public(HubCache::default()),
            events: DashboardEvents(tokio::sync::broadcast::channel(4).0),
            jobs: None,
            recheck_limit: Mutex::new(recheck::Limit::default()),
            antigravity: None,
            owners: self.owners.clone(),
            agents: self.agents.clone(),
            signin_cache: Mutex::new(None),
            signin_rows: Mutex::new(None),
        });
        self.usage = Some(usage);
    }

    #[cfg(unix)]
    pub(crate) fn root(&self) -> &std::path::Path {
        self.agents.root()
    }

    #[cfg(unix)]
    pub(crate) async fn private_share_sample(
        &self,
        cache: &AccountUsageCache,
        signins: &ClaudeSignInRenewalReader,
    ) -> Option<Value> {
        self.usage.as_ref()?.share_sample(cache, signins).await
    }

    fn start_login_activity(&self, jobs: &mut Jobs) {
        if let Some(sink) = self.login_event_sink.clone() {
            jobs.login_activity = Some(tokio::spawn(login_delivery::activity_job(
                self.clone(),
                sink,
                jobs.cancel.clone(),
            )));
        }
    }

    #[cfg(unix)]
    pub(crate) fn with_login_store(
        mut self,
        mut jobs: Jobs,
        store: Option<Arc<crate::store_host::StoreHost>>,
    ) -> (Self, Jobs) {
        self.login_event_sink = store.map(LoginEventSink::Private);
        self.start_login_activity(&mut jobs);
        (self, jobs)
    }

    #[cfg(unix)]
    pub(crate) fn for_private_lifecycle(
        agents: Arc<Agents>,
        owners: Owners,
        cache: AccountUsageCache,
        producer: Arc<Producer>,
        approvals: Arc<crate::account_approvals::Approvals>,
        feeds: crate::feed::Feeds,
        published: Published,
    ) -> (Self, Jobs) {
        let root = agents.root().to_owned();
        let queues = Arc::new(crate::lifecycle_queue::LifecycleQueues::new(root.clone()));
        let trash = Arc::new(lifecycle_trash::Trash::with_approvals(
            root.clone(),
            owners.clone(),
            agents.clone(),
            queues.clone(),
            approvals,
        ));
        let cancel = CancellationToken::new();
        let events = DashboardEvents(tokio::sync::broadcast::channel(64).0);
        let mut receiver = events.0.subscribe();
        let signins = tokio::spawn(async move {
            loop {
                match receiver.recv().await {
                    Ok(event) => {
                        if let Ok(event) = serde_json::to_value(event) {
                            feeds.publish_event(event);
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
        let maintenance = lifecycle_maintenance::start(
            root.clone(),
            owners.clone(),
            trash.clone(),
            cancel.clone(),
        );
        let lifecycle_jobs = Arc::new(lifecycle_jobs::Jobs::default());
        let usage = Usage {
            producer,
            cache,
            publication: Publication::Private(published),
            events: events.clone(),
            jobs: Some(lifecycle_jobs.clone()),
            recheck_limit: Mutex::default(),
            antigravity: crate::antigravity_host::Host::shared(&root),
            owners: owners.clone(),
            agents: agents.clone(),
            root,
            signin_cache: Mutex::default(),
            signin_rows: Mutex::default(),
        };
        (
            Self {
                agents,
                owners,
                queues,
                lifecycle_jobs: Some(lifecycle_jobs),
                trash: Some(trash),
                events,
                usage: Some(Arc::new(usage)),
                login_event_sink: None,
                writes: true,
                limits: Limits::new(),
            },
            Jobs {
                cancel,
                sampling: None,
                signins: Some(signins),
                maintenance: Some(maintenance),
                login_activity: None,
            },
        )
    }

    #[cfg(unix)]
    pub(crate) async fn private_companions(
        &self,
        mut facts: CompanionInputs,
        refresh: bool,
    ) -> CompanionInputs {
        if let Some(usage) = &self.usage {
            let codex_usage = usage.clone();
            let other_usage = usage.clone();
            let (codex_facts, antigravity) = companion_blocking(
                move || codex_usage.codex_step3_facts(),
                move || other_usage.antigravity_accounts(refresh),
            )
            .await;
            facts.lifecycle = usage.lifecycle(codex_facts.0, codex_facts.1);
            (facts.antigravity, facts.antigravity_problem) = antigravity.unwrap_or_default();
        }
        facts
    }

    pub(super) fn owns(&self, method: &Method, path: &str) -> bool {
        Self::dashboard_route(method, path)
            || recheck::route(method, path).is_some()
            || lifecycle_open::route(method, path).is_some()
            || lifecycle_label::route(method, path).is_some()
            || (self.lifecycle_jobs.is_some() && Self::owns_lifecycle(method, path))
    }

    fn renamed(&self, id: &str, label: Option<Option<&str>>, owner_email: Option<Option<&str>>) {
        if let Some(usage) = &self.usage {
            let _ = usage.cache.rename(id, label, owner_email);
        }
        self.changed();
    }

    async fn removed(&self, id: &str) {
        let (root, id) = (self.agents.root().to_owned(), id.to_owned());
        let _ = tokio::task::spawn_blocking(move || {
            crate::account_usage::producer::account_removed(&root, &id);
        })
        .await;
        self.changed();
    }

    fn changed(&self) {
        if let Some(usage) = &self.usage {
            usage.cache.request_refresh();
        }
        self.events.publish(DashboardEvent::AccountsChanged {});
    }

    #[cfg(unix)]
    pub(super) fn owns_collection(method: &Method, path: &str) -> bool {
        let path = path.trim_end_matches('/');
        Self::dashboard_route(method, path) || recheck::route(method, path).is_some()
    }

    pub(super) fn dashboard_route(method: &Method, path: &str) -> bool {
        matches!(*method, Method::GET | Method::HEAD) && path == "/api/accounts/dashboard"
    }

    pub(super) fn profile_inputs(&self) -> (Arc<Agents>, Option<AccountUsageCache>) {
        (self.agents.clone(), self.usage_cache())
    }

    #[cfg(not(unix))]
    pub(super) fn cursor_owners(&self) -> Option<Owners> {
        (self.owners.owner(crate::account_usage::cursor::ROW) == Some(Role::RustService))
            .then(|| self.owners.clone())
    }

    pub(super) fn usage_cache(&self) -> Option<AccountUsageCache> {
        self.usage.as_ref().map(|usage| usage.cache.clone())
    }

    pub(super) async fn codex_profile_rows(&self, now: i64) -> Vec<Value> {
        match &self.usage {
            Some(usage) => usage.producer.codex_profile_rows(now).await,
            None => Vec::new(),
        }
    }

    pub(crate) async fn handle(&self, request: Request) -> Reply {
        let path = request.uri().path().trim_end_matches('/');
        let Some(access) = request.extensions().get::<DashboardAccess>().cloned() else {
            return super::service_error();
        };
        if Self::dashboard_route(request.method(), path) {
            let (parts, _) = request.into_parts();
            let head = parts.method == Method::HEAD;
            return self
                .dashboard(&access, parts.uri, parts.headers, head)
                .await;
        }
        if let Some(id) = lifecycle_open::route(request.method(), path).map(str::to_owned) {
            return lifecycle_open::handle(&self.agents, &id, request).await;
        }
        if self.lifecycle_jobs.is_some()
            && lifecycle_login::candidates_route(request.method(), path)
        {
            return lifecycle_login::handle_candidates(self, request).await;
        }
        if self.lifecycle_jobs.is_some()
            && let Some(id) = lifecycle_login::route(request.method(), path)
        {
            let id = id.to_owned();
            return lifecycle_login::handle(self, &id, request).await;
        }
        if self.trash.is_some()
            && let Some(id) = lifecycle_remove::route(request.method(), path)
        {
            let id = id.to_owned();
            return lifecycle_remove::handle(self, &id, request).await;
        }
        if self.lifecycle_jobs.is_some()
            && let Some((action, id)) = lifecycle_keys::route(request.method(), path)
        {
            let id = id.to_owned();
            return lifecycle_keys::handle(self, action, &id, request).await;
        }
        if self.lifecycle_jobs.is_some()
            && let Some(op) = lifecycle_sessions::route(request.method(), path)
        {
            return lifecycle_sessions::handle(self, op, request).await;
        }
        if logins::route(request.method(), path) {
            return logins::handle(self, request).await;
        }
        if let Some(action) = login_delivery::route(request.method(), path) {
            return login_delivery::handle(self, action, request).await;
        }
        if let Some(jobs) = &self.lifecycle_jobs
            && lifecycle_registry::route(request.method(), path)
        {
            return lifecycle_registry::handle(self, jobs, request).await;
        }
        if let Some(jobs) = &self.lifecycle_jobs
            && let Some((action, id)) = lifecycle_jobs::route(request.method(), path)
        {
            let id = id.to_owned();
            return jobs.clone().handle(self, action, &id, request).await;
        }
        if let Some(trash) = &self.trash
            && let Some((action, id)) = lifecycle_trash::route(request.method(), path)
        {
            let id = id.to_owned();
            return trash
                .clone()
                .handle(action, &id, request, self.events.clone())
                .await;
        }
        if let Some(id) = lifecycle_label::route(request.method(), path) {
            return lifecycle_label::handle(self, &id, request).await;
        }
        if let Some(id) = recheck::route(request.method(), path).map(str::to_owned) {
            let reply = match &self.usage {
                Some(usage) if self.writes => usage.recheck(&access, &id, request).await,
                Some(_) => unavailable(),
                None => match recheck::input(&access, &id, request).await {
                    Ok(_) => collection_unavailable(),
                    Err(reply) => reply,
                },
            };
            return no_store(reply);
        }
        super::plain(404, "API endpoint was not found.")
    }

    async fn dashboard(
        &self,
        access: &DashboardAccess,
        uri: Uri,
        headers: axum::http::HeaderMap,
        head: bool,
    ) -> Reply {
        if access.auth_enabled && matches!(access.principal, DashboardPrincipal::Anonymous) {
            return no_store(super::plain(401, "Authentication required"));
        }
        let Some(usage) = &self.usage else {
            return match crate::dashboard_fed::selection(&uri) {
                Some(_) => collection_unavailable(),
                None => crate::dashboard_fed::invalid_selection(),
            };
        };
        let cache = usage.cache.clone();
        let secure = access.secure_transport;
        let read = |cache: crate::account_usage::AccountUsageCache,
                    uri: Uri,
                    headers: axum::http::HeaderMap| async move {
            self.limits
                .blocking(Pool::Reads, move || {
                    crate::dashboard_fed::latest_for_access(&cache, &uri, &headers, secure, head)
                })
                .await
                .unwrap_or_else(|_| unavailable())
        };
        let reply = read(cache.clone(), uri.clone(), headers.clone()).await;
        if reply.status() != 503 {
            return reply;
        }
        let desktop = crate::account_usage::Desktop::from_query(&uri);
        cache.request_refresh();
        if !cache
            .await_generation(desktop, secure, std::time::Duration::from_secs(12))
            .await
        {
            return no_store(reply);
        }
        read(cache, uri, headers).await
    }
}

impl Usage {
    fn codex_step3_facts(&self) -> (lifecycle_codex::Step3State, Option<usize>) {
        let step3 = lifecycle_codex::step3_state(&self.root);
        let registered = if step3 == lifecycle_codex::Step3State::Active {
            lifecycle_codex::registry(&self.root)
                .ok()
                .map(|reg| reg.profiles.len())
        } else {
            None
        };
        (step3, registered)
    }

    fn lifecycle(
        &self,
        codex_step3: lifecycle_codex::Step3State,
        codex_registered_count: Option<usize>,
    ) -> crate::account_usage::dashboard::Lifecycle {
        let mut facts = lifecycle_facts();
        match codex_step3 {
            lifecycle_codex::Step3State::Active => {
                facts.codex_step3 = true;
                facts.codex_step3_registered_count = codex_registered_count;
            }
            lifecycle_codex::Step3State::Damaged => {
                facts.blocked.insert("codex".into(), json!("step3_damaged"));
            }
            lifecycle_codex::Step3State::Off => {}
        }
        if let Some(jobs) = &self.jobs {
            for job in jobs.running(false) {
                if let Some(id) = job.account_id {
                    let state = if job.state == "verifying" {
                        "verifying"
                    } else {
                        "signing_in"
                    };
                    facts.jobs.insert(id, json!({"state":state,"jobId":job.id}));
                }
            }
        }
        facts
    }

    async fn companions(&self) -> CompanionInputs {
        let root = self.root.clone();
        let (step3, count) = tokio::task::spawn_blocking(move || {
            let step3 = lifecycle_codex::step3_state(&root);
            let count = if step3 == lifecycle_codex::Step3State::Active {
                lifecycle_codex::registry(&root)
                    .ok()
                    .map(|reg| reg.profiles.len())
            } else {
                None
            };
            (step3, count)
        })
        .await
        .unwrap_or((lifecycle_codex::Step3State::Damaged, None));
        CompanionInputs {
            lifecycle: self.lifecycle(step3, count),
            ..Default::default()
        }
    }

    fn antigravity_accounts(&self, refresh: bool) -> (Option<Vec<Value>>, Option<String>) {
        let Some(host) = &self.antigravity else {
            return (None, None);
        };
        let listed = crate::antigravity_runtime::listed(&self.root);
        let problem = listed.problem("Antigravity");
        let saved = listed
            .known()
            .is_some_and(|state| !state.profiles.is_empty());
        let accounts = saved
            .then(|| host.accounts(refresh, super::now()))
            .flatten();
        (accounts, problem)
    }

    async fn collect_companions(
        self: Arc<Self>,
        sampling: Arc<PublicSampling>,
        refresh: bool,
    ) -> CompanionInputs {
        let codex_usage = self.clone();
        let other_usage = self.clone();
        let server = sampling.server.clone();
        let fallback_server = server.clone();
        let (codex_facts, other) = companion_blocking(
            move || codex_usage.codex_step3_facts(),
            move || {
                let signins = sampling.signins.read().map(|report| report.to_json());
                let antigravity = other_usage.antigravity_accounts(refresh);
                (server, signins, antigravity)
            },
        )
        .await;
        let lifecycle = self.lifecycle(codex_facts.0, codex_facts.1);
        match other {
            Ok((server, signins, (antigravity, antigravity_problem))) => CompanionInputs {
                lifecycle,
                server: Some(server),
                signins,
                antigravity,
                antigravity_problem,
            },
            Err(_) => CompanionInputs {
                lifecycle,
                server: Some(fallback_server),
                ..Default::default()
            },
        }
    }

    fn publish(&self) {
        match &self.publication {
            Publication::Public(hub) => {
                let now = super::now();
                let Some(timestamp) = super::storage::iso(now) else {
                    return;
                };
                hub.publish_dashboard_cache(&self.cache.hub_dashboards(&timestamp, now));
            }
            #[cfg(unix)]
            Publication::Private(published) => published(&self.cache),
        }
        self.events.publish(DashboardEvent::AccountsChanged {});
    }

    async fn sample(self: Arc<Self>, cancel: CancellationToken, sampling: Arc<PublicSampling>) {
        self.producer
            .run(
                self.cache.clone(),
                cancel,
                |refresh| self.clone().collect_companions(sampling.clone(), refresh),
                |cache| {
                    let owner = self.clone();
                    let sampling = sampling.clone();
                    async move {
                        owner.publish();
                        if let Some(host) = sampling.status.upgrade() {
                            host.record_status_sample(&cache).await;
                            #[cfg(unix)]
                            if sampling.store {
                                super::native_reads::publish_usage(&host, &cache, super::now())
                                    .await;
                            }
                        }
                        if let Some(payload) = owner.share_sample(&cache, &sampling.signins).await {
                            sampling.publish_share(&owner.root, payload).await;
                        }
                    }
                },
            )
            .await;
    }
    async fn share_sample(
        self: &Arc<Self>,
        cache: &AccountUsageCache,
        signins: &ClaudeSignInRenewalReader,
    ) -> Option<Value> {
        let now = super::now();
        let timestamp = super::storage::iso(now)?;
        let accounts = cache.merged_accounts(&timestamp, now).ok()?;
        let active = crate::usage_snapshot::sample_active(&self.root, accounts.len());
        let report = active
            .then(|| signins.read())
            .flatten()
            .map(|report| report.to_json());
        let sign_in = if active {
            self.sign_in_facts(&accounts, report.as_ref()).await
        } else {
            json!({ "rows": [], "failed": false, "since": now })
        };
        let renewal = report.map(|full| renewal_block(&full));
        Some(json!({
            "event": { "accounts": accounts, "history": null, "sampledAt": now },
            "signIn": sign_in,
            "signInRenewal": renewal,
            "rollups": null,
        }))
    }

    async fn sign_in_facts(&self, accounts: &[Value], renewal: Option<&Value>) -> Value {
        let now = super::now();
        let cached = self
            .signin_cache
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .filter(|health| health.current(now))
            .cloned();
        let health = match cached {
            Some(health) => health,
            None => {
                let Some(health) = self.collect_sign_in_health(now).await else {
                    return json!({ "rows": [], "failed": true, "since": now });
                };
                *self.signin_cache.lock().unwrap_or_else(|p| p.into_inner()) = Some(health.clone());
                health
            }
        };
        let machines = drop_accounted_desktop_rows(health.machines.clone(), accounts);
        let rows = match renewal {
            Some(renewal) => crate::signins::merge_renewal(machines.clone(), renewal, super::now())
                .unwrap_or(machines),
            None => machines,
        };
        let rows: Vec<Value> = rows
            .values()
            .filter_map(Value::as_array)
            .flatten()
            .cloned()
            .collect();
        let stat = crate::signins::Static::read(&self.root);
        let rows = crate::signins::project_static(rows, &stat, super::now());
        *self.signin_rows.lock().unwrap_or_else(|p| p.into_inner()) = Some(rows.clone());
        json!({ "rows": rows, "failed": false, "since": health.since })
    }

    async fn collect_sign_in_health(&self, since: i64) -> Option<SignInHealth> {
        let hosts = configured_signin_hosts();
        let mut batch = crate::signins::poll::read(&self.agents, &self.root, hosts)
            .await
            .ok()?;
        for host in batch.reference_hosts {
            batch.machines.insert(
                host.clone(),
                json!([{
                    "name": host, "provider": "claude", "platform": host, "machine": host,
                    "state": "unavailable", "fixCommand": "", "error": "collection unavailable"
                }]),
            );
        }
        let now = super::now();
        let (machines, ttl) = crate::signins::settle(batch.machines, since, now).ok()?;
        let Value::Object(machines) = machines else {
            return None;
        };
        Some(SignInHealth {
            since,
            expires: now.saturating_add(ttl),
            machines,
        })
    }
}

fn renewal_block(full: &Value) -> Value {
    json!({
        "runner": full["runner"],
        "generatedAt": full["generatedAt"],
        "stale": full["stale"],
        "enabled": full["enabled"],
        "needsYou": full["needsYou"],
    })
}

fn configured_signin_hosts() -> Vec<crate::signins::poll::Host> {
    signin_hosts(
        aac_status::computers::registry(),
        crate::dashboard_host::this_computer(),
    )
}

fn signin_hosts(table: &Value, here: Option<&str>) -> Vec<crate::signins::poll::Host> {
    let entries = table.as_object().cloned().unwrap_or_default();
    let platform = |id: &str| -> String {
        match entries
            .get(id)
            .and_then(|row| row.get("os"))
            .and_then(Value::as_str)
        {
            Some("linux") | None => "ubuntu".to_owned(),
            Some(other) => other.to_owned(),
        }
    };
    let mut hosts = Vec::new();
    if let Some(local) = here.filter(|id| entries.contains_key(*id)) {
        hosts.push(crate::signins::poll::Host {
            host: local.to_owned(),
            platform: platform(local),
            ssh_host: None,
        });
    }
    for (id, row) in &entries {
        if Some(id.as_str()) == here {
            continue;
        }
        let Some(alias) = row.get("sshAlias").and_then(Value::as_str) else {
            continue;
        };
        if alias.is_empty() {
            continue;
        }
        hosts.push(crate::signins::poll::Host {
            host: id.clone(),
            platform: platform(id),
            ssh_host: Some(alias.to_owned()),
        });
    }
    hosts
}

pub(super) fn json_content(request: &Request) -> bool {
    super::header(request.headers(), "content-type")
        .and_then(|value| value.split(';').next())
        .is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"))
}

async fn object_body(request: Request, limit: usize) -> Option<Map<String, Value>> {
    use axum::http::header::{CONTENT_LENGTH, TRANSFER_ENCODING};
    let declared = request
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|size| size.to_str().ok());
    if declared
        .and_then(|size| size.parse::<usize>().ok())
        .is_some_and(|size| size > limit)
    {
        return None;
    }
    let has_body = declared.is_some() || request.headers().contains_key(TRANSFER_ENCODING);
    let bytes = axum::body::to_bytes(request.into_body(), limit)
        .await
        .ok()?;
    if bytes.is_empty() {
        return has_body.then(Map::new);
    }
    serde_json::from_slice(&bytes).ok()
}

pub(super) fn no_store(mut reply: Reply) -> Reply {
    super::set_header(&mut reply, "cache-control", "no-store");
    reply
}

pub(super) fn rollback_failed(state: &str, message: &str) -> Reply {
    no_store(super::response(
        500,
        json!({"error": message, "code": "rollback_failed", "rollbackState": state}),
    ))
}

pub(super) fn collection_unavailable() -> Reply {
    super::error(
        503,
        "collection_unavailable",
        "Account usage collection is unavailable.",
    )
}

fn unavailable() -> Reply {
    super::decline()
}

pub(super) fn is_recheck(request: &Request) -> bool {
    recheck::route(request.method(), request.uri().path().trim_end_matches('/')).is_some()
}

#[cfg(test)]
mod companion_tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use aac_files::codex_registry::{self, Field, Registry};
    use aac_files::login_rollback::{CodexPin, Switch};
    use std::collections::BTreeMap;
    use std::path::Path;

    fn set_mode(path: &Path, mode: u32) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        }
        #[cfg(not(unix))]
        let _ = (path, mode);
    }

    fn write_private(path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
            set_mode(parent, 0o700);
        }
        std::fs::write(path, bytes).unwrap();
        set_mode(path, 0o600);
    }

    fn active_step3_root() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().join("ccs");
        std::fs::create_dir_all(&root).unwrap();
        set_mode(&root, 0o700);
        let switch = Switch {
            version: 1,
            since: "2026-11-29T22:41:20Z".into(),
            codex: Some(BTreeMap::from([(
                "work".into(),
                CodexPin {
                    identity: "a".repeat(64),
                    email: "work@example.test".into(),
                },
            )])),
            claude_renewal_host: Some("ubuntu".into()),
        };
        write_private(
            &root.join("logins-step3.json"),
            &serde_json::to_vec_pretty(&switch).unwrap(),
        );
        let mut registry = Registry::empty();
        registry
            .create(
                "work",
                "2026-11-01T00:00:00Z",
                vec![("email".into(), Field::Str("work@example.test".into()))],
            )
            .unwrap();
        write_private(
            &root.join("codex-profiles.yaml"),
            codex_registry::emit(&registry).unwrap().as_bytes(),
        );
        (dir, root)
    }

    fn panicking_antigravity(root: &Path) -> Arc<crate::antigravity_host::Host> {
        let identity = json!({
            "email": "alpha@example.test",
            "subject": "sub-alpha",
            "verifiedAt": "2026-10-01T16:40:00.000Z",
            "source": "provider-userinfo"
        });
        let identity_key = crate::antigravity_runtime::LiveIdentity::from_value(&identity)
            .unwrap()
            .identity_key();
        let registry = json!({
            "version": 1,
            "revision": 1,
            "profiles": [{
                "id": "alpha",
                "email": "alpha@example.test",
                "identityKey": identity_key,
                "credential": {
                    "fingerprint": "b".repeat(64),
                    "format": "antigravity-consumer-json",
                    "identity": identity,
                    "savedAt": "2026-10-01T16:40:00.000Z"
                }
            }],
            "active": null,
            "transaction": null
        });
        write_private(
            &root.join("antigravity-profiles/registry-000000000001.json"),
            registry.to_string().as_bytes(),
        );
        let host = Arc::new(crate::antigravity_host::Host::native(root, root));
        host.panic_on_reads_for_test();
        host
    }

    fn test_usage(root: &Path) -> Arc<Usage> {
        let rows = aac_files::registry::rows().unwrap();
        let owners = aac_files::registry::Owners::defaults(rows);
        let agents = Arc::new(crate::agent_transport::Agents::with_default(
            root.to_path_buf(),
            true,
        ));
        let producer = Arc::new(
            Producer::shared(
                root.to_path_buf(),
                owners.clone(),
                agents.clone(),
                Arc::default(),
                Arc::default(),
            )
            .with_home(None),
        );
        Arc::new(Usage {
            root: root.to_path_buf(),
            producer,
            cache: AccountUsageCache::default(),
            publication: Publication::Public(HubCache::default()),
            events: DashboardEvents(tokio::sync::broadcast::channel(4).0),
            jobs: None,
            recheck_limit: Mutex::default(),
            antigravity: Some(panicking_antigravity(root)),
            owners,
            agents,
            signin_cache: Mutex::default(),
            signin_rows: Mutex::default(),
        })
    }

    fn sampling(root: &Path) -> Arc<PublicSampling> {
        Arc::new(PublicSampling {
            signins: ClaudeSignInRenewalReader::new(root.to_path_buf(), Default::default()),
            server: json!({"version": "fixture"}),
            status: std::sync::Weak::new(),
            #[cfg(unix)]
            store: false,
            #[cfg(unix)]
            share_without_store: None,
            #[cfg(windows)]
            share: crate::usage_snapshot::UsageSnapshot::new(root.to_path_buf(), None),
        })
    }

    #[tokio::test]
    async fn a_panicking_antigravity_read_leaves_collected_codex_step3_lifecycle_unchanged() {
        let (_dir, root) = active_step3_root();
        let usage = test_usage(&root);
        let facts = usage
            .clone()
            .collect_companions(sampling(&root), false)
            .await;
        assert!(facts.lifecycle.codex_step3);
        assert_eq!(facts.lifecycle.codex_step3_registered_count, Some(1));
        assert!(!facts.lifecycle.blocked.contains_key("codex"));
        assert!(facts.antigravity.is_none());
        assert!(facts.signins.is_none());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_panicking_antigravity_read_leaves_private_codex_step3_lifecycle_unchanged() {
        let (_dir, root) = active_step3_root();
        let usage = test_usage(&root);
        let native = NativeOwners {
            agents: usage.agents.clone(),
            owners: usage.owners.clone(),
            queues: Arc::new(crate::lifecycle_queue::LifecycleQueues::new(root.clone())),
            lifecycle_jobs: None,
            trash: None,
            events: usage.events.clone(),
            usage: Some(usage),
            login_event_sink: None,
            writes: true,
            limits: Limits::new(),
        };
        let facts = native
            .private_companions(CompanionInputs::default(), false)
            .await;
        assert!(facts.lifecycle.codex_step3);
        assert_eq!(facts.lifecycle.codex_step3_registered_count, Some(1));
        assert!(!facts.lifecycle.blocked.contains_key("codex"));
        assert!(facts.antigravity.is_none());
    }

    fn reading_usage(root: &Path) -> Arc<Usage> {
        let _ = panicking_antigravity(root);
        let mut usage = Arc::into_inner(test_usage(root)).unwrap();
        usage.antigravity = Some(Arc::new(crate::antigravity_host::Host::native(root, root)));
        Arc::new(usage)
    }

    async fn published(usage: &Arc<Usage>, root: &Path) -> Vec<Value> {
        let facts = usage
            .clone()
            .collect_companions(sampling(root), false)
            .await;
        let samples = usage.producer.collect(facts).await.unwrap();
        samples[0].dashboard["accounts"].as_array().unwrap().clone()
    }

    fn of<'a>(rows: &'a [Value], provider: &str) -> Vec<&'a Value> {
        rows.iter()
            .filter(|row| row["provider"] == provider)
            .collect()
    }

    fn problem(row: &Value) -> &str {
        row["listProblem"].as_str().unwrap_or_default()
    }

    #[tokio::test]
    async fn a_damaged_antigravity_list_keeps_its_accounts_and_says_why() {
        let (_dir, root) = active_step3_root();
        let usage = reading_usage(&root);
        let rows = published(&usage, &root).await;
        assert_eq!(of(&rows, "antigravity")[0]["email"], "alpha@example.test");
        assert_eq!(problem(of(&rows, "antigravity")[0]), "");

        let second = root.join("antigravity-profiles/registry-000000000002.json");
        write_private(&second, b"half a file");
        let rows = published(&usage, &root).await;
        let kept = of(&rows, "antigravity");
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert_eq!(kept[0]["email"], "alpha@example.test");
        assert!(
            problem(kept[0]).starts_with("The Antigravity account list cannot be read."),
            "{:?}",
            kept[0]
        );
        assert!(
            kept[0]["message"]
                .as_str()
                .is_some_and(|words| words.ends_with(problem(kept[0])))
        );
        assert!(
            of(&rows, "codex").iter().all(|row| problem(row).is_empty()),
            "only the list that broke says so"
        );

        write_private(
            &second,
            br#"{"version":1,"revision":2,"profiles":[],"active":null,"transaction":null}"#,
        );
        let rows = published(&usage, &root).await;
        assert!(
            of(&rows, "antigravity")
                .iter()
                .all(|row| row["email"] != "alpha@example.test" && problem(row).is_empty()),
            "an account that was removed goes: {rows:?}"
        );
    }

    #[tokio::test]
    async fn an_antigravity_list_never_read_says_so_and_stops_no_other_provider() {
        let (_dir, root) = active_step3_root();
        let usage = reading_usage(&root);
        write_private(
            &root.join("antigravity-profiles/registry-000000000001.json"),
            b"half a file",
        );
        let rows = published(&usage, &root).await;
        let shown = of(&rows, "antigravity");
        assert_eq!(shown.len(), 1, "{shown:?}");
        assert_eq!(shown[0]["status"], "unavailable");
        assert_eq!(
            problem(shown[0]),
            "The Antigravity account list cannot be read, so its accounts are not shown."
        );
        assert_eq!(of(&rows, "codex")[0]["id"], "codex:work");
    }

    #[tokio::test]
    async fn a_damaged_claude_or_codex_list_stops_no_other_provider() {
        let (_dir, root) = active_step3_root();
        let usage = reading_usage(&root);
        let rows = published(&usage, &root).await;
        assert!(rows.iter().all(|row| problem(row).is_empty()), "{rows:?}");

        write_private(&root.join("claude-desktop-profiles.json"), b"half a file");
        let rows = published(&usage, &root).await;
        assert_eq!(of(&rows, "antigravity")[0]["email"], "alpha@example.test");
        assert_eq!(of(&rows, "codex")[0]["id"], "codex:work");
        let claude = of(&rows, "claude");
        assert!(!claude.is_empty());
        assert!(
            claude
                .iter()
                .all(|row| problem(row).starts_with("The Claude account list cannot be read")),
            "{claude:?}"
        );

        write_private(&root.join("codex-profiles.yaml"), b"profiles: [half");
        let rows = published(&usage, &root).await;
        assert_eq!(of(&rows, "antigravity")[0]["email"], "alpha@example.test");
        let codex = of(&rows, "codex");
        assert_eq!(codex[0]["id"], "codex:work");
        assert!(problem(codex[0]).starts_with("The Codex account list cannot be read."));
        assert!(
            !codex[0]["message"]
                .as_str()
                .unwrap_or_default()
                .contains("missing from the profile list")
        );
    }

    fn waiting(id: &str) -> Vec<u8> {
        let host =
            json!({"sshHost": "fixture", "launcherName": "Claude", "profilePath": "/fixture/new"});
        json!({"version": 1, "profiles": [{
            "id": id, "label": "New", "createdAt": "2026-12-01T00:00:00.000Z",
            "mac": host, "windows": host,
        }]})
        .to_string()
        .into_bytes()
    }

    fn signed_in(id: &str) -> Vec<u8> {
        json!({"version": 1, "profiles": [{
            "id": id, "email": format!("{id}@example.test"),
            "mac": {"launcherName": "Claude", "launcherPath": "/Applications/Claude.app"},
        }]})
        .to_string()
        .into_bytes()
    }

    fn told(rows: &[Value]) -> Vec<(&str, &str)> {
        of(rows, "claude")
            .into_iter()
            .map(|row| (row["id"].as_str().unwrap(), problem(row)))
            .collect()
    }

    #[tokio::test]
    async fn a_damaged_list_of_waiting_claude_accounts_speaks_only_of_the_waiting_ones() {
        let (_dir, root) = active_step3_root();
        let usage = reading_usage(&root);
        let file = root.join("accounts/claude-pending.json");
        write_private(
            &root.join("claude-desktop-profiles.json"),
            &signed_in("one"),
        );
        write_private(&file, &waiting("new-one"));
        let before = published(&usage, &root).await;
        assert_eq!(
            told(&before),
            [("claude:one", ""), ("claude:new-one", "")],
            "a readable list says nothing"
        );
        write_private(&file, b"half a file");
        let after = published(&usage, &root).await;
        assert_eq!(
            told(&after),
            [
                ("claude:one", ""),
                (
                    "claude:new-one",
                    "The waiting Claude account list cannot be read. These accounts come from the last list that could be read."
                )
            ]
        );
        let words = |rows: &[Value]| of(rows, "claude")[0]["message"].clone();
        assert_eq!(
            words(&after),
            words(&before),
            "a shown account keeps its own words"
        );
    }

    #[tokio::test]
    async fn a_list_of_waiting_claude_accounts_never_read_denies_no_shown_account() {
        let (_dir, root) = active_step3_root();
        let usage = reading_usage(&root);
        let file = root.join("accounts/claude-pending.json");
        write_private(
            &root.join("claude-desktop-profiles.json"),
            &signed_in("one"),
        );
        let unread = [
            ("claude:one", ""),
            (
                "claude:usage",
                "The waiting Claude account list cannot be read, so its accounts are not shown.",
            ),
        ];
        write_private(&file, b"half a file");
        let rows = published(&usage, &root).await;
        assert_eq!(told(&rows), unread);
        write_private(&file, br#"{"version":1,"profiles":[]}"#);
        let rows = published(&usage, &root).await;
        assert_eq!(told(&rows), [("claude:one", "")]);
        write_private(&file, b"half a file");
        let rows = published(&usage, &root).await;
        assert_eq!(
            told(&rows),
            unread,
            "a kept list of none names no accounts either"
        );
    }

    #[tokio::test]
    async fn a_list_readable_again_shows_only_the_accounts_it_names_now() {
        let (_dir, root) = active_step3_root();
        let usage = reading_usage(&root);
        let file = root.join("claude-desktop-profiles.json");
        write_private(&file, &signed_in("one"));
        published(&usage, &root).await;
        write_private(&file, b"half a file");
        let rows = published(&usage, &root).await;
        let kept = told(&rows);
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert_eq!(kept[0].0, "claude:one");
        assert!(!kept[0].1.is_empty());
        assert!(of(&rows, "codex").iter().all(|row| problem(row).is_empty()));
        write_private(&file, &signed_in("two"));
        let rows = published(&usage, &root).await;
        assert_eq!(told(&rows), [("claude:two", "")]);
    }

    #[tokio::test]
    async fn an_account_list_damaged_since_the_start_says_so_and_stops_no_other_provider() {
        let (_dir, root) = active_step3_root();
        let usage = reading_usage(&root);
        write_private(&root.join("account-usage-accounts.json"), b"half a file");
        let rows = published(&usage, &root).await;
        let shown = of(&rows, "zai");
        assert!(!shown.is_empty());
        for row in shown {
            assert_eq!(row["status"], "unavailable");
            assert_eq!(row["windows"], json!([]));
            assert!(
                row["message"]
                    .as_str()
                    .is_some_and(|words| words.contains("could not be read")),
                "{row}"
            );
        }
        assert_eq!(of(&rows, "codex")[0]["id"], "codex:work");
        assert_eq!(of(&rows, "antigravity")[0]["email"], "alpha@example.test");
    }

    #[tokio::test]
    async fn a_damaged_account_list_keeps_its_accounts_and_says_why() {
        let (_dir, root) = active_step3_root();
        let usage = reading_usage(&root);
        let list = root.join("account-usage-accounts.json");
        let key = |id: &str, label: &str| {
            json!({"id": format!("zai:acct:{id}"), "provider": "zai", "platform": "ubuntu",
                "sshHost": null, "label": label, "credential": {"kind": "aac-key", "keyId": id},
                "createdAt": null, "createdBy": null})
        };
        let both =
            json!({"version": 2, "accounts": [key("aaaaaaaa", "Z one"), key("bbbbbbbb", "Z two")]});
        let ids = |rows: &[Value]| {
            of(rows, "zai")
                .iter()
                .map(|row| row["id"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        let named = ["zai:acct:aaaaaaaa", "zai:acct:bbbbbbbb"];
        write_private(&list, both.to_string().as_bytes());
        let rows = published(&usage, &root).await;
        assert_eq!(ids(&rows), named);
        assert!(of(&rows, "zai").iter().all(|row| problem(row).is_empty()));

        write_private(&list, b"half a file");
        let rows = published(&usage, &root).await;
        assert_eq!(ids(&rows), named);
        assert!(
            of(&rows, "zai")
                .iter()
                .all(|row| problem(row).starts_with("The saved account list cannot be read."))
        );

        write_private(
            &list,
            json!({"version": 2, "accounts": [key("bbbbbbbb", "Z two")]})
                .to_string()
                .as_bytes(),
        );
        let rows = published(&usage, &root).await;
        assert_eq!(ids(&rows), ["zai:acct:bbbbbbbb"]);
        assert!(of(&rows, "zai").iter().all(|row| problem(row).is_empty()));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn lists_that_may_not_be_opened_keep_their_accounts() {
        let (_dir, root) = active_step3_root();
        let usage = reading_usage(&root);
        let before = published(&usage, &root).await;
        for file in [
            "codex-profiles.yaml",
            "antigravity-profiles/registry-000000000001.json",
        ] {
            set_mode(&root.join(file), 0o000);
        }
        let after = published(&usage, &root).await;
        for provider in ["codex", "antigravity"] {
            let ids = |rows: &[Value]| {
                of(rows, provider)
                    .iter()
                    .map(|row| row["id"].clone())
                    .collect::<Vec<_>>()
            };
            assert_eq!(ids(&after), ids(&before));
            assert!(
                of(&after, provider)
                    .iter()
                    .all(|row| !problem(row).is_empty())
            );
        }
    }

    #[tokio::test]
    async fn a_removed_account_never_comes_back_from_the_kept_lists() {
        let (_dir, root) = active_step3_root();
        let usage = reading_usage(&root);
        let removed = |id: &str| crate::account_usage::producer::account_removed(&root, id);
        write_private(
            &root.join("claude-desktop-profiles.json"),
            br#"{"version":1,"profiles":[{"id":"one","email":"one@example.test","mac":{"launcherName":"Claude","launcherPath":"/Applications/Claude.app"}}]}"#,
        );
        let rows = published(&usage, &root).await;
        assert!(
            of(&rows, "claude")
                .iter()
                .any(|row| row["id"] == "claude:one"),
            "{rows:?}"
        );
        assert_eq!(of(&rows, "antigravity")[0]["email"], "alpha@example.test");

        let claude = root.join("claude-desktop-profiles.json");
        write_private(&claude, br#"{"version":1,"profiles":[]}"#);
        removed("claude:one");
        write_private(&claude, b"half a file");
        write_private(
            &root.join("antigravity-profiles/registry-000000000002.json"),
            b"half a file",
        );
        removed("antigravity:profile:alpha");
        let rows = published(&usage, &root).await;
        assert!(rows.iter().all(|row| row["id"] != "claude:one"), "{rows:?}");
        assert!(
            rows.iter().all(|row| row["email"] != "alpha@example.test"),
            "{rows:?}"
        );
        for provider in ["claude", "antigravity"] {
            assert!(
                of(&rows, provider)
                    .iter()
                    .all(|row| !problem(row).is_empty())
            );
        }
        assert!(of(&rows, "codex").iter().all(|row| problem(row).is_empty()));
    }

    fn zai_key(id: &str, label: &str) -> Value {
        json!({"id": format!("zai:acct:{id}"), "provider": "zai", "platform": "ubuntu",
            "sshHost": null, "label": label, "credential": {"kind": "aac-key", "keyId": id},
            "createdAt": null, "createdBy": null})
    }

    fn zai_list(keys: &[Value]) -> Vec<u8> {
        json!({"version": 2, "accounts": keys})
            .to_string()
            .into_bytes()
    }

    fn zai_ids(rows: &[Value]) -> Vec<String> {
        of(rows, "zai")
            .iter()
            .filter_map(|row| row["id"].as_str().map(str::to_owned))
            .collect()
    }

    #[tokio::test]
    async fn a_missing_claude_list_keeps_its_accounts_and_says_why() {
        let (_dir, root) = active_step3_root();
        let usage = reading_usage(&root);
        let file = root.join("claude-desktop-profiles.json");
        write_private(&file, &signed_in("one"));
        let before = published(&usage, &root).await;
        assert_eq!(told(&before), [("claude:one", "")]);
        std::fs::remove_file(&file).unwrap();
        let after = published(&usage, &root).await;
        assert_eq!(
            told(&after),
            [(
                "claude:one",
                "The Claude account list cannot be read. These accounts come from the last list that could be read."
            )]
        );
    }

    #[tokio::test]
    async fn a_missing_waiting_claude_list_keeps_them_and_says_why() {
        let (_dir, root) = active_step3_root();
        let usage = reading_usage(&root);
        let file = root.join("accounts/claude-pending.json");
        write_private(&file, &waiting("new-one"));
        let before = published(&usage, &root).await;
        assert_eq!(told(&before), [("claude:new-one", "")]);
        std::fs::remove_file(&file).unwrap();
        let after = published(&usage, &root).await;
        assert_eq!(
            told(&after),
            [(
                "claude:new-one",
                "The waiting Claude account list cannot be read. These accounts come from the last list that could be read."
            )]
        );
    }

    #[tokio::test]
    async fn a_missing_codex_list_keeps_its_accounts_and_says_why() {
        let (_dir, root) = active_step3_root();
        let usage = reading_usage(&root);
        let before = published(&usage, &root).await;
        let work = |rows: &[Value]| {
            of(rows, "codex")
                .into_iter()
                .find(|row| row["id"] == "codex:work")
                .cloned()
        };
        assert_eq!(problem(&work(&before).expect("codex:work before")), "");
        std::fs::remove_file(root.join("codex-profiles.yaml")).unwrap();
        let after = published(&usage, &root).await;
        let kept = work(&after).expect("codex:work is kept");
        assert_eq!(
            problem(&kept),
            "The Codex account list cannot be read. These accounts come from the last list that could be read."
        );
    }

    #[tokio::test]
    async fn a_missing_account_list_keeps_its_accounts_and_says_why() {
        let (_dir, root) = active_step3_root();
        let usage = reading_usage(&root);
        let file = root.join("account-usage-accounts.json");
        write_private(
            &file,
            &zai_list(&[zai_key("aaaaaaaa", "Z one"), zai_key("bbbbbbbb", "Z two")]),
        );
        let before = published(&usage, &root).await;
        assert_eq!(zai_ids(&before), ["zai:acct:aaaaaaaa", "zai:acct:bbbbbbbb"]);
        assert!(of(&before, "zai").iter().all(|row| problem(row).is_empty()));
        std::fs::remove_file(&file).unwrap();
        let after = published(&usage, &root).await;
        assert_eq!(zai_ids(&after), ["zai:acct:aaaaaaaa", "zai:acct:bbbbbbbb"]);
        assert!(of(&after, "zai").iter().all(|row| {
            problem(row)
                == "The saved account list cannot be read. These accounts come from the last list that could be read."
        }));
    }

    #[tokio::test]
    async fn a_missing_antigravity_list_keeps_its_accounts_and_says_why() {
        let (_dir, root) = active_step3_root();
        let usage = reading_usage(&root);
        let before = published(&usage, &root).await;
        assert_eq!(of(&before, "antigravity")[0]["email"], "alpha@example.test");
        assert_eq!(problem(of(&before, "antigravity")[0]), "");
        std::fs::remove_file(root.join("antigravity-profiles/registry-000000000001.json")).unwrap();
        let after = published(&usage, &root).await;
        let kept = of(&after, "antigravity");
        assert_eq!(kept.len(), 1, "{after:?}");
        assert_eq!(kept[0]["email"], "alpha@example.test");
        assert_eq!(
            problem(kept[0]),
            "The Antigravity account list cannot be read. These accounts come from the last list that could be read."
        );
    }

    #[tokio::test]
    async fn lists_never_present_stay_empty_and_quiet() {
        let (_dir, root) = active_step3_root();
        std::fs::remove_file(root.join("codex-profiles.yaml")).unwrap();
        let usage = reading_usage(&root);
        std::fs::remove_file(root.join("antigravity-profiles/registry-000000000001.json")).unwrap();
        let rows = published(&usage, &root).await;
        assert!(rows.iter().all(|row| problem(row).is_empty()), "{rows:?}");
        assert!(of(&rows, "claude").is_empty(), "{rows:?}");
        assert!(
            of(&rows, "antigravity")
                .iter()
                .all(|row| row["email"].is_null()),
            "{rows:?}"
        );
        let codex = of(&rows, "codex");
        assert!(
            !codex.is_empty()
                && codex.iter().all(|row| row["message"]
                    .as_str()
                    .is_some_and(|text| text.contains("missing from the profile list"))),
            "{codex:?}"
        );
    }

    #[tokio::test]
    async fn lists_emptied_by_aac_empty_at_once() {
        let (_dir, root) = active_step3_root();
        let usage = reading_usage(&root);
        let list = root.join("account-usage-accounts.json");
        write_private(
            &root.join("claude-desktop-profiles.json"),
            &signed_in("one"),
        );
        write_private(
            &root.join("accounts/claude-pending.json"),
            &waiting("new-one"),
        );
        write_private(&list, &zai_list(&[zai_key("aaaaaaaa", "Z one")]));
        let before = published(&usage, &root).await;
        assert!(
            of(&before, "claude")
                .iter()
                .any(|row| row["id"] == "claude:one")
        );
        assert!(
            of(&before, "claude")
                .iter()
                .any(|row| row["id"] == "claude:new-one")
        );
        assert!(
            of(&before, "zai")
                .iter()
                .any(|row| row["id"] == "zai:acct:aaaaaaaa")
        );
        assert!(
            of(&before, "antigravity")
                .iter()
                .any(|row| row["email"] == "alpha@example.test")
        );
        write_private(
            &root.join("claude-desktop-profiles.json"),
            br#"{"version":1,"profiles":[]}"#,
        );
        write_private(
            &root.join("accounts/claude-pending.json"),
            br#"{"version":1,"profiles":[]}"#,
        );
        write_private(
            &root.join("codex-profiles.yaml"),
            codex_registry::emit(&Registry::empty()).unwrap().as_bytes(),
        );
        write_private(
            &root.join("antigravity-profiles/registry-000000000002.json"),
            br#"{"version":1,"revision":2,"profiles":[],"active":null,"transaction":null}"#,
        );
        write_private(&list, br#"{"version":2,"accounts":[]}"#);
        let after = published(&usage, &root).await;
        assert!(after.iter().all(|row| problem(row).is_empty()), "{after:?}");
        for provider in ["claude", "antigravity"] {
            assert!(of(&after, provider).is_empty(), "{provider}: {after:?}");
        }
        assert!(of(&after, "zai").is_empty(), "{after:?}");
        let codex = of(&after, "codex");
        assert!(
            !codex.is_empty()
                && codex.iter().all(|row| row["message"]
                    .as_str()
                    .is_some_and(|text| text.contains("missing from the profile list"))),
            "{codex:?}"
        );
    }

    #[tokio::test]
    async fn a_deliberate_removal_still_empties_missing_lists_at_once() {
        let (_dir, root) = active_step3_root();
        let usage = reading_usage(&root);
        let list = root.join("account-usage-accounts.json");
        write_private(
            &root.join("claude-desktop-profiles.json"),
            &signed_in("one"),
        );
        write_private(
            &root.join("accounts/claude-pending.json"),
            &waiting("new-one"),
        );
        write_private(&list, &zai_list(&[zai_key("aaaaaaaa", "Z one")]));
        let before = published(&usage, &root).await;
        assert!(
            of(&before, "claude")
                .iter()
                .any(|row| row["id"] == "claude:one")
        );
        assert!(
            of(&before, "claude")
                .iter()
                .any(|row| row["id"] == "claude:new-one")
        );
        assert!(
            of(&before, "zai")
                .iter()
                .any(|row| row["id"] == "zai:acct:aaaaaaaa")
        );
        assert!(
            of(&before, "antigravity")
                .iter()
                .any(|row| row["email"] == "alpha@example.test")
        );
        for file in [
            "claude-desktop-profiles.json",
            "accounts/claude-pending.json",
            "codex-profiles.yaml",
            "antigravity-profiles/registry-000000000001.json",
            "account-usage-accounts.json",
        ] {
            std::fs::remove_file(root.join(file)).unwrap();
        }
        for id in [
            "claude:one",
            "claude:new-one",
            "codex:work",
            "antigravity:profile:alpha",
            "zai:acct:aaaaaaaa",
        ] {
            crate::account_usage::producer::account_removed(&root, id);
        }
        let after = published(&usage, &root).await;
        assert!(after.iter().all(|row| problem(row).is_empty()), "{after:?}");
        assert!(of(&after, "claude").is_empty(), "{after:?}");
        assert!(
            of(&after, "antigravity")
                .iter()
                .all(|row| row["email"] != "alpha@example.test"),
            "{after:?}"
        );
        assert!(
            of(&after, "zai")
                .iter()
                .all(|row| row["id"] != "zai:acct:aaaaaaaa"),
            "{after:?}"
        );
        let codex = of(&after, "codex");
        assert!(
            !codex.is_empty()
                && codex.iter().all(|row| row["message"]
                    .as_str()
                    .is_some_and(|text| text.contains("missing from the profile list"))),
            "{codex:?}"
        );
    }
}
