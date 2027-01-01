//! The failover coordinator's peer and account arbitration (cut gap G4), ported from
//! `usage-failover-service.ts`. It chooses the account and peers, applies the exact wave 67
//! Claude Desktop cadence (target offset, stepped delay, Retry-After floor, verified-success
//! reset), keeps the longer identity hold, and caches the verified reading. Helper scheduling
//! and the cooldown primitives are lane I's (`collection`, `account_usage::failover`); this is
//! the arbitration that removes the TypeScript coordinator. The TS path stays until the cut.

pub use super::contract::UsageIdentity;
use super::contract::{
    self, UsageCandidate, UsageReading, hex_digest, is_failure_code, parse_candidate,
    parse_identity, parse_reading, safe_usage_text, same_identity, usage_timestamp,
};
use super::failover::{self, Cooldown};
use aac_files::registry::Owners;
use aac_views::js_json;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};

const DAY_MS: f64 = 86_400_000.0;
const MAX_CLAUDE_429_STREAK: u8 = 5;

/// A computer the coordinator may read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsageHost {
    /// The dashboard host id.
    pub host: String,
    /// The OS platform.
    pub platform: String,
    /// The private SSH alias, or None for the dashboard computer.
    pub ssh_host: Option<String>,
}

impl UsageHost {
    /// The JSON value the contract hashes.
    pub fn value(&self) -> Value {
        json!({"host": self.host, "platform": self.platform, "sshHost": self.ssh_host.clone().map(Value::String).unwrap_or(Value::Null)})
    }
    pub(crate) fn key(&self) -> String {
        json_text(&json!([self.platform, self.ssh_host]))
    }
}

/// A configured primary source.
#[derive(Clone, Debug)]
pub struct PrimarySource {
    /// The computer.
    pub host: UsageHost,
    /// The selector to read.
    pub selector: String,
    /// The private Claude launcher context.
    pub claude_profile: Option<Value>,
}

impl PrimarySource {
    fn value(&self) -> Value {
        let mut out = self.host.value();
        out["selector"] = json!(self.selector);
        if let Some(profile) = &self.claude_profile {
            out["claudeProfile"] = profile.clone();
        }
        out
    }
}

/// The account/source the coordinator reads.
#[derive(Clone, Debug)]
pub struct UsageFailoverTarget {
    /// The dashboard account id.
    pub account_id: String,
    /// The provider.
    pub provider: String,
    /// The private CCS directory.
    pub ccs_dir: PathBuf,
    /// The full source/credential binding.
    pub binding: String,
    /// The configured primary sources.
    pub primary_sources: Vec<PrimarySource>,
    /// Windows Desktop quota uses the slower staggered cadence.
    pub claude_desktop_cadence: bool,
    /// The expected email, when bound.
    pub expected_email: Option<String>,
    /// The expected identity, when bound.
    pub expected_identity: Option<UsageIdentity>,
}

/// The transport/host/clock effects, injectable for fixtures.
pub trait FailoverDeps: Send + Sync {
    /// Run one helper request on a computer.
    fn transport<'a>(
        &'a self,
        host: &'a UsageHost,
        request: &'a Value,
    ) -> Pin<Box<dyn Future<Output = Result<Value, ()>> + Send + 'a>>;
    /// The configured remote computers.
    fn hosts<'a>(&'a self) -> Pin<Box<dyn Future<Output = Vec<UsageHost>> + Send + 'a>>;
    /// The wall clock in milliseconds.
    fn now(&self) -> f64;
    /// The request deadline override (tests need not wait for a real hang).
    fn request_deadline_ms(&self, _action: &str) -> Option<f64> {
        None
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ClaudeDesktop {
    host: String,
    profiles: Vec<String>,
}

#[derive(Clone, Debug)]
struct SavedReading {
    reading: UsageReading,
    host: String,
    source_host_key: Option<String>,
    candidate: UsageCandidate,
    fallback: bool,
    claude_desktop: Option<ClaudeDesktop>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RefusedCredential {
    word: String,
    expired: bool,
}

/// Everything an account's row says beyond its reading and its status: the answer that refused, the
/// credential that was refused, and the revision of the key both belong to. Replaced as a whole, so no
/// part can outlive the identity, the reading or the key it was about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Refusal {
    revision: String,
    answer: Option<String>,
    credential: Option<RefusedCredential>,
}

impl Refusal {
    /// The same refusal, with the answer this pass started from.
    fn with_answer(self, answer: Option<String>) -> Self {
        Self { answer, ..self }
    }

    /// The same answer without the credential: the identity, the reading or the key it refused is
    /// not this pass's any more, but the row still says what answered.
    fn without_credential(self) -> Self {
        Self {
            revision: String::new(),
            credential: None,
            ..self
        }
    }
}

impl State {
    /// Forget the reading, what was refused with it, and the plan it observed. The answer stays: it is
    /// what the row says about this attempt.
    fn forget_reading(&mut self) {
        self.saved = None;
        self.refusal = std::mem::take(&mut self.refusal).without_credential();
        self.observed_plan = None;
        self.observed_plan_at = None;
        self.observed_plan_peer = None;
    }
}

#[derive(Clone, Debug, Default)]
struct State {
    identity: Option<UsageIdentity>,
    primary: Option<UsageCandidate>,
    saved: Option<SavedReading>,
    next_attempt: f64,
    fresh: Option<bool>,
    fresh_until: f64,
    primary_sign_in: Vec<String>,
    refusal: Refusal,
    observed_plan: Option<String>,
    observed_plan_at: Option<String>,
    observed_plan_peer: Option<contract::MuseUsagePeer>,
}

/// One stored account a discover entry's stores hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundAccount {
    /// The credential identity the listing proved.
    pub identity: UsageIdentity,
    /// Whether another entry of the registry names the same identity.
    pub bound: bool,
    /// One selector the account was listed under, never the discover entry's own
    /// when the account carries another, so the account can be asked for again.
    pub selector: String,
    /// Whether the store the discover entry reads itself holds the account.
    pub listed_under_the_source: bool,
    /// The address the listing confirmed, or None when the tool screened none.
    pub email: Option<String>,
}

/// One store this read could not finish: the computer it is on, and the selector it is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gap {
    /// The computer whose store has the gap (`UsageHost::key()`).
    pub host: String,
    /// The selector the gap is about, `*` for the whole store.
    pub selector: String,
    /// True when the computer was asked only about a named key. It lists nothing for this
    /// entry, so its gap can never keep a remembered account.
    pub named_only: bool,
}

/// What a discover entry's stores hold (`discovered_identities`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Discovered {
    /// Each stored account once, in store order.
    pub found: Vec<FoundAccount>,
    /// The stores whose read did not finish this time, with the computer each is on.
    pub unread: Vec<Gap>,
}

type CachedInventory = (f64, Option<Vec<UsageCandidate>>);

/// The native failover coordinator.
pub struct FailoverCoordinator {
    deps: Arc<dyn FailoverDeps>,
    owners: Owners,
    dashboard_hosts: Vec<&'static str>,
    states: Mutex<HashMap<String, State>>,
    cooldowns: Mutex<HashMap<String, Cooldown>>,
    inventories: Mutex<HashMap<String, CachedInventory>>,
    sign_in_selectors: Mutex<HashMap<String, Vec<String>>>,
    unread_selectors: Mutex<HashMap<String, Vec<String>>>,
    slots: tokio::sync::Semaphore,
}

fn json_text(value: &Value) -> String {
    String::from_utf8(js_json::write(value)).unwrap_or_default()
}

fn computers() -> &'static Value {
    static COMPUTERS: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| {
        serde_json::from_str(include_str!(
            "../../../../web-dashboard/public/computers.json"
        ))
        .unwrap_or(Value::Null)
    });
    &COMPUTERS
}

fn host_label(host: &str) -> String {
    computers()
        .get(host)
        .and_then(|c| c.get("label"))
        .and_then(Value::as_str)
        .unwrap_or(host)
        .to_owned()
}

fn helper_platform(host: &str) -> String {
    let os = computers()
        .get(host)
        .and_then(|c| c.get("os"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if os == "linux" {
        "ubuntu".to_owned()
    } else {
        os.to_owned()
    }
}

fn dashboard_hosts() -> Vec<&'static str> {
    computers()
        .as_object()
        .map(|m| m.keys().map(String::as_str).collect())
        .unwrap_or_default()
}

fn email_matches(expected: Option<&str>, actual: Option<&str>) -> bool {
    match expected {
        None => true,
        Some(expected) => {
            actual.is_some_and(|actual| expected.to_lowercase() == actual.to_lowercase())
        }
    }
}

fn candidate_matches_target(target: &UsageFailoverTarget, candidate: &UsageCandidate) -> bool {
    target
        .expected_identity
        .as_ref()
        .is_none_or(|expected| same_identity(Some(expected), Some(&candidate.identity)))
        && candidate
            .email
            .as_deref()
            .is_none_or(|email| email_matches(target.expected_email.as_deref(), Some(email)))
}

fn windows_claude_source_key(target: &UsageFailoverTarget, host: &UsageHost) -> Option<String> {
    (target.provider == "claude" && host.platform == "windows")
        .then(|| aac_core::sha256_hex(host.key()))
}

fn claude_desktop_provenance(
    target: &UsageFailoverTarget,
    host: &UsageHost,
    candidate: &UsageCandidate,
) -> Option<ClaudeDesktop> {
    if target.provider != "claude" {
        return None;
    }
    let mut profiles: Vec<String> = candidate
        .selectors
        .iter()
        .filter_map(|selector| selector.strip_prefix("claude-desktop-profile:"))
        .filter(|id| !id.is_empty() && id.len() <= 128)
        .map(str::to_owned)
        .collect();
    profiles.sort();
    profiles.dedup();
    profiles.truncate(64);
    if profiles.is_empty() {
        return None;
    }
    let host = super::producer::source_host(&host.platform, host.ssh_host.as_deref()).0;
    Some(ClaudeDesktop { host, profiles })
}

fn saved_claude_desktop(value: Option<&Value>) -> Option<ClaudeDesktop> {
    let value = value?.as_object()?;
    let host = value.get("host")?.as_str()?.trim();
    if host.is_empty() || host.len() > 64 {
        return None;
    }
    let mut profiles: Vec<String> = value
        .get("profiles")?
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .filter(|id| !id.is_empty() && id.len() <= 128)
        .take(64)
        .map(str::to_owned)
        .collect();
    profiles.sort();
    profiles.dedup();
    if profiles.is_empty() {
        return None;
    }
    Some(ClaudeDesktop {
        host: host.to_owned(),
        profiles,
    })
}

fn response_is_rate_limited(response: &Value) -> bool {
    response.get("action").and_then(Value::as_str) == Some("collect")
        && (response.get("failureCode").and_then(Value::as_str) == Some("rate_limited")
            || (response.get("failureCode").and_then(Value::as_str) == Some("source_changed")
                && response.get("rateLimited") == Some(&json!(true))))
}

const COORDINATOR_SLOTS: usize = 3;

fn request_deadline_ms(deps: &dyn FailoverDeps, action: &str) -> u64 {
    deps.request_deadline_ms(action)
        .filter(|ms| ms.is_finite() && *ms >= 0.0)
        .map_or(if action == "collect" { 35_000 } else { 15_000 }, |ms| {
            ms as u64
        })
}

fn tracks_verified_plan(target: &UsageFailoverTarget) -> bool {
    target.provider == "muse" || target.provider == "cursor"
}

impl FailoverCoordinator {
    /// A coordinator with the given effects and file owners.
    pub fn new(deps: Arc<dyn FailoverDeps>, owners: Owners) -> Self {
        Self {
            deps,
            owners,
            dashboard_hosts: dashboard_hosts(),
            states: Mutex::new(HashMap::new()),
            cooldowns: Mutex::new(HashMap::new()),
            inventories: Mutex::new(HashMap::new()),
            sign_in_selectors: Mutex::new(HashMap::new()),
            unread_selectors: Mutex::new(HashMap::new()),
            slots: tokio::sync::Semaphore::new(COORDINATOR_SLOTS),
        }
    }

    fn now(&self) -> f64 {
        self.deps.now()
    }

    /// The target's observation/cooldown key (the digest the TS coordinator hashes).
    pub fn key(&self, target: &UsageFailoverTarget) -> String {
        let ccs = aac_files::path::node::resolve(&target.ccs_dir, &target.ccs_dir)
            .unwrap_or_else(|_| target.ccs_dir.clone());
        let sources: Vec<Value> = target.primary_sources.iter().map(|s| s.value()).collect();
        let expected_email = target.expected_email.as_deref().map(|e| e.to_lowercase());
        let array = json!([
            ccs.to_string_lossy(),
            target.provider,
            target.account_id,
            target.binding,
            sources,
            expected_email.map(Value::String).unwrap_or(Value::Null),
            target
                .expected_identity
                .as_ref()
                .map(|i| i.value())
                .unwrap_or(Value::Null),
        ]);
        aac_core::sha256_hex(js_json::write(&array))
    }

    fn file(&self, target: &UsageFailoverTarget) -> PathBuf {
        target
            .ccs_dir
            .join("account-usage-failover")
            .join(format!("{}.json", self.key(target)))
    }

    fn matches_identity(
        &self,
        target: &UsageFailoverTarget,
        identity: Option<&UsageIdentity>,
        candidate: &UsageCandidate,
        host: &str,
    ) -> bool {
        same_identity(identity, Some(&candidate.identity))
            || (target.provider == "muse"
                && contract::is_bound_muse_peer(
                    &target.ccs_dir,
                    &self.key(target),
                    identity,
                    &candidate.identity,
                    host,
                    &self.dashboard_hosts,
                ))
    }

    fn validate_saved(&self, target: &UsageFailoverTarget, state: &mut State) {
        if let Some(peer) = state.observed_plan_peer.clone()
            && !self.matches_identity(
                target,
                state.identity.as_ref(),
                &UsageCandidate {
                    locator: String::new(),
                    selectors: vec![],
                    identity: peer.identity.clone(),
                    revision: String::new(),
                    email: None,
                    plan: None,
                },
                &peer.host,
            )
        {
            state.observed_plan = None;
            state.observed_plan_at = None;
            state.observed_plan_peer = None;
        }
        if let Some(saved) = state.saved.clone()
            && !self.matches_identity(
                target,
                state.identity.as_ref(),
                &saved.candidate,
                &saved.host,
            )
        {
            state.saved = None;
        }
    }

    fn state(&self, target: &UsageFailoverTarget) -> State {
        let key = self.key(target);
        let mut states = self.states.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = states.get_mut(&key) {
            self.validate_saved(target, existing);
            return existing.clone();
        }
        let state = self.load(target, &key);
        states.insert(key.clone(), state.clone());
        if states.len() > 256 {
            let evict = states.keys().find(|k| *k != &key).cloned();
            if let Some(old) = evict {
                states.remove(&old);
            }
        }
        state
    }

    fn load(&self, target: &UsageFailoverTarget, key: &str) -> State {
        let mut state = State {
            identity: target.expected_identity.clone(),
            ..Default::default()
        };
        let value = contract::read_private_cache(&self.file(target));
        if let Some(obj) = value.as_object()
            && obj.get("version").and_then(Value::as_f64) == Some(1.0)
            && obj.get("key").and_then(Value::as_str) == Some(key)
        {
            if let Some(sign_in) = obj.get("primarySignIn").and_then(Value::as_array)
                && sign_in.len() <= 2
                && sign_in
                    .iter()
                    .all(|h| matches!(h.as_str(), Some("mac") | Some("windows")))
            {
                state.primary_sign_in = sign_in
                    .iter()
                    .filter_map(|h| h.as_str().map(str::to_owned))
                    .collect();
            }
            let revision = obj
                .get("refusedCredentialRevision")
                .and_then(Value::as_str)
                .filter(|revision| {
                    revision.len() == 64 && revision.bytes().all(|b| b.is_ascii_hexdigit())
                })
                .unwrap_or("");
            let credential = if revision.is_empty() {
                None
            } else {
                obj.get("refusedCredential")
                    .and_then(Value::as_str)
                    .filter(|word| is_credential_word(word))
                    .map(|word| RefusedCredential {
                        word: word.to_owned(),
                        expired: obj.get("refusedCredentialExpired") == Some(&json!(true)),
                    })
            };
            state.refusal = Refusal {
                revision: revision.to_owned(),
                answer: obj
                    .get("primaryFailure")
                    .and_then(Value::as_str)
                    .filter(|failure| is_failure_code(failure))
                    .map(str::to_owned),
                credential,
            };
            let identity = parse_identity(obj.get("identity").unwrap_or(&Value::Null));
            let identity_matches_target = identity.as_ref().is_some_and(|id| {
                target
                    .expected_identity
                    .as_ref()
                    .is_none_or(|expected| same_identity(Some(expected), Some(id)))
            });
            if !identity_matches_target {
                state.refusal = std::mem::take(&mut state.refusal).without_credential();
            }
            if identity_matches_target {
                state.identity = identity;
                state.observed_plan = if tracks_verified_plan(target) {
                    safe_usage_text(obj.get("observedPlan").unwrap_or(&Value::Null), 160)
                } else {
                    None
                };
                state.observed_plan_at = usage_timestamp(
                    obj.get("observedPlanAt").unwrap_or(&Value::Null),
                    self.now(),
                );
                if state.observed_plan_at.is_none() {
                    state.observed_plan = None;
                }
                if let Some(peer) = obj.get("observedPlanPeer")
                    && !peer.is_null()
                {
                    state.observed_plan_peer = if target.provider == "muse" {
                        contract::parse_muse_peer(peer, &self.dashboard_hosts)
                    } else {
                        None
                    };
                    if state.observed_plan_peer.is_none() {
                        state.observed_plan = None;
                        state.observed_plan_at = None;
                    }
                }
                state.primary = parse_candidate(obj.get("primary").unwrap_or(&Value::Null));
                if let Some(saved) = obj.get("saved").and_then(Value::as_object) {
                    let host = saved.get("host").and_then(Value::as_str).unwrap_or("");
                    if self.dashboard_hosts.contains(&host) {
                        let reading =
                            parse_reading(saved.get("reading").unwrap_or(&Value::Null), self.now());
                        let candidate =
                            parse_candidate(saved.get("candidate").unwrap_or(&Value::Null));
                        if let (Some(candidate), Some(reading)) = (candidate, reading)
                            && reading.has_usage()
                            && email_matches(
                                target.expected_email.as_deref(),
                                reading.email.as_deref(),
                            )
                        {
                            state.saved = Some(SavedReading {
                                reading,
                                candidate,
                                host: host.to_owned(),
                                source_host_key: saved
                                    .get("sourceHostKey")
                                    .and_then(Value::as_str)
                                    .filter(|key| hex_digest(key))
                                    .map(str::to_owned),
                                fallback: saved.get("fallback") == Some(&json!(true)),
                                claude_desktop: saved_claude_desktop(saved.get("claudeDesktop")),
                            });
                        }
                    }
                }
                state.fresh = match obj.get("fresh") {
                    Some(&json!(true))
                        if state
                            .saved
                            .as_ref()
                            .is_some_and(|s| s.reading.status == "ok") =>
                    {
                        Some(true)
                    }
                    Some(&json!(false)) => Some(false),
                    _ => None,
                };
                if let Some(until) = obj.get("freshUntil").and_then(Value::as_f64)
                    && until.is_finite()
                {
                    state.fresh_until = until.min(self.now() + DAY_MS);
                }
            }
            if (identity_matches_target
                || (target.claude_desktop_cadence
                    && state.refusal.answer.as_deref() == Some("source_changed")))
                && let Some(next) = obj.get("nextAttempt").and_then(Value::as_f64)
                && next.is_finite()
            {
                state.next_attempt = next.min(self.now() + DAY_MS);
            }
        }
        self.validate_saved(target, &mut state);
        state
    }

    fn persist(&self, target: &UsageFailoverTarget, state: &mut State) {
        self.validate_saved(target, state);
        let key = self.key(target);
        let saved = state.saved.as_ref().map(|s| {
            let mut value = json!({
                "reading": s.reading.value(), "candidate": s.candidate.value(), "host": s.host, "fallback": s.fallback,
            });
            if let Some(key) = &s.source_host_key {
                value["sourceHostKey"] = json!(key);
            }
            if let Some(claude) = &s.claude_desktop {
                value["claudeDesktop"] =
                    json!({"host": claude.host, "profiles": claude.profiles});
            }
            value
        });
        let mut value = json!({
            "version": 1,
            "key": key,
            "identity": state.identity.as_ref().map(|i| i.value()).unwrap_or(Value::Null),
            "primary": state.primary.as_ref().map(|c| c.value()).unwrap_or(Value::Null),
            "saved": saved,
            "nextAttempt": state.next_attempt,
            "fresh": state.fresh.map(Value::Bool).unwrap_or(Value::Null),
            "freshUntil": state.fresh_until,
            "primaryFailure": state.refusal.answer.clone().map(Value::String).unwrap_or(Value::Null),
            "primarySignIn": state.primary_sign_in,
            "observedPlan": state.observed_plan.clone().map(Value::String).unwrap_or(Value::Null),
            "observedPlanAt": state.observed_plan_at.clone().map(Value::String).unwrap_or(Value::Null),
            "observedPlanPeer": state.observed_plan_peer.as_ref().map(|p| json!({"host": p.host, "identity": p.identity.value()})).unwrap_or(Value::Null),
        });
        if let Some(refused) = &state.refusal.credential {
            value["refusedCredential"] = json!(refused.word);
            value["refusedCredentialRevision"] = json!(state.refusal.revision);
            if refused.expired {
                value["refusedCredentialExpired"] = json!(true);
            }
        }
        let bytes = js_json::write(&value);
        if bytes.len() > 256 * 1024 {
            return;
        }
        let file = format!("{}.json", key);
        let Ok(rows) = aac_files::registry::rows() else {
            return;
        };
        if let Ok(store) = self.owners.claim(
            rows,
            "account-usage-observations",
            &target.ccs_dir,
            Some(&file),
        ) {
            let _ = store.write_private_cache(&bytes);
        }
    }

    fn fresh_until(&self, target: &UsageFailoverTarget, refresh_after_seconds: f64) -> f64 {
        let seconds = if refresh_after_seconds > 0.0 {
            refresh_after_seconds.min(86_400.0)
        } else {
            read_refresh_seconds(&target.ccs_dir)
        };
        self.now() + seconds * 1000.0
    }

    fn cooldown_state(&self, ccs_dir: &Path, key: &str) -> Cooldown {
        let memory = self
            .cooldowns
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(key)
            .copied()
            .unwrap_or_default();
        let saved = failover::persisted(ccs_dir, key, self.now())
            .ok()
            .flatten()
            .unwrap_or_default();
        Cooldown::merge(memory, saved, self.now())
    }

    fn hold_cooldown_inner(
        &self,
        ccs_dir: &Path,
        key: &str,
        requested_until: f64,
        streak: Option<u8>,
    ) -> f64 {
        if !hex_digest(key) || !requested_until.is_finite() {
            return 0.0;
        }
        let now = self.now();
        let previous = self.cooldown_state(ccs_dir, key);
        let merged = previous.hold(now, requested_until, streak);
        self.cooldowns
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.to_owned(), merged);
        let mut record = json!({"now": now, "until": merged.until});
        if let Some(streak) = merged.claude_429_streak {
            record["claude429Streak"] = json!(streak);
        }
        let _ = failover::save(&self.owners, ccs_dir, key, &js_json::write(&record));
        merged.until
    }

    fn set_cooldown(&self, ccs_dir: &Path, key: &str, until: f64, streak: Option<u8>) {
        let streak = streak.or_else(|| self.cooldown_state(ccs_dir, key).claude_429_streak);
        self.cooldowns
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                key.to_owned(),
                Cooldown {
                    until,
                    claude_429_streak: streak,
                },
            );
    }

    /// The identity hold a native collector must respect before its own request.
    pub fn cooldown_until(&self, target: &UsageFailoverTarget) -> f64 {
        let state = self.state(target);
        let Some(identity) = target.expected_identity.clone().or(state.identity) else {
            return 0.0;
        };
        let key = identity_cooldown_key(&target.ccs_dir, &target.provider, &identity);
        let until = self.cooldown_state(&target.ccs_dir, &key).until;
        if until > self.now() { until } else { 0.0 }
    }

    /// Apply an external hold (a native collector's own 429).
    pub fn hold_cooldown(&self, target: &UsageFailoverTarget, requested_until: f64) -> f64 {
        let mut state = self.state(target);
        let Some(identity) = target.expected_identity.clone().or(state.identity.clone()) else {
            return 0.0;
        };
        let key = identity_cooldown_key(&target.ccs_dir, &target.provider, &identity);
        let until = self.hold_cooldown_inner(&target.ccs_dir, &key, requested_until, None);
        self.set_cooldown(&target.ccs_dir, &key, until, None);
        state.next_attempt = state.next_attempt.max(until);
        state.fresh = Some(false);
        state.refusal = std::mem::take(&mut state.refusal).with_answer(Some("rate_limited".into()));
        self.persist(target, &mut state);
        self.states
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(self.key(target), state);
        until
    }
}

/// `identityUsageCooldownKey`.
pub fn identity_cooldown_key(ccs_dir: &Path, provider: &str, identity: &UsageIdentity) -> String {
    let ccs =
        aac_files::path::node::resolve(ccs_dir, ccs_dir).unwrap_or_else(|_| ccs_dir.to_path_buf());
    aac_core::sha256_hex(js_json::write(&json!([
        ccs.to_string_lossy(),
        provider,
        identity.value()
    ])))
}

pub(crate) fn read_refresh_seconds(ccs_dir: &Path) -> f64 {
    let file = ccs_dir.join("account-refresh-settings.json");
    let value = contract::read_private_cache(&file);
    value
        .get("refreshIntervalSeconds")
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite() && (30.0..=3600.0).contains(n))
        .unwrap_or(60.0)
}

fn has_usage_value(account: &Value) -> bool {
    let status = account.get("status").and_then(Value::as_str).unwrap_or("");
    (status == "ok" || status == "cached")
        && account
            .get("windows")
            .and_then(Value::as_array)
            .is_some_and(|w| !w.is_empty())
        && account.get("sampledAt").is_some_and(|s| !s.is_null())
}

fn primary_answer(state: &mut State, response: &Value, revision: &str) {
    let code = response.get("failureCode").and_then(Value::as_str);
    let accepted = response
        .get("sample")
        .is_some_and(|sample| sample.get("status").and_then(Value::as_str) == Some("ok"));
    let held = std::mem::take(&mut state.refusal);
    let credential = if accepted {
        None
    } else if code == Some("needs_sign_in") {
        response
            .get("refusedCredential")
            .and_then(Value::as_str)
            .filter(|word| is_credential_word(word))
            .map(|word| RefusedCredential {
                word: word.to_owned(),
                expired: response.get("refusedCredentialExpired") == Some(&json!(true)),
            })
    } else {
        held.credential.filter(|_| held.revision == revision)
    };
    state.refusal = Refusal {
        revision: revision.to_owned(),
        answer: code.map(str::to_owned),
        credential,
    };
}

pub(crate) fn selector_unread(selector: &str, gaps: &[String]) -> bool {
    let family = selector
        .split_once(':')
        .map(|(family, _)| format!("{family}:*"))
        .filter(|_| {
            selector != "claude-profile:default"
                || !gaps.iter().any(|gap| gap == "claude-code-instances:*")
        });
    gaps.iter()
        .any(|gap| gap == "*" || gap == selector || family.as_ref() == Some(gap))
}

fn replaces_saved(
    target: &UsageFailoverTarget,
    saved: Option<&SavedReading>,
    reading: &UsageReading,
) -> bool {
    saved.is_none_or(|saved| {
        (target.provider == "claude" && reading.status == "ok")
            || parse_opt(reading.sampled_at.as_deref())
                >= parse_opt(saved.reading.sampled_at.as_deref())
    })
}

fn parse_opt(s: Option<&str>) -> f64 {
    s.and_then(contract::parse_ms).unwrap_or(f64::NAN)
}

fn parse_zero(s: Option<&str>) -> f64 {
    let v = parse_opt(s);
    if v.is_nan() { 0.0 } else { v }
}

impl FailoverCoordinator {
    fn inventory_key(&self, target: &UsageFailoverTarget, host: &UsageHost) -> String {
        json_text(&json!([
            target.ccs_dir.to_string_lossy(),
            target.provider,
            host.key(),
            self.claude_profile(target, host).unwrap_or(Value::Null),
        ]))
    }

    fn claude_profile(&self, target: &UsageFailoverTarget, host: &UsageHost) -> Option<Value> {
        if target.provider != "claude" {
            return None;
        }
        target
            .primary_sources
            .iter()
            .find(|s| s.host.key() == host.key())
            .and_then(|s| s.claude_profile.clone())
    }

    fn apply_inventory_sign_in(
        &self,
        target: &UsageFailoverTarget,
        state: &mut State,
        host: &UsageHost,
    ) {
        if target.provider != "claude" || (host.platform != "mac" && host.platform != "windows") {
            return;
        }
        let selectors = self
            .sign_in_selectors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&self.inventory_key(target, host))
            .cloned()
            .unwrap_or_default();
        if target
            .primary_sources
            .iter()
            .any(|s| s.host.key() == host.key() && selectors.contains(&s.selector))
            && !state.primary_sign_in.contains(&host.platform)
        {
            state.primary_sign_in.push(host.platform.clone());
        }
    }

    async fn inventory(
        &self,
        target: &UsageFailoverTarget,
        host: &UsageHost,
    ) -> Option<Vec<UsageCandidate>> {
        let key = self.inventory_key(target, host);
        {
            let cached = self.inventories.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((expires, candidates)) = cached.get(&key)
                && *expires > self.now()
            {
                return candidates.clone();
            }
        }
        let mut request = json!({"version":1,"action":"inventory","provider":target.provider});
        if let Some(profile) = self.claude_profile(target, host) {
            request["claudeProfile"] = profile;
        }
        if host.ssh_host.is_none() {
            request["ccsDir"] = json!(target.ccs_dir.to_string_lossy());
        }
        let response = self.request(host, &request).await.ok();
        let result = match response {
            Some(value)
                if value.get("action").and_then(Value::as_str) == Some("inventory")
                    && value.get("failed").and_then(Value::as_bool) != Some(true) =>
            {
                let parsed = value
                    .get("candidates")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(parse_candidate).collect::<Vec<_>>());
                if parsed.is_some() {
                    if target.provider == "claude" {
                        let sign_in = value
                            .get("signInNeededSelectors")
                            .and_then(Value::as_array)
                            .map(|a| {
                                a.iter()
                                    .filter_map(|s| s.as_str().map(str::to_owned))
                                    .collect()
                            })
                            .unwrap_or_default();
                        self.sign_in_selectors
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .insert(key.clone(), sign_in);
                    }
                    let incomplete = value
                        .get("incompleteSelectors")
                        .and_then(Value::as_array)
                        .map(|a| {
                            a.iter()
                                .filter_map(|s| s.as_str().map(str::to_owned))
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    let mut unread = incomplete;
                    for selector in value
                        .get("unconfirmedSelectors")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                    {
                        if !unread.iter().any(|seen| seen == selector) {
                            unread.push(selector.to_owned());
                        }
                    }
                    if !unread.is_empty() {
                        self.unread_selectors
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .insert(key.clone(), unread);
                    } else {
                        self.unread_selectors
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .remove(&key);
                    }
                }
                parsed
            }
            _ => None,
        };
        if result.is_none() {
            if target.provider == "claude" {
                self.sign_in_selectors
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&key);
            }
            self.unread_selectors
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&key);
        }
        self.inventories
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, (self.now() + 15_000.0, result.clone()));
        result
    }

    async fn request(&self, host: &UsageHost, request: &Value) -> Result<Value, ()> {
        let action = request.get("action").and_then(Value::as_str).unwrap_or("");
        let wait = std::time::Duration::from_millis(request_deadline_ms(&*self.deps, action));
        let _permit = tokio::time::timeout(wait, self.slots.acquire())
            .await
            .map_err(|_| ())?
            .map_err(|_| ())?;
        self.deps.transport(host, request).await
    }

    fn apply_cooldown(
        &self,
        target: &UsageFailoverTarget,
        state: &mut State,
        cooldown_key: &str,
    ) -> bool {
        let merged = self.cooldown_state(&target.ccs_dir, cooldown_key);
        if merged.until <= self.now() {
            self.cooldowns
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(cooldown_key);
            return false;
        }
        self.cooldowns
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(cooldown_key.to_owned(), merged);
        state.next_attempt = state.next_attempt.max(merged.until);
        true
    }

    async fn cursor_session(
        &self,
        target: &UsageFailoverTarget,
        state: &mut State,
    ) -> (Option<(UsageHost, UsageCandidate)>, bool, bool) {
        let mut hosts: Vec<UsageHost> = target
            .primary_sources
            .iter()
            .map(|s| s.host.clone())
            .collect();
        hosts.extend(self.deps.hosts().await);
        let mut dedup: Vec<UsageHost> = Vec::new();
        for host in hosts {
            if !dedup.iter().any(|h| h.key() == host.key()) {
                dedup.push(host);
            }
        }
        let selector = target
            .primary_sources
            .first()
            .map(|s| s.selector.clone())
            .unwrap_or_else(|| "discover".into());
        let mut found: Vec<(UsageHost, UsageCandidate)> = Vec::new();
        let mut configured_unreadable = false;
        for host in &dedup {
            let candidates = self.inventory(target, host).await;
            self.apply_inventory_sign_in(target, state, host);
            let configured = target.primary_sources.iter().any(|s| {
                s.host.key() == host.key()
                    || (s.selector == "discover"
                        && s.host.ssh_host.is_none()
                        && s.host.host == host.host)
            });
            let gaps = self
                .unread_selectors
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&self.inventory_key(target, host))
                .cloned()
                .unwrap_or_default();
            if configured
                && (candidates.is_none() || gaps.iter().any(|g| g == "*" || g == &selector))
            {
                configured_unreadable = true;
            }
            let Some(candidates) = candidates else {
                continue;
            };
            for candidate in candidates {
                if !candidate.selectors.contains(&selector) {
                    continue;
                }
                if candidate_matches_target(target, &candidate) {
                    found.push((host.clone(), candidate));
                }
            }
        }
        let mut by_identity: Vec<(String, (UsageHost, UsageCandidate))> = Vec::new();
        for item in found {
            let id = json_text(&json!([item.1.identity.kind, item.1.identity.key]));
            if !by_identity.iter().any(|(k, _)| *k == id) {
                by_identity.push((id, item));
            }
        }
        if by_identity.len() > 1 {
            return (None, true, configured_unreadable);
        }
        if let [(_, chosen)] = by_identity.as_slice() {
            return (Some(chosen.clone()), false, configured_unreadable);
        }
        (None, false, configured_unreadable)
    }

    async fn peer_lists(
        &self,
        target: &UsageFailoverTarget,
        state: &mut State,
    ) -> Vec<(UsageHost, Option<Vec<UsageCandidate>>)> {
        let mut hosts: Vec<UsageHost> = target
            .primary_sources
            .iter()
            .map(|s| s.host.clone())
            .collect();
        hosts.extend(self.deps.hosts().await);
        let mut dedup: Vec<UsageHost> = Vec::new();
        for host in hosts {
            if !dedup.iter().any(|h| h.key() == host.key()) {
                dedup.push(host);
            }
        }
        let mut lists = Vec::new();
        for host in dedup {
            let candidates = self.inventory(target, &host).await;
            lists.push((host, candidates));
        }
        for (host, _) in &lists {
            self.apply_inventory_sign_in(target, state, host);
        }
        lists
    }

    fn retain_extras(
        &self,
        target: &UsageFailoverTarget,
        state: &State,
        reading: UsageReading,
        candidate: &UsageCandidate,
        host: &str,
    ) -> UsageReading {
        if target.provider != "claude" {
            return reading;
        }
        let previous = state.saved.as_ref();
        let same_source = previous.is_some_and(|p| {
            p.host == host
                && p.candidate.locator == candidate.locator
                && p.candidate.revision == candidate.revision
                && same_identity(Some(&p.candidate.identity), Some(&candidate.identity))
        });
        contract::retain_claude_extras(
            previous.map(|p| &p.reading),
            &reading,
            same_source,
            self.now(),
        )
    }

    fn reads_configured_source(
        target: &UsageFailoverTarget,
        source: &PrimarySource,
        state: &State,
        candidate: &UsageCandidate,
    ) -> bool {
        !source.selector.starts_with("claude-desktop-profile:")
            || same_identity(state.identity.as_ref(), Some(&candidate.identity))
            || target.expected_email.as_deref().is_some_and(|expected| {
                candidate
                    .email
                    .as_deref()
                    .is_some_and(|email| email_matches(Some(expected), Some(email)))
            })
    }

    fn uses_primary_selector(target: &UsageFailoverTarget, candidate: &UsageCandidate) -> bool {
        target
            .primary_sources
            .iter()
            .any(|source| candidate.selectors.contains(&source.selector))
    }

    fn other_claude_login_works(target: &UsageFailoverTarget, state: &State) -> bool {
        target.provider == "claude"
            && state.saved.as_ref().is_some_and(|saved| {
                same_identity(state.identity.as_ref(), Some(&saved.candidate.identity))
                    && email_matches(
                        target.expected_email.as_deref(),
                        saved.reading.email.as_deref(),
                    )
                    && !Self::uses_primary_selector(target, &saved.candidate)
            })
    }

    pub(super) fn claude_login_covers(&self, target: &UsageFailoverTarget) -> bool {
        Self::other_claude_login_works(target, &self.state(target))
    }

    /// Display-only quota recovery; never changes which account a program uses.
    pub fn peek(&self, target: &UsageFailoverTarget, template: &Value) -> Value {
        let state = self.state(target);
        let newer = parse_opt(template.get("sampledAt").and_then(Value::as_str))
            > parse_opt(
                state
                    .saved
                    .as_ref()
                    .and_then(|s| s.reading.sampled_at.as_deref()),
            );
        let saved_sampled_value = state.saved.as_ref().map(|s| json!(s.reading.sampled_at));
        let same_cached = template.get("status").and_then(Value::as_str) == Some("cached")
            && template.get("sampledAt") == saved_sampled_value.as_ref();
        if has_usage_value(template) && (state.saved.is_none() || newer || same_cached) {
            return self.with_sign_in(target, template.clone(), &state);
        }
        self.project(target, template, &state, state.fresh != Some(true))
    }

    /// Every distinct credential identity the target's primary computer stores for its selector,
    /// in store order, each marked bound when a candidate carrying one of `bound` selectors (an
    /// account the registry already names, such as `aac-key:<id>`) holds the same identity
    /// (`discoveredIdentities`). `unread` lists the `bound` selectors whose stores could not be
    /// read this time: their keys are unknown, so they are never treated as free. Each found
    /// account also carries one of the selectors it was listed under, other than the discover
    /// entry's own where it has one, and the address its listing confirmed, so a row built for
    /// it can be asked for again without asking for every account of the store, and whether the
    /// store the discover entry reads itself holds it. An Antigravity account is known only
    /// through the listing of the store that holds it (agy's own, an older store beside it, a T3
    /// instance, a saved copy), so that entry lists every Antigravity store of the computer, not
    /// only its own. An inventory of local stores only: no provider is asked and no secret
    /// leaves the helper. None when the computer's stores could not be read at all.
    pub async fn discovered_identities(
        &self,
        target: &UsageFailoverTarget,
        bound: &[String],
    ) -> Option<Discovered> {
        self.discovered_identities_with_hosts(target, bound, &[])
            .await
            .map(|(discovered, _)| discovered)
    }

    pub(crate) async fn discovered_identities_with_hosts(
        &self,
        target: &UsageFailoverTarget,
        bound: &[String],
        bound_hosts: &[UsageHost],
    ) -> Option<(Discovered, Vec<UsageHost>)> {
        let source = target.primary_sources.first()?;
        let every_store = target.provider == "antigravity";
        let mut discover_hosts = vec![source.host.clone()];
        for host in self.deps.hosts().await {
            if host.host == source.host.host
                && !discover_hosts.iter().any(|seen| seen.key() == host.key())
            {
                discover_hosts.push(host);
            }
        }
        let mut extra_bound_hosts = Vec::new();
        if !bound.is_empty() {
            for host in bound_hosts {
                if !discover_hosts.iter().any(|seen| seen.key() == host.key())
                    && !extra_bound_hosts
                        .iter()
                        .any(|seen: &UsageHost| seen.key() == host.key())
                {
                    extra_bound_hosts.push(host.clone());
                }
            }
        }
        let mut unread: Vec<Gap> = Vec::new();
        let mut taken: Vec<UsageIdentity> = Vec::new();
        let mut raw_found: Vec<(UsageIdentity, UsageHost, String, bool, Option<String>)> =
            Vec::new();
        let keep_gaps =
            |gaps: &[String], host: &UsageHost, named_only: bool, unread: &mut Vec<Gap>| {
                for gap in gaps {
                    let one = Gap {
                        host: host.key(),
                        selector: gap.clone(),
                        named_only,
                    };
                    if !unread.contains(&one) {
                        unread.push(one);
                    }
                }
            };
        for host in &discover_hosts {
            let Some(candidates) = self.inventory(target, host).await else {
                let whole = Gap {
                    host: host.key(),
                    selector: "*".to_owned(),
                    named_only: false,
                };
                if !unread.contains(&whole) {
                    unread.push(whole);
                }
                continue;
            };
            let gaps = self
                .unread_selectors
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&self.inventory_key(target, host))
                .cloned()
                .unwrap_or_default();
            keep_gaps(&gaps, host, false, &mut unread);
            for candidate in &candidates {
                if candidate.selectors.iter().any(|s| bound.contains(s))
                    && !taken.contains(&candidate.identity)
                {
                    taken.push(candidate.identity.clone());
                }
                let ours = candidate.selectors.contains(&source.selector);
                if ours || every_store {
                    let own = candidate
                        .selectors
                        .iter()
                        .find(|selector| **selector != source.selector)
                        .cloned()
                        .unwrap_or_else(|| source.selector.clone());
                    raw_found.push((
                        candidate.identity.clone(),
                        host.clone(),
                        own,
                        ours,
                        candidate.email.clone(),
                    ));
                }
            }
        }
        for host in &extra_bound_hosts {
            let Some(candidates) = self.inventory(target, host).await else {
                let whole = Gap {
                    host: host.key(),
                    selector: "*".to_owned(),
                    named_only: true,
                };
                if !unread.contains(&whole) {
                    unread.push(whole);
                }
                continue;
            };
            let gaps = self
                .unread_selectors
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&self.inventory_key(target, host))
                .cloned()
                .unwrap_or_default();
            keep_gaps(&gaps, host, true, &mut unread);
            for candidate in &candidates {
                if candidate.selectors.iter().any(|s| bound.contains(s))
                    && !taken.contains(&candidate.identity)
                {
                    taken.push(candidate.identity.clone());
                }
            }
        }
        let mut found: Vec<FoundAccount> = Vec::new();
        let mut hosts: Vec<UsageHost> = Vec::new();
        for (identity, host, selector, ours, email) in raw_found {
            if found.iter().any(|seen| seen.identity == identity) {
                continue;
            }
            let bound = taken.contains(&identity);
            found.push(FoundAccount {
                identity,
                bound,
                selector,
                listed_under_the_source: ours,
                email,
            });
            hosts.push(host);
        }
        Some((Discovered { found, unread }, hosts))
    }

    /// The credential identity the target's shown reading came from, or None before it has one
    /// (`readingIdentity`). Read-only: never creates or changes state and asks no provider. A
    /// saved reading on disk counts when no state is loaded yet, so the first sample after a
    /// restart still names the identity (N3). A loaded state with no saved reading names
    /// nothing and never falls back to disk (L1): after a refused persist, disk can still hold
    /// an older reading the loaded state has already let go of, exactly as in TypeScript.
    pub fn reading_identity(&self, target: &UsageFailoverTarget) -> Option<UsageIdentity> {
        let key = self.key(target);
        let held = self
            .states
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .map(|state| {
                state
                    .saved
                    .as_ref()
                    .map(|saved| saved.candidate.identity.clone())
            });
        match held {
            Some(saved) => saved,
            None => self
                .load(target, &key)
                .saved
                .map(|saved| saved.candidate.identity),
        }
    }

    /// Collect a reading for the account.
    pub async fn collect(&self, target: &UsageFailoverTarget, template: &Value) -> Value {
        self.run(target, template, false).await
    }

    /// Recover using an already-read primary.
    pub async fn recover(&self, target: &UsageFailoverTarget, primary: &Value) -> Value {
        self.run(target, primary, true).await
    }

    async fn run(
        &self,
        target: &UsageFailoverTarget,
        template: &Value,
        primary_already_read: bool,
    ) -> Value {
        if template.get("statusReason").and_then(Value::as_str) == Some("identity_unbound") {
            return template.clone();
        }
        let key = self.key(target);
        let mut state = self.state(target);
        if self.now() >= state.next_attempt {
            let outcome = self
                .refresh(target, template, &mut state, primary_already_read)
                .await;
            if outcome.is_err() {
                state.next_attempt = self.now() + 30_000.0;
            }
            self.persist(target, &mut state);
            self.states
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(key, state.clone());
        }
        let sampled = parse_opt(template.get("sampledAt").and_then(Value::as_str));
        let saved_sampled = parse_opt(
            state
                .saved
                .as_ref()
                .and_then(|s| s.reading.sampled_at.as_deref()),
        );
        let saved_sampled_value = state.saved.as_ref().map(|s| json!(s.reading.sampled_at));
        let keep_template = has_usage_value(template)
            && template.get("status").and_then(Value::as_str) == Some("ok")
            && (state.saved.is_none()
                || sampled > saved_sampled
                || (state.fresh == Some(true)
                    && self.now() < state.fresh_until
                    && template.get("sampledAt") == saved_sampled_value.as_ref()));
        if keep_template {
            return self.with_sign_in(target, template.clone(), &state);
        }
        self.project(target, template, &state, state.fresh != Some(true))
    }
}

impl FailoverCoordinator {
    async fn primary_hosts(&self, source: &PrimarySource) -> Vec<UsageHost> {
        let mut hosts = vec![source.host.clone()];
        if source.selector == "discover" && source.host.ssh_host.is_none() {
            for host in self.deps.hosts().await {
                if host.host == source.host.host
                    && !hosts.iter().any(|seen| seen.key() == host.key())
                {
                    hosts.push(host);
                }
            }
        }
        hosts
    }

    async fn refresh(
        &self,
        target: &UsageFailoverTarget,
        template: &Value,
        state: &mut State,
        primary_already_read: bool,
    ) -> Result<(), ()> {
        state.next_attempt = self.now() + 15_000.0;
        state.fresh = Some(false);
        state.refusal = std::mem::take(&mut state.refusal).with_answer(
            (template.get("status").and_then(Value::as_str) == Some("needs_sign_in"))
                .then(|| "needs_sign_in".into()),
        );
        self.persist(target, state);
        let mut primaries: Vec<(UsageHost, UsageCandidate)> = Vec::new();
        let mut missing_primary = false;
        for source in &target.primary_sources {
            let source_hosts = self.primary_hosts(source).await;
            let mut matched: Option<(UsageHost, UsageCandidate)> = None;
            let mut saw_selected_mismatch = false;
            let mut all_hosts_cleanly_empty = true;
            for host in source_hosts {
                let candidates = self.inventory(target, &host).await;
                self.apply_inventory_sign_in(target, state, &host);
                let selected: Vec<UsageCandidate> = candidates
                    .as_ref()
                    .map(|c| {
                        c.iter()
                            .filter(|item| item.selectors.contains(&source.selector))
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default();
                let unread = self
                    .unread_selectors
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&self.inventory_key(target, &host))
                    .cloned()
                    .unwrap_or_default();
                let selected_unread =
                    candidates.is_some() && selector_unread(&source.selector, &unread);
                let eligible: Vec<UsageCandidate> = selected
                    .iter()
                    .filter(|item| {
                        candidate_matches_target(target, item)
                            && (!selected_unread
                                || Self::reads_configured_source(target, source, state, item))
                    })
                    .cloned()
                    .collect();
                let candidate = eligible
                    .iter()
                    .find(|item| {
                        email_matches(target.expected_email.as_deref(), item.email.as_deref())
                    })
                    .or_else(|| eligible.first())
                    .cloned();
                if let Some(candidate) = candidate {
                    matched = Some((host, candidate));
                    break;
                }
                let host_cleanly_empty = candidates.is_some() && !selected_unread;
                if !selected.is_empty() && host_cleanly_empty {
                    saw_selected_mismatch = true;
                }
                if !host_cleanly_empty {
                    all_hosts_cleanly_empty = false;
                }
            }
            let Some((host, candidate)) = matched else {
                if saw_selected_mismatch {
                    state.identity = target.expected_identity.clone();
                    state.primary = None;
                    state.forget_reading();
                    return Ok(());
                }
                if all_hosts_cleanly_empty {
                    missing_primary = true;
                }
                continue;
            };
            if state
                .identity
                .as_ref()
                .is_none_or(|id| !same_identity(Some(id), Some(&candidate.identity)))
            {
                state.identity = Some(candidate.identity.clone());
                state.forget_reading();
                state.primary = Some(candidate.clone());
            } else if let Some(primary) = &state.primary
                && primary.locator == candidate.locator
                && primary.revision != candidate.revision
                && target.provider == "claude"
                && let Some(saved) = &mut state.saved
            {
                saved.reading = contract::strip_claude_extras(&saved.reading);
            }
            state.primary = Some(candidate.clone());
            if state.refusal.credential.is_some() && state.refusal.revision != candidate.revision {
                state.refusal = std::mem::take(&mut state.refusal).without_credential();
            }
            primaries.push((host, candidate));
            break;
        }
        let mut peer_lists = None;
        let signed_out_peer = if target.provider == "claude"
            && primaries.is_empty()
            && target.expected_identity.is_none()
            && (missing_primary || state.identity.is_none())
            && !state.primary_sign_in.is_empty()
            && let Some(email) = target
                .expected_email
                .as_deref()
                .filter(|email| !email.is_empty())
        {
            let lists = self.peer_lists(target, state).await;
            let mut matching = lists
                .iter()
                .filter_map(|(_, candidates)| candidates.as_ref())
                .flatten()
                .filter(|candidate| {
                    candidate
                        .email
                        .as_deref()
                        .is_some_and(|actual| email_matches(Some(email), Some(actual)))
                        && !Self::uses_primary_selector(target, candidate)
                })
                .map(|candidate| &candidate.identity);
            let identity = matching
                .next()
                .filter(|first| matching.all(|other| same_identity(Some(first), Some(other))))
                .cloned();
            peer_lists = Some(lists);
            identity
        } else {
            None
        };
        if primaries.is_empty() && target.provider == "cursor" && target.expected_identity.is_none()
        {
            let (chosen, conflict, configured_unreadable) =
                self.cursor_session(target, state).await;
            let cached = state.identity.clone();
            let different = chosen.is_some()
                && cached.is_some()
                && !same_identity(cached.as_ref(), chosen.as_ref().map(|c| &c.1.identity));
            if let Some((host, candidate)) = chosen {
                if !(configured_unreadable && different) {
                    if !same_identity(cached.as_ref(), Some(&candidate.identity)) {
                        state.forget_reading();
                    }
                    state.identity = Some(candidate.identity.clone());
                    state.primary = Some(candidate.clone());
                    primaries.push((host, candidate));
                }
            } else if configured_unreadable && cached.is_some() {
            } else if conflict || !configured_unreadable {
                state.identity = None;
                state.primary = None;
                state.forget_reading();
                return Ok(());
            } else if cached.is_none() {
                return Ok(());
            }
        } else if let Some(identity) = signed_out_peer {
            if !same_identity(state.identity.as_ref(), Some(&identity)) {
                state.forget_reading();
            }
            state.identity = Some(identity);
        } else if primaries.is_empty() && missing_primary && target.expected_identity.is_none() {
            state.identity = None;
            state.primary = None;
            state.forget_reading();
            return Ok(());
        }
        let Some(identity) = state.identity.as_ref() else {
            return Ok(());
        };
        let cooldown_key = identity_cooldown_key(&target.ccs_dir, &target.provider, identity);
        if primary_already_read
            && has_usage_value(template)
            && !primaries.is_empty()
            && let Some(reading) = parse_reading(template, self.now())
            && reading.has_usage()
            && email_matches(target.expected_email.as_deref(), reading.email.as_deref())
        {
            let newer = replaces_saved(target, state.saved.as_ref(), &reading);
            if newer {
                let retained = self.retain_extras(
                    target,
                    state,
                    reading,
                    &primaries[0].1,
                    &primaries[0].0.host,
                );
                state.saved = Some(SavedReading {
                    reading: retained,
                    candidate: primaries[0].1.clone(),
                    host: primaries[0].0.host.clone(),
                    source_host_key: windows_claude_source_key(target, &primaries[0].0),
                    fallback: false,
                    claude_desktop: claude_desktop_provenance(
                        target,
                        &primaries[0].0,
                        &primaries[0].1,
                    ),
                });
                state.fresh = Some(template.get("status").and_then(Value::as_str) == Some("ok"));
                if state.fresh == Some(true) {
                    state.fresh_until = self.fresh_until(target, 0.0);
                }
            }
            if template.get("status").and_then(Value::as_str) == Some("ok") {
                state.refusal = Refusal::default();
                if primaries[0].0.platform == "mac" || primaries[0].0.platform == "windows" {
                    state
                        .primary_sign_in
                        .retain(|h| h != &primaries[0].0.platform);
                }
                return Ok(());
            }
        }
        if self.apply_cooldown(target, state, &cooldown_key) {
            return Ok(());
        }
        if primary_already_read {
            let message = template
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("");
            if rate_limit_message(message) {
                let until = self.hold_cooldown_inner(
                    &target.ccs_dir,
                    &cooldown_key,
                    self.now() + 60_000.0,
                    None,
                );
                state.next_attempt = until;
                self.set_cooldown(&target.ccs_dir, &cooldown_key, until, None);
                return Ok(());
            }
        }
        let mut tried: Vec<String> = Vec::new();
        for (host, candidate) in &primaries {
            if !primary_already_read {
                if self
                    .attempt(
                        target,
                        state,
                        host,
                        candidate,
                        false,
                        &mut tried,
                        &cooldown_key,
                        &primaries,
                    )
                    .await
                    == "done"
                {
                    return Ok(());
                }
            } else {
                tried.push(json_text(&json!([host.key(), candidate.locator])));
            }
        }
        let peer_lists = match peer_lists {
            Some(lists) => lists,
            None => self.peer_lists(target, state).await,
        };
        for (host, candidates) in peer_lists {
            for candidate in candidates.unwrap_or_default() {
                if self
                    .attempt(
                        target,
                        state,
                        &host,
                        &candidate,
                        true,
                        &mut tried,
                        &cooldown_key,
                        &primaries,
                    )
                    .await
                    == "done"
                {
                    return Ok(());
                }
            }
        }
        state.next_attempt = self.now() + 30_000.0;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn attempt(
        &self,
        target: &UsageFailoverTarget,
        state: &mut State,
        host: &UsageHost,
        candidate: &UsageCandidate,
        fallback: bool,
        tried: &mut Vec<String>,
        cooldown_key: &str,
        primaries: &[(UsageHost, UsageCandidate)],
    ) -> &'static str {
        if !self.matches_identity(target, state.identity.as_ref(), candidate, &host.host)
            || candidate
                .email
                .as_deref()
                .is_some_and(|email| !email_matches(target.expected_email.as_deref(), Some(email)))
        {
            return "next";
        }
        let peer_key = if same_identity(state.identity.as_ref(), Some(&candidate.identity)) {
            None
        } else {
            Some(identity_cooldown_key(
                &target.ccs_dir,
                &target.provider,
                &candidate.identity,
            ))
        };
        let peer_held = |s: &Self| {
            peer_key
                .as_ref()
                .is_some_and(|k| s.cooldown_state(&target.ccs_dir, k).until > s.now())
        };
        if peer_held(self) {
            return "next";
        }
        let key = json_text(&json!([host.key(), candidate.locator]));
        if tried.contains(&key) {
            return "next";
        }
        tried.push(key);
        if self.apply_cooldown(target, state, cooldown_key) || peer_held(self) {
            return if self.apply_cooldown(target, state, cooldown_key) {
                "done"
            } else {
                "next"
            };
        }
        let mut request = json!({"version":1,"action":"collect","provider":target.provider,"candidate":candidate.value()});
        if let Some(profile) = self.claude_profile(target, host) {
            request["claudeProfile"] = profile;
        }
        if host.ssh_host.is_none() {
            request["ccsDir"] = json!(target.ccs_dir.to_string_lossy());
        }
        let response = self.request(host, &request).await;
        if let Ok(value) = &response
            && response_is_rate_limited(value)
        {
            let now = self.now();
            let retry_after = value.get("retryAfterSeconds").and_then(Value::as_f64);
            let provider_until = now + retry_after.unwrap_or(60.0).clamp(60.0, 86_400.0) * 1000.0;
            let mut until = provider_until;
            let mut streak: Option<u8> = None;
            if target.claude_desktop_cadence {
                let previous = self.cooldown_state(&target.ccs_dir, cooldown_key);
                let s = (previous.claude_429_streak.unwrap_or(0) + 1).min(MAX_CLAUDE_429_STREAK);
                streak = Some(s);
                let floor = (provider_until - now) / 1000.0;
                if let Ok(delay) = failover::claude_delay_ms(&self.key(target), floor, s) {
                    until = now + delay;
                }
                state.refusal =
                    std::mem::take(&mut state.refusal).with_answer(Some("rate_limited".into()));
            }
            state.next_attempt =
                self.hold_cooldown_inner(&target.ccs_dir, cooldown_key, until, streak);
            self.set_cooldown(&target.ccs_dir, cooldown_key, state.next_attempt, streak);
            if let Some(peer) = &peer_key {
                let peer_until = self.hold_cooldown_inner(&target.ccs_dir, peer, until, None);
                self.set_cooldown(&target.ccs_dir, peer, peer_until, None);
            }
        }
        let response = match response {
            Ok(value) => value,
            Err(_) => return "next",
        };
        if response.get("action").and_then(Value::as_str) != Some("collect") {
            return "next";
        }
        let matched_primary = primaries.iter().any(|(h, c)| {
            h.key() == host.key()
                && c.locator == candidate.locator
                && same_identity(Some(&c.identity), Some(&candidate.identity))
        });
        let primary_source = matched_primary
            || target
                .primary_sources
                .iter()
                .any(|s| s.host.key() == host.key() && candidate.selectors.contains(&s.selector));
        let failure_code = response
            .get("failureCode")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if primary_source {
            primary_answer(state, &response, &candidate.revision);
        }
        if target.provider == "claude"
            && primary_source
            && failure_code.as_deref() == Some("needs_sign_in")
            && (host.platform == "mac" || host.platform == "windows")
            && !state.primary_sign_in.contains(&host.platform)
        {
            state.primary_sign_in.push(host.platform.clone());
        }
        if matches!(
            failure_code.as_deref(),
            Some("needs_sign_in")
                | Some("identity_mismatch")
                | Some("account_mismatch")
                | Some("identity_unavailable")
                | Some("source_changed")
                | Some("plan_mismatch")
                | Some("team_mismatch")
        ) && state
            .saved
            .as_ref()
            .is_some_and(|s| s.candidate.locator == candidate.locator && s.host == host.host)
        {
            state.saved = None;
        }
        let blocked = response_is_rate_limited(&response);
        if primary_source
            && matches!(
                failure_code.as_deref(),
                Some("identity_mismatch")
                    | Some("account_mismatch")
                    | Some("source_changed")
                    | Some("plan_mismatch")
                    | Some("team_mismatch")
            )
        {
            state.identity = target.expected_identity.clone();
            state.primary = None;
            state.forget_reading();
            return "done";
        }
        let resp_candidate = response.get("candidate").and_then(parse_candidate);
        let candidate_ok = resp_candidate.as_ref().is_some_and(|c| {
            c.locator == candidate.locator
                && c.revision == candidate.revision
                && same_identity(Some(&candidate.identity), Some(&c.identity))
        });
        if !candidate_ok {
            return if blocked { "done" } else { "next" };
        }
        if !self.matches_identity(target, state.identity.as_ref(), candidate, &host.host) {
            return "next";
        }
        let observed_plan = response
            .get("observedPlan")
            .and_then(|v| safe_usage_text(v, 160));
        let observed_plan_at = response
            .get("observedPlanAt")
            .and_then(|v| usage_timestamp(v, self.now()));
        if tracks_verified_plan(target)
            && let (Some(plan), Some(at)) = (&observed_plan, &observed_plan_at)
        {
            let bound = parse_zero(state.observed_plan_at.as_deref()).max(parse_zero(
                state
                    .saved
                    .as_ref()
                    .and_then(|s| s.reading.sampled_at.as_deref()),
            ));
            if parse_opt(Some(at)) >= bound {
                state.observed_plan = Some(plan.clone());
                state.observed_plan_at = Some(at.clone());
                state.observed_plan_peer =
                    if same_identity(state.identity.as_ref(), Some(&candidate.identity)) {
                        None
                    } else {
                        Some(contract::MuseUsagePeer {
                            host: host.host.clone(),
                            identity: candidate.identity.clone(),
                        })
                    };
                if state
                    .saved
                    .as_ref()
                    .is_some_and(|s| s.reading.plan.as_deref() != Some(plan))
                {
                    state.saved = None;
                }
            }
        }
        let reading = response
            .get("sample")
            .and_then(|s| parse_reading(s, self.now()));
        let Some(reading) = reading else {
            return if blocked { "done" } else { "next" };
        };
        if !reading.has_usage()
            || !email_matches(target.expected_email.as_deref(), reading.email.as_deref())
        {
            return if blocked { "done" } else { "next" };
        }
        if tracks_verified_plan(target) {
            let sampled = parse_zero(reading.sampled_at.as_deref());
            let known_plan_at = parse_zero(state.observed_plan_at.as_deref());
            if reading.status == "ok"
                && sampled >= known_plan_at
                && sampled
                    >= parse_zero(
                        state
                            .saved
                            .as_ref()
                            .and_then(|s| s.reading.sampled_at.as_deref()),
                    )
            {
                state.observed_plan = reading.plan.clone();
                state.observed_plan_at = reading.sampled_at.clone();
                state.observed_plan_peer =
                    if same_identity(state.identity.as_ref(), Some(&candidate.identity)) {
                        None
                    } else {
                        Some(contract::MuseUsagePeer {
                            host: host.host.clone(),
                            identity: candidate.identity.clone(),
                        })
                    };
            } else if state.observed_plan.is_some() && reading.plan != state.observed_plan {
                return if blocked { "done" } else { "next" };
            }
        }
        if target.provider == "claude"
            && primary_source
            && reading.status == "ok"
            && (host.platform == "mac" || host.platform == "windows")
        {
            state.primary_sign_in.retain(|h| h != &host.platform);
        }
        let newer = replaces_saved(target, state.saved.as_ref(), &reading);
        if newer {
            let retained =
                self.retain_extras(target, state, reading.clone(), candidate, &host.host);
            state.saved = Some(SavedReading {
                reading: retained,
                candidate: candidate.clone(),
                host: host.host.clone(),
                source_host_key: windows_claude_source_key(target, host),
                fallback,
                claude_desktop: claude_desktop_provenance(target, host, candidate),
            });
            state.fresh = Some(reading.status == "ok");
            if state.fresh == Some(true) {
                let refresh_after = if failure_code.is_none() {
                    response
                        .get("refreshAfterSeconds")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0)
                } else {
                    0.0
                };
                state.fresh_until = self.fresh_until(target, refresh_after);
            }
        }
        if blocked {
            return "done";
        }
        if target.claude_desktop_cadence && reading.status == "ok" && failure_code.is_none() {
            let now = self.now();
            let cooldown = self.cooldown_state(&target.ccs_dir, cooldown_key);
            let streak = cooldown.step_down_streak();
            let floor = read_refresh_seconds(&target.ccs_dir).max(
                response
                    .get("refreshAfterSeconds")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0),
            );
            if let Ok(delay) = failover::claude_delay_ms(&self.key(target), floor, streak) {
                state.next_attempt = now + delay;
            }
            if cooldown.claude_429_streak.is_some_and(|n| n > 0) {
                let requested = if streak > 0 { state.next_attempt } else { now };
                let until = self.hold_cooldown_inner(
                    &target.ccs_dir,
                    cooldown_key,
                    requested,
                    Some(streak),
                );
                self.set_cooldown(&target.ccs_dir, cooldown_key, until, Some(streak));
            }
            if state.fresh == Some(true) {
                state.fresh_until = if cooldown.claude_429_streak.is_some_and(|n| n > 0) {
                    state
                        .next_attempt
                        .min(now + read_refresh_seconds(&target.ccs_dir) * 1000.0)
                } else {
                    state.next_attempt
                };
            }
            return "done";
        }
        if failure_code.is_none()
            && let Some(refresh_after) = response.get("refreshAfterSeconds").and_then(Value::as_f64)
            && refresh_after > 0.0
        {
            state.next_attempt = state
                .next_attempt
                .max(self.now() + refresh_after.min(86_400.0) * 1000.0);
            return "done";
        }
        if reading.status == "ok" {
            "done"
        } else {
            "next"
        }
    }
}

fn is_credential_word(word: &str) -> bool {
    aac_core::usage_words::refusal_sentence(word).is_some()
}

fn rate_limit_message(message: &str) -> bool {
    let lower = message.to_lowercase();
    if lower.contains("too many requests") {
        return true;
    }
    let bytes = lower.as_bytes();
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    for i in 0..lower.len() {
        if lower[i..].starts_with("rate") {
            let after = &lower[i + 4..];
            if after.starts_with("limit") {
                return true;
            }
            if let Some(&c) = after.as_bytes().first()
                && c != b'\n'
                && after[1..].starts_with("limit")
            {
                return true;
            }
        }
        if lower[i..].starts_with("429") {
            let before_ok = i == 0 || !word(bytes[i - 1]);
            let after = i + 3;
            let after_ok = after >= bytes.len() || !word(bytes[after]);
            if before_ok && after_ok {
                return true;
            }
        }
    }
    false
}

impl FailoverCoordinator {
    fn project(
        &self,
        target: &UsageFailoverTarget,
        template: &Value,
        state: &State,
        cached: bool,
    ) -> Value {
        let mut state = state.clone();
        self.validate_saved(target, &mut state);
        let mut template = template.clone();
        let identity_unbound =
            template.get("statusReason").and_then(Value::as_str) == Some("identity_unbound");
        let Some(saved) = state.saved.clone() else {
            if target.provider == "cursor"
                && state.observed_plan.is_some()
                && state.identity.is_some()
                && !identity_unbound
            {
                template["plan"] = json!(state.observed_plan);
            }
            return self.with_sign_in(target, template, &state);
        };
        if identity_unbound {
            return self.with_sign_in(target, template, &state);
        }
        let reading = &saved.reading;
        if !email_matches(target.expected_email.as_deref(), reading.email.as_deref()) {
            return self.with_sign_in(target, template, &state);
        }
        let now = self.now();
        let refresh_due = state.fresh == Some(true) && now >= state.fresh_until;
        let held =
            state.refusal.answer.as_deref() == Some("rate_limited") && state.next_attempt > now;
        let stale = cached || reading.status == "cached" || refresh_due;
        let native_muse_peer = target.provider == "muse"
            && !same_identity(state.identity.as_ref(), Some(&saved.candidate.identity));
        let mut result = template.clone();
        if template.get("email").is_none() || template.get("email") == Some(&Value::Null) {
            result["email"] = json!(reading.email);
        }
        if target.provider == "antigravity" {
            result.as_object_mut().map(|m| m.remove("plan"));
        } else {
            result["plan"] = json!(reading.plan);
        }
        match &reading.plan_class {
            Some(class) => result["planClass"] = json!(class),
            None => {
                result.as_object_mut().map(|m| m.remove("planClass"));
            }
        }
        match &reading.reset_ineligible_reason {
            Some(reason) => result["resetIneligibleReason"] = json!(reason),
            None => {
                result
                    .as_object_mut()
                    .map(|m| m.remove("resetIneligibleReason"));
            }
        }
        result["sampledAt"] = json!(reading.sampled_at);
        result["fetchedAt"] = json!(reading.fetched_at);
        result["windows"] = Value::Array(reading.windows.clone());
        result.as_object_mut().map(|m| m.remove("antigravityPlan"));
        result["status"] = json!(if stale { "cached" } else { "ok" });
        if target.provider == "cursor" && reading.omp_cursor_login {
            result["loginLocation"] = json!("omp");
        } else if let Some(account) = result.as_object_mut() {
            account.remove("loginLocation");
        }
        result["source"] = json!(format!(
            "Verified {}quota on {}{}",
            if native_muse_peer {
                "native subscription "
            } else {
                ""
            },
            host_label(&saved.host),
            if saved.fallback { " (fallback)" } else { "" }
        ));
        if stale {
            let reason = if refresh_due {
                if held {
                    "rate_limited"
                } else {
                    "refresh_pending"
                }
            } else if state.fresh.is_none() {
                "outcome_unknown"
            } else if state.refusal.answer.as_deref() == Some("rate_limited") {
                "rate_limited"
            } else {
                "read_failed"
            };
            result["cacheReason"] = json!(reason);
            let message = if refresh_due {
                if held {
                    "Usage refresh is rate limited; showing the last successful reading."
                } else {
                    "The next usage read is pending; showing the last successful reading."
                }
            } else if state.fresh.is_none() {
                "The previous usage read outcome was not recorded; showing the saved reading."
            } else if state.refusal.answer.as_deref() == Some("rate_limited") {
                "Usage refresh is rate limited; showing the last successful reading."
            } else {
                "The usage read failed or was skipped; showing the last successful reading."
            };
            result["message"] = json!(message);
        } else {
            result.as_object_mut().map(|m| m.remove("cacheReason"));
            result["message"] = Value::Null;
        }
        if template.get("status").and_then(Value::as_str) == Some("needs_sign_in") {
            result["status"] = json!("needs_sign_in");
            result["message"] = template.get("message").cloned().unwrap_or(Value::Null);
            if stale {
                let windows: Vec<Value> = reading
                    .windows
                    .iter()
                    .map(|w| {
                        let mut w = w.clone();
                        w["status"] = json!("cached");
                        if (w.get("sampledAt").is_none()
                            || w.get("sampledAt") == Some(&Value::Null))
                            && let Some(sampled) = &reading.sampled_at
                        {
                            w["sampledAt"] = json!(sampled);
                        }
                        w
                    })
                    .collect();
                result["windows"] = Value::Array(windows);
            }
        }
        if template.get("provider").and_then(Value::as_str) != Some("claude") {
            result["platform"] = json!(helper_platform(&saved.host));
        }
        if saved.host != result.get("platform").and_then(Value::as_str).unwrap_or("") {
            result["host"] = json!(saved.host);
        } else {
            result.as_object_mut().map(|m| m.remove("host"));
        }
        if target.provider == "claude"
            && let Some(claude) = &saved.claude_desktop
        {
            result["claudeDesktop"] = json!({"host": claude.host, "profiles": claude.profiles});
        } else {
            result.as_object_mut().map(|m| m.remove("claudeDesktop"));
        }
        self.with_sign_in(target, result, &state)
    }

    fn with_sign_in(&self, target: &UsageFailoverTarget, account: Value, state: &State) -> Value {
        let mut account = account;
        let code = state.refusal.answer.clone();
        let refused = state.refusal.credential.as_ref();
        let words = aac_core::usage_words::row_words(
            code.as_deref(),
            refused.map(|refused| refused.word.as_str()),
            refused.is_some_and(|refused| refused.expired),
        );
        let requires_sign_in = words.is_some_and(|words| words.needs_sign_in);
        let subscription_ended = code.as_deref() == Some("inactive_subscription");
        if let Some(words) = words {
            let (message, badge) = (words.sentence, words.badge);
            let status = account
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let provider = account
                .get("provider")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let supersedes_reading =
                (requires_sign_in && provider != "claude") || subscription_ended;
            if status != "needs_sign_in" && (!has_usage_value(&account) || supersedes_reading) {
                account["status"] = json!(if requires_sign_in {
                    "needs_sign_in"
                } else {
                    "unavailable"
                });
                account["message"] = json!(message);
                if let Some(badge) = badge {
                    account["badge"] = json!(badge);
                }
                if status == "cached" {
                    let sampled = account.get("sampledAt").cloned().unwrap_or(Value::Null);
                    let windows: Vec<Value> = account
                        .get("windows")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default()
                        .iter()
                        .map(|w| {
                            let mut w = w.clone();
                            w["status"] = json!("cached");
                            if (w.get("sampledAt").is_none()
                                || w.get("sampledAt") == Some(&Value::Null))
                                && !sampled.is_null()
                            {
                                w["sampledAt"] = sampled.clone();
                            }
                            w
                        })
                        .collect();
                    account["windows"] = Value::Array(windows);
                }
            }
        }
        if account.get("provider").and_then(Value::as_str) != Some("claude") {
            return account;
        }
        let signed_out: Vec<_> = ["mac", "windows"]
            .into_iter()
            .filter(|host| {
                state.primary_sign_in.iter().any(|held| held == host)
                    || account["signInNeeded"]
                        .as_array()
                        .is_some_and(|list| list.iter().any(|held| held == host))
            })
            .collect();
        let reading = UsageReading {
            status: account
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            email: None,
            plan: None,
            plan_class: None,
            sampled_at: account
                .get("sampledAt")
                .and_then(Value::as_str)
                .map(str::to_owned),
            fetched_at: account
                .get("fetchedAt")
                .and_then(Value::as_str)
                .map(str::to_owned),
            windows: account
                .get("windows")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            optional_extras_context: None,
            optional_extras: None,
            reset_ineligible_reason: None,
            omp_cursor_login: false,
        };
        let projected = contract::project_claude_extras(&reading, self.now());
        account["windows"] = Value::Array(projected.windows);
        if let Some(fields) = account.as_object_mut() {
            fields.remove("signInNeeded");
            fields.remove("claudeDesktopSignedOut");
            if !signed_out.is_empty() {
                let field = if Self::other_claude_login_works(target, state) {
                    "claudeDesktopSignedOut"
                } else {
                    "signInNeeded"
                };
                fields.insert(field.into(), json!(signed_out));
            }
        }
        account
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aac_agent::failover_additional::{
        AdditionalEnv, CollectionError, PlanHttpBody, PlanTransport, collect_with, inventory_with,
    };
    use aac_files::registry;
    use aac_test_support::tempfile;
    use std::collections::BTreeMap;
    use std::io::{Read as _, Write as _};

    #[test]
    fn unread_claude_instances_leave_default_outside_the_legacy_wildcard() {
        let mut gaps = vec!["claude-profile:*".to_owned()];
        assert!(selector_unread("claude-profile:default", &gaps));
        gaps.push("claude-code-instances:*".to_owned());
        assert!(!selector_unread("claude-profile:default", &gaps));
        assert!(selector_unread("claude-profile:work", &gaps));
        assert!(!selector_unread("claude-desktop-profile:work", &gaps));
        gaps.push("claude-profile:default".to_owned());
        assert!(selector_unread("claude-profile:default", &gaps));
    }

    struct NoReads;

    impl FailoverDeps for NoReads {
        fn transport<'a>(
            &'a self,
            _host: &'a UsageHost,
            _request: &'a Value,
        ) -> Pin<Box<dyn Future<Output = Result<Value, ()>> + Send + 'a>> {
            Box::pin(async { unreachable!("the peek must not read a computer") })
        }
        fn hosts<'a>(&'a self) -> Pin<Box<dyn Future<Output = Vec<UsageHost>> + Send + 'a>> {
            Box::pin(async { unreachable!("the peek must not list computers") })
        }
        fn now(&self) -> f64 {
            1_791_979_200_000.0
        }
    }

    struct Hangs;

    impl FailoverDeps for Hangs {
        fn transport<'a>(
            &'a self,
            _host: &'a UsageHost,
            _request: &'a Value,
        ) -> Pin<Box<dyn Future<Output = Result<Value, ()>> + Send + 'a>> {
            Box::pin(std::future::pending())
        }
        fn hosts<'a>(&'a self) -> Pin<Box<dyn Future<Output = Vec<UsageHost>> + Send + 'a>> {
            Box::pin(async { Vec::new() })
        }
        fn now(&self) -> f64 {
            1_791_979_200_000.0
        }
        fn request_deadline_ms(&self, _action: &str) -> Option<f64> {
            Some(20.0)
        }
    }

    #[tokio::test(start_paused = true)]
    async fn coordinator_slots_are_three_and_a_slot_wait_ends_at_the_request_deadline() {
        let coordinator = Arc::new(FailoverCoordinator::new(
            Arc::new(Hangs),
            collection_owners(),
        ));
        let host = UsageHost {
            host: "ubuntu".to_owned(),
            platform: "ubuntu".to_owned(),
            ssh_host: None,
        };
        let request = json!({"version":1,"action":"inventory","provider":"codex"});
        let mut holders = Vec::new();
        for _ in 0..COORDINATOR_SLOTS {
            let coordinator = coordinator.clone();
            let (host, request) = (host.clone(), request.clone());
            holders.push(tokio::spawn(async move {
                coordinator.request(&host, &request).await
            }));
        }
        tokio::task::yield_now().await;
        assert_eq!(COORDINATOR_SLOTS, 3);
        assert_eq!(
            coordinator.slots.available_permits(),
            0,
            "three reads in flight at once"
        );
        let waiter = tokio::spawn({
            let coordinator = coordinator.clone();
            let (host, request) = (host.clone(), request.clone());
            async move { coordinator.request(&host, &request).await }
        });
        tokio::time::advance(std::time::Duration::from_millis(30)).await;
        assert!(
            waiter.await.expect("join").is_err(),
            "the slot wait ends at the deadline"
        );
        for holder in holders {
            holder.abort();
        }
    }

    fn collection_owners() -> Owners {
        let rows = registry::rows().expect("registry");
        let mut files = BTreeMap::new();
        for row in rows {
            let owner = if row.moves_with.as_deref() == Some("collection") {
                "rust-service"
            } else {
                row.owner.word()
            };
            files.insert(row.id.clone(), owner.to_owned());
        }
        Owners::from_boot(rows, &files).expect("owners")
    }

    fn peek_target(ccs_dir: PathBuf) -> UsageFailoverTarget {
        UsageFailoverTarget {
            account_id: "opencode-go:acct:2e034ec2".to_owned(),
            provider: "opencode-go".to_owned(),
            ccs_dir,
            binding: "fixture".to_owned(),
            primary_sources: vec![PrimarySource {
                host: UsageHost {
                    host: "ubuntu".to_owned(),
                    platform: "ubuntu".to_owned(),
                    ssh_host: None,
                },
                selector: "aac-key:2e034ec2".to_owned(),
                claude_profile: None,
            }],
            claude_desktop_cadence: false,
            expected_email: None,
            expected_identity: None,
        }
    }

    fn saved_state() -> State {
        let now = 1_791_979_200_000.0;
        let at = aac_num::ecma::to_iso_string(now as i64).expect("iso time");
        let candidate = parse_candidate(&json!({
            "locator":"1".repeat(64), "selectors":["aac-key:2e034ec2"], "revision":"2".repeat(64),
            "identity":{"kind":"opencode-go-key","key":"a".repeat(64)}
        }))
        .expect("candidate");
        let reading = parse_reading(
            &json!({
                "status":"ok", "sampledAt":at, "fetchedAt":at,
                "windows":[{"key":"weekly","label":"Weekly","usedPercent":16}]
            }),
            now,
        )
        .expect("reading");
        State {
            identity: Some(candidate.identity.clone()),
            saved: Some(SavedReading {
                reading,
                host: "ubuntu".to_owned(),
                source_host_key: None,
                candidate,
                fallback: false,
                claude_desktop: None,
            }),
            ..Default::default()
        }
    }

    #[test]
    fn reading_identity_peek_creates_no_state() {
        let dir = tempfile::tempdir().expect("account root");
        let target = peek_target(dir.path().to_owned());
        let owners = collection_owners();
        let writer = FailoverCoordinator::new(Arc::new(NoReads), owners.clone());
        let mut state = saved_state();
        writer.persist(&target, &mut state);
        let mut other = target.clone();
        other.expected_identity = Some(UsageIdentity {
            kind: "opencode-go-key".to_owned(),
            key: "b".repeat(64),
        });
        writer.persist(&other, &mut state);

        let peeker = FailoverCoordinator::new(Arc::new(NoReads), owners);
        let saved_identity = state.saved.expect("saved reading").candidate.identity;
        assert_eq!(peeker.reading_identity(&target), Some(saved_identity));
        assert!(
            peeker
                .states
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty()
        );
        assert_eq!(peeker.reading_identity(&other), None);
        assert!(
            peeker
                .states
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty()
        );
    }

    #[test]
    fn cursor_usage_keeps_the_omp_location_after_reloading_the_reading() {
        let dir = tempfile::tempdir().expect("account root");
        let mut target = peek_target(dir.path().to_owned());
        target.account_id = "cursor:fixture".into();
        target.provider = "cursor".into();
        target.primary_sources[0].selector = "discover".into();
        let owners = collection_owners();
        let writer = FailoverCoordinator::new(Arc::new(NoReads), owners.clone());
        let candidate = parse_candidate(&json!({
            "locator":"1".repeat(64), "selectors":["discover"], "revision":"2".repeat(64),
            "identity":{"kind":"cursor-subject","key":"a".repeat(64)}
        }))
        .expect("Cursor candidate");
        let template = json!({
            "id":target.account_id, "provider":"cursor", "platform":"ubuntu", "loginLocation":"omp",
        });
        for (location, expected) in [(json!("omp"), json!("omp")), (Value::Null, Value::Null)] {
            let mut state = saved_state();
            state.identity = Some(candidate.identity.clone());
            let saved = state.saved.as_mut().expect("saved reading");
            saved.candidate = candidate.clone();
            let mut sample = saved.reading.value();
            sample["loginLocation"] = location;
            saved.reading = parse_reading(&sample, writer.now()).expect("Cursor sample");
            writer.persist(&target, &mut state);

            let reader = FailoverCoordinator::new(Arc::new(NoReads), owners.clone());
            let row = reader.peek(&target, &template);
            assert_eq!(row["loginLocation"], expected);
            assert_eq!(row["windows"][0]["usedPercent"], 16.0);
            assert_eq!(row["source"], "Verified quota on Ubuntu");
        }
    }

    #[tokio::test]
    async fn unraid_discover_reads_vm_over_ssh_and_enforces_primary_and_safety_rules() {
        #[derive(Default)]
        struct Fixture {
            now: f64,
            hosts: Vec<UsageHost>,
            inventories: HashMap<(String, Option<String>), Result<Value, ()>>,
            collects: HashMap<(String, Option<String>), Result<Value, ()>>,
            inventory_calls: Vec<(String, Option<String>)>,
            collect_calls: Vec<(String, Option<String>)>,
        }
        struct Deps(Arc<Mutex<Fixture>>);
        impl FailoverDeps for Deps {
            fn transport<'a>(
                &'a self,
                host: &'a UsageHost,
                request: &'a Value,
            ) -> Pin<Box<dyn Future<Output = Result<Value, ()>> + Send + 'a>> {
                let state = Arc::clone(&self.0);
                let host = host.clone();
                let request = request.clone();
                Box::pin(async move {
                    let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
                    let provider = request["provider"].as_str().unwrap_or("").to_owned();
                    if request["action"] == "inventory" {
                        s.inventory_calls
                            .push((provider.clone(), host.ssh_host.clone()));
                        return s
                            .inventories
                            .get(&(provider, host.ssh_host.clone()))
                            .cloned()
                            .unwrap_or_else(|| {
                                Ok(json!({"version":1,"action":"inventory","candidates":[]}))
                            });
                    }
                    s.collect_calls
                        .push((provider.clone(), host.ssh_host.clone()));
                    match s.collects.get(&(provider, host.ssh_host.clone())).cloned() {
                        Some(Ok(mut reply)) => {
                            if reply.get("candidate").is_none() {
                                reply["candidate"] = request["candidate"].clone();
                            }
                            Ok(reply)
                        }
                        Some(Err(())) => Err(()),
                        None => Ok(json!({
                            "version":1,"action":"collect","candidate":request["candidate"],
                            "sample":Value::Null,"failureCode":"unavailable"
                        })),
                    }
                })
            }
            fn hosts<'a>(&'a self) -> Pin<Box<dyn Future<Output = Vec<UsageHost>> + Send + 'a>> {
                let state = Arc::clone(&self.0);
                Box::pin(async move {
                    state
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .hosts
                        .clone()
                })
            }
            fn now(&self) -> f64 {
                self.0.lock().unwrap_or_else(|e| e.into_inner()).now
            }
        }

        let cand = |locator: &str, selector: &str, kind: &str, key: &str| {
            json!({
                "locator": locator.repeat(64),
                "selectors": [selector],
                "revision": "2".repeat(64),
                "identity": {"kind": kind, "key": key.repeat(64)},
                "email": null,
                "plan": null
            })
        };
        let ok_collect = |at: &str, used: f64| {
            json!({
                "version": 1,
                "action": "collect",
                "failureCode": null,
                "sample": {
                    "status": "ok",
                    "sampledAt": at,
                    "fetchedAt": at,
                    "windows": [{"key": "five_hour", "label": "5-hour", "usedPercent": used}]
                }
            })
        };

        let dir = tempfile::tempdir().expect("account root");
        let start = 1_795_900_000_000_i64;
        let state = Arc::new(Mutex::new(Fixture {
            now: start as f64,
            hosts: vec![
                UsageHost {
                    host: "ubuntu".into(),
                    platform: "ubuntu".into(),
                    ssh_host: Some("ubuntu".into()),
                },
                UsageHost {
                    host: "mac".into(),
                    platform: "mac".into(),
                    ssh_host: Some("mac".into()),
                },
            ],
            ..Default::default()
        }));
        let coordinator =
            FailoverCoordinator::new(Arc::new(Deps(state.clone())), collection_owners());
        let zai_target = UsageFailoverTarget {
            account_id: "zai:usage".into(),
            provider: "zai".into(),
            ccs_dir: dir.path().to_owned(),
            binding: r#"["zai:usage","zai","ubuntu",null,{"kind":"discover"}]"#.into(),
            primary_sources: vec![PrimarySource {
                host: UsageHost {
                    host: "ubuntu".into(),
                    platform: "ubuntu".into(),
                    ssh_host: None,
                },
                selector: "discover".into(),
                claude_profile: None,
            }],
            claude_desktop_cadence: false,
            expected_email: None,
            expected_identity: None,
        };
        let zai_template = json!({
            "id": "zai:usage", "provider": "zai", "platform": "ubuntu",
            "status": "unavailable", "email": null, "windows": []
        });
        let zai_id = UsageIdentity {
            kind: "zai-credential".into(),
            key: "a".repeat(64),
        };

        {
            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
            let at = aac_num::ecma::to_iso_string(start).expect("iso");
            s.inventories.insert(
                ("zai".into(), None),
                Ok(json!({"version":1,"action":"inventory","candidates":[]})),
            );
            s.inventories.insert(
                ("zai".into(), Some("ubuntu".into())),
                Ok(json!({
                    "version":1,"action":"inventory",
                    "candidates":[cand("1", "discover", "zai-credential", "a")]
                })),
            );
            s.collects.insert(
                ("zai".into(), Some("ubuntu".into())),
                Ok(ok_collect(&at, 24.0)),
            );
        }
        let row = coordinator.collect(&zai_target, &zai_template).await;
        assert_eq!(row["status"], "ok", "{row}");
        assert_eq!(row["source"], "Verified quota on Ubuntu");
        assert_eq!(row["windows"][0]["usedPercent"], 24.0);
        assert_eq!(
            coordinator.reading_identity(&zai_target),
            Some(zai_id.clone())
        );
        assert_eq!(
            state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .collect_calls,
            [("zai".to_owned(), Some("ubuntu".to_owned()))]
        );

        {
            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
            s.now += 120_000.0;
            s.collect_calls.clear();
            s.collects.insert(
                ("zai".into(), Some("ubuntu".into())),
                Ok(json!({
                    "version":1,"action":"collect","sample":Value::Null,
                    "failureCode":"needs_sign_in"
                })),
            );
        }
        let row = coordinator.collect(&zai_target, &zai_template).await;
        assert_eq!(row["status"], "needs_sign_in", "{row}");

        {
            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
            s.now += 120_000.0;
            let at = aac_num::ecma::to_iso_string(s.now as i64).expect("iso");
            s.collects.insert(
                ("zai".into(), Some("ubuntu".into())),
                Ok(ok_collect(&at, 31.0)),
            );
        }
        let row = coordinator.collect(&zai_target, &zai_template).await;
        assert_eq!(row["status"], "ok", "{row}");
        {
            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
            s.now += 120_000.0;
            s.inventories
                .insert(("zai".into(), Some("ubuntu".into())), Err(()));
        }
        let row = coordinator.collect(&zai_target, &zai_template).await;
        assert_eq!(
            row["status"], "cached",
            "unreachable VM must keep cached reading: {row}"
        );
        assert_eq!(row["windows"][0]["usedPercent"], 31.0);
        assert_eq!(
            coordinator.reading_identity(&zai_target),
            Some(zai_id.clone())
        );

        {
            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
            s.now += 120_000.0;
            s.inventories.insert(
                ("zai".into(), Some("ubuntu".into())),
                Ok(json!({
                    "version":1,"action":"inventory","candidates":[],
                    "incompleteSelectors":["discover"]
                })),
            );
        }
        let row = coordinator.collect(&zai_target, &zai_template).await;
        assert_eq!(
            row["status"], "cached",
            "incomplete VM store must keep cached reading: {row}"
        );
        assert_eq!(coordinator.reading_identity(&zai_target), Some(zai_id));

        {
            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
            s.now += 120_000.0;
            s.inventories.insert(
                ("zai".into(), Some("ubuntu".into())),
                Ok(json!({"version":1,"action":"inventory","candidates":[]})),
            );
        }
        let row = coordinator.collect(&zai_target, &zai_template).await;
        assert_eq!(
            row["status"], "unavailable",
            "removed key must clear stale reading: {row}"
        );
        assert_eq!(coordinator.reading_identity(&zai_target), None);

        {
            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
            s.now += 120_000.0;
            let at = aac_num::ecma::to_iso_string(s.now as i64).expect("iso");
            s.collect_calls.clear();
            s.inventories.insert(
                ("zai".into(), None),
                Ok(json!({
                    "version":1,"action":"inventory",
                    "candidates":[cand("4", "discover", "zai-credential", "b")]
                })),
            );
            s.inventories.insert(
                ("zai".into(), Some("ubuntu".into())),
                Ok(json!({
                    "version":1,"action":"inventory",
                    "candidates":[cand("1", "discover", "zai-credential", "a")]
                })),
            );
            s.collects
                .insert(("zai".into(), None), Ok(ok_collect(&at, 12.0)));
        }
        let row = coordinator.collect(&zai_target, &zai_template).await;
        assert_eq!(row["status"], "ok", "{row}");
        assert_eq!(row["windows"][0]["usedPercent"], 12.0);
        assert_eq!(
            state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .collect_calls,
            [("zai".to_owned(), None)]
        );

        let key_target = UsageFailoverTarget {
            account_id: "zai:acct:0123abcd".into(),
            provider: "zai".into(),
            ccs_dir: dir.path().to_owned(),
            binding:
                r#"["zai:acct:0123abcd","zai","ubuntu",null,{"kind":"aac-key","keyId":"0123abcd"}]"#
                    .into(),
            primary_sources: vec![PrimarySource {
                host: UsageHost {
                    host: "ubuntu".into(),
                    platform: "ubuntu".into(),
                    ssh_host: None,
                },
                selector: "aac-key:0123abcd".into(),
                claude_profile: None,
            }],
            claude_desktop_cadence: false,
            expected_email: None,
            expected_identity: None,
        };
        let key_template = json!({
            "id": "zai:acct:0123abcd", "provider": "zai", "platform": "ubuntu",
            "status": "unavailable", "email": null, "windows": []
        });
        {
            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
            s.now += 120_000.0;
            let at = aac_num::ecma::to_iso_string(s.now as i64).expect("iso");
            s.collect_calls.clear();
            s.inventories.insert(
                ("zai".into(), None),
                Ok(json!({"version":1,"action":"inventory","candidates":[]})),
            );
            s.inventories.insert(
                ("zai".into(), Some("ubuntu".into())),
                Ok(json!({
                    "version":1,"action":"inventory",
                    "candidates":[cand("5", "aac-key:0123abcd", "zai-credential", "c")]
                })),
            );
            s.collects.insert(
                ("zai".into(), Some("ubuntu".into())),
                Ok(ok_collect(&at, 88.0)),
            );
        }
        let row = coordinator.collect(&key_target, &key_template).await;
        assert_eq!(
            row["status"], "unavailable",
            "aac-key must never fall back to VM: {row}"
        );
        assert!(
            state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .collect_calls
                .is_empty()
        );

        let kimi_mac_target = UsageFailoverTarget {
            account_id: "kimi-code:usage".into(),
            provider: "kimi-code".into(),
            ccs_dir: dir.path().to_owned(),
            binding: r#"["kimi-code:usage","kimi-code","mac","fixture-mac",{"kind":"discover"}]"#
                .into(),
            primary_sources: vec![PrimarySource {
                host: UsageHost {
                    host: "mac".into(),
                    platform: "mac".into(),
                    ssh_host: Some("fixture-mac".into()),
                },
                selector: "discover".into(),
                claude_profile: None,
            }],
            claude_desktop_cadence: false,
            expected_email: None,
            expected_identity: None,
        };
        let kimi_template = json!({
            "id": "kimi-code:usage", "provider": "kimi-code", "platform": "mac",
            "status": "unavailable", "email": null, "windows": []
        });
        {
            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
            s.now += 120_000.0;
            let at = aac_num::ecma::to_iso_string(s.now as i64).expect("iso");
            s.inventory_calls.clear();
            s.collect_calls.clear();
            s.inventories.insert(
                ("kimi-code".into(), Some("fixture-mac".into())),
                Ok(json!({
                    "version":1,"action":"inventory",
                    "candidates":[cand("6", "discover", "kimi-code-credential", "d")]
                })),
            );
            s.collects.insert(
                ("kimi-code".into(), Some("fixture-mac".into())),
                Ok(ok_collect(&at, 41.0)),
            );
        }
        let row = coordinator.collect(&kimi_mac_target, &kimi_template).await;
        assert_eq!(row["status"], "ok", "{row}");
        assert_eq!(
            state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .inventory_calls,
            [("kimi-code".to_owned(), Some("fixture-mac".to_owned()))]
        );
    }

    #[tokio::test]
    async fn a_login_agy_holds_alone_fills_the_row_its_source_gets() {
        #[derive(Default)]
        struct Fixture {
            now: f64,
            inventories: HashMap<String, Value>,
            collects: HashMap<String, Value>,
        }
        struct Deps(Arc<Mutex<Fixture>>);
        impl FailoverDeps for Deps {
            fn transport<'a>(
                &'a self,
                _host: &'a UsageHost,
                request: &'a Value,
            ) -> Pin<Box<dyn Future<Output = Result<Value, ()>> + Send + 'a>> {
                let state = Arc::clone(&self.0);
                let request = request.clone();
                Box::pin(async move {
                    let s = state.lock().unwrap_or_else(|e| e.into_inner());
                    let provider = request["provider"].as_str().unwrap_or("").to_owned();
                    let mut reply = if request["action"] == "inventory" {
                        s.inventories.get(&provider).cloned()
                    } else {
                        s.collects.get(&provider).cloned()
                    };
                    let reply = reply.get_or_insert_with(
                        || json!({"version":1,"action":"inventory","candidates":[]}),
                    );
                    if request["action"] == "collect" && reply.get("candidate").is_none() {
                        reply["candidate"] = request["candidate"].clone();
                    }
                    Ok(reply.clone())
                })
            }
            fn hosts<'a>(&'a self) -> Pin<Box<dyn Future<Output = Vec<UsageHost>> + Send + 'a>> {
                Box::pin(async { Vec::new() })
            }
            fn now(&self) -> f64 {
                self.0.lock().unwrap_or_else(|e| e.into_inner()).now
            }
        }

        let dir = tempfile::tempdir().expect("account root");
        let start = 1_796_220_000_000_i64;
        let at = aac_num::ecma::to_iso_string(start).expect("iso");
        let state = Arc::new(Mutex::new(Fixture {
            now: start as f64,
            inventories: HashMap::from([(
                "antigravity".to_owned(),
                json!({"version":1,"action":"inventory","candidates":[{
                    "locator": "1".repeat(64),
                    "selectors": ["discover"],
                    "revision": "2".repeat(64),
                    "identity": {"kind": "antigravity-subject", "key": "a".repeat(64)},
                    "email": "person@example.test"
                }]}),
            )]),
            collects: HashMap::from([(
                "antigravity".to_owned(),
                json!({"version":1,"action":"collect","sample":{
                    "status": "ok", "email": "person@example.test",
                    "sampledAt": at, "fetchedAt": at,
                    "windows": [{
                        "key": "gemini-5h", "label": "5-Hour Limit Remaining",
                        "usedPercent": 25.0, "remainingPercent": 75.0,
                        "resetAt": at, "windowMinutes": 300
                    }]
                }}),
            )]),
        }));
        let coordinator = FailoverCoordinator::new(Arc::new(Deps(state)), collection_owners());
        let source = crate::account_usage::sources::Source {
            id: "antigravity:usage".into(),
            provider: "antigravity".into(),
            platform: "ubuntu".into(),
            ssh_host: None,
            label: None,
            email: None,
            credential: crate::account_usage::sources::Credential::Discover,
            created_at: None,
            created_by: Some("migration".into()),
            discovered_key: None,
        };
        let template =
            crate::account_usage::rows::additional(&source, "ubuntu", "This computer", None);
        let target = UsageFailoverTarget {
            account_id: "antigravity:usage".into(),
            provider: "antigravity".into(),
            ccs_dir: dir.path().to_owned(),
            binding: r#"["antigravity:usage","antigravity","ubuntu",null,{"kind":"discover"}]"#
                .into(),
            primary_sources: vec![PrimarySource {
                host: UsageHost {
                    host: "ubuntu".into(),
                    platform: "ubuntu".into(),
                    ssh_host: None,
                },
                selector: "discover".into(),
                claude_profile: None,
            }],
            claude_desktop_cadence: false,
            expected_email: None,
            expected_identity: None,
        };

        let row = coordinator.collect(&target, &template).await;

        assert_eq!(row["status"], "ok", "the row carries what was read");
        assert_eq!(row["email"], "person@example.test");
        assert_eq!(row["windows"][0]["remainingPercent"], 75.0);
    }

    #[tokio::test]
    async fn failed_inventory_preserves_cached_usage_and_reset_at_and_fails_over_to_peer() {
        type InventoryKey = (String, Option<String>, Option<String>);
        #[derive(Default)]
        struct Fixture {
            now: f64,
            hosts: Vec<UsageHost>,
            inventories: HashMap<InventoryKey, Result<Value, ()>>,
            collects: HashMap<(String, String), Result<Value, ()>>,
            inventory_calls: Vec<(Option<String>, Option<String>)>,
            collect_calls: Vec<(Option<String>, String)>,
        }
        struct Deps(Arc<Mutex<Fixture>>);
        impl FailoverDeps for Deps {
            fn transport<'a>(
                &'a self,
                host: &'a UsageHost,
                request: &'a Value,
            ) -> Pin<Box<dyn Future<Output = Result<Value, ()>> + Send + 'a>> {
                let state = Arc::clone(&self.0);
                let host = host.clone();
                let request = request.clone();
                Box::pin(async move {
                    let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
                    let provider = request["provider"].as_str().unwrap_or("").to_owned();
                    let profile_id = request
                        .get("claudeProfile")
                        .and_then(|p| p.get("id"))
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    if request["action"] == "inventory" {
                        s.inventory_calls
                            .push((host.ssh_host.clone(), profile_id.clone()));
                        return s
                            .inventories
                            .get(&(provider, host.ssh_host.clone(), profile_id))
                            .cloned()
                            .unwrap_or_else(|| {
                                Ok(json!({"version":1,"action":"inventory","candidates":[]}))
                            });
                    }
                    let locator = request["candidate"]["locator"]
                        .as_str()
                        .unwrap_or("")
                        .to_owned();
                    s.collect_calls
                        .push((host.ssh_host.clone(), locator.clone()));
                    match s.collects.get(&(host.host.clone(), locator)).cloned() {
                        Some(Ok(mut reply)) => {
                            if reply.get("candidate").is_none() {
                                reply["candidate"] = request["candidate"].clone();
                            }
                            Ok(reply)
                        }
                        Some(Err(())) => Err(()),
                        None => Ok(json!({
                            "version":1,"action":"collect","candidate":request["candidate"],
                            "sample":Value::Null,"failureCode":"unavailable"
                        })),
                    }
                })
            }
            fn hosts<'a>(&'a self) -> Pin<Box<dyn Future<Output = Vec<UsageHost>> + Send + 'a>> {
                let state = Arc::clone(&self.0);
                Box::pin(async move {
                    state
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .hosts
                        .clone()
                })
            }
            fn now(&self) -> f64 {
                self.0.lock().unwrap_or_else(|e| e.into_inner()).now
            }
        }

        let cand = |locator: &str, selectors: &[&str], key: &str, email: &str| {
            json!({
                "locator": locator.repeat(64),
                "selectors": selectors,
                "revision": "2".repeat(64),
                "identity": {"kind": "claude-account-org-v1", "key": key.repeat(64)},
                "email": email,
                "plan": "Max"
            })
        };
        let ok_collect = |at: &str, email: &str, used: f64, reset_at: &str| {
            json!({
                "version": 1,
                "action": "collect",
                "failureCode": null,
                "sample": {
                    "status": "ok",
                    "email": email,
                    "plan": "Max",
                    "sampledAt": at,
                    "fetchedAt": at,
                    "windows": [{
                        "key": "five_hour",
                        "label": "5-hour limit",
                        "usedPercent": used,
                        "resetAt": reset_at
                    }]
                }
            })
        };

        let dir = tempfile::tempdir().expect("ccs");
        let start = 1_796_220_000_000_i64;
        let state = Arc::new(Mutex::new(Fixture {
            now: start as f64,
            hosts: vec![
                UsageHost {
                    host: "windows".into(),
                    platform: "windows".into(),
                    ssh_host: Some("fixture-windows".into()),
                },
                UsageHost {
                    host: "mac".into(),
                    platform: "mac".into(),
                    ssh_host: Some("fixture-mac".into()),
                },
            ],
            ..Default::default()
        }));
        let coordinator =
            FailoverCoordinator::new(Arc::new(Deps(state.clone())), collection_owners());

        let desktop_target = |id: &str, email: &str, is_default: bool| {
            let selector = if is_default {
                "claude-desktop-profile:default".to_owned()
            } else {
                format!("claude-desktop-profile:{id}")
            };
            UsageFailoverTarget {
                account_id: format!("claude:{id}"),
                provider: "claude".into(),
                ccs_dir: dir.path().to_owned(),
                binding: format!(r#"{{"id":"{id}","email":"{email}"}}"#),
                primary_sources: vec![PrimarySource {
                    host: UsageHost {
                        host: "windows".into(),
                        platform: "windows".into(),
                        ssh_host: Some("fixture-windows".into()),
                    },
                    selector,
                    claude_profile: Some(
                        json!({"id": id, "email": email, "isDefault": is_default}),
                    ),
                }],
                claude_desktop_cadence: true,
                expected_email: Some(email.into()),
                expected_identity: None,
            }
        };
        let template_for = |id: &str, email: &str| {
            json!({
                "id": format!("claude:{id}"),
                "provider": "claude",
                "platform": "windows",
                "source": "Claude desktop on Windows",
                "status": "unavailable",
                "email": email,
                "windows": []
            })
        };

        let personal_target = desktop_target("personal", "personal@example.test", true);
        let work_target = desktop_target("work", "work@example.test", false);
        let fresh_target = desktop_target("fresh", "fresh@example.test", false);
        let personal_template = template_for("personal", "personal@example.test");
        let work_template = template_for("work", "work@example.test");
        let fresh_template = template_for("fresh", "fresh@example.test");
        let personal_id = UsageIdentity {
            kind: "claude-account-org-v1".into(),
            key: "a".repeat(64),
        };
        let work_id = UsageIdentity {
            kind: "claude-account-org-v1".into(),
            key: "b".repeat(64),
        };
        let personal_reset = "2026-12-02T21:00:00.000Z";
        let work_reset = "2026-12-02T22:30:00.000Z";

        {
            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
            let at = aac_num::ecma::to_iso_string(start).expect("iso");
            let p_cand = cand(
                "1",
                &[
                    "claude-desktop-profile:default",
                    "claude-profile:default",
                    "discover",
                ],
                "a",
                "personal@example.test",
            );
            let w_cand = cand(
                "2",
                &["claude-desktop-profile:work", "claude-profile:work"],
                "b",
                "work@example.test",
            );
            s.inventories.insert(
                ("claude".into(), Some("fixture-windows".into()), Some("personal".into())),
                Ok(json!({"version":1,"action":"inventory","candidates":[p_cand.clone(), w_cand.clone()]})),
            );
            s.inventories.insert(
                (
                    "claude".into(),
                    Some("fixture-windows".into()),
                    Some("work".into()),
                ),
                Ok(json!({"version":1,"action":"inventory","candidates":[p_cand, w_cand]})),
            );
            s.collects.insert(
                ("windows".into(), "1".repeat(64)),
                Ok(ok_collect(
                    &at,
                    "personal@example.test",
                    42.0,
                    personal_reset,
                )),
            );
            s.collects.insert(
                ("windows".into(), "2".repeat(64)),
                Ok(ok_collect(&at, "work@example.test", 17.0, work_reset)),
            );
        }
        let p_row = coordinator
            .collect(&personal_target, &personal_template)
            .await;
        let w_row = coordinator.collect(&work_target, &work_template).await;
        assert_eq!(p_row["status"], "ok", "{p_row}");
        assert_eq!(p_row["windows"][0]["usedPercent"], 42.0);
        assert_eq!(p_row["windows"][0]["resetAt"], personal_reset);
        assert_eq!(w_row["status"], "ok", "{w_row}");
        assert_eq!(w_row["windows"][0]["usedPercent"], 17.0);
        assert_eq!(w_row["windows"][0]["resetAt"], work_reset);
        assert_eq!(
            coordinator.reading_identity(&personal_target),
            Some(personal_id.clone())
        );
        assert_eq!(
            coordinator.reading_identity(&work_target),
            Some(work_id.clone())
        );

        {
            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
            s.now += 600_000.0;
            let at = aac_num::ecma::to_iso_string(s.now as i64).expect("iso");
            s.inventory_calls.clear();
            s.collect_calls.clear();
            let failed_reply =
                json!({"version":1,"action":"inventory","candidates":[],"failed":true});
            for profile in ["personal", "work", "fresh"] {
                s.inventories.insert(
                    (
                        "claude".into(),
                        Some("fixture-windows".into()),
                        Some(profile.into()),
                    ),
                    Ok(failed_reply.clone()),
                );
            }
            let mac_work = cand(
                "3",
                &["discover", "claude-profile:default"],
                "b",
                "work@example.test",
            );
            s.inventories.insert(
                ("claude".into(), Some("fixture-mac".into()), None),
                Ok(json!({"version":1,"action":"inventory","candidates":[mac_work]})),
            );
            s.collects.insert(
                ("mac".into(), "3".repeat(64)),
                Ok(ok_collect(&at, "work@example.test", 19.0, work_reset)),
            );
        }
        let p_cached = coordinator
            .collect(&personal_target, &personal_template)
            .await;
        assert_eq!(
            p_cached["status"], "cached",
            "failed:true must keep cached reading instead of wiping: {p_cached}"
        );
        assert_eq!(p_cached["windows"][0]["usedPercent"], 42.0, "{p_cached}");
        assert_eq!(
            p_cached["windows"][0]["resetAt"], personal_reset,
            "{p_cached}"
        );
        assert_eq!(
            coordinator.reading_identity(&personal_target),
            Some(personal_id.clone()),
            "on-disk identity/cache must not be wiped on failed:true"
        );
        assert!(
            state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .inventory_calls
                .iter()
                .any(|(host, _)| host.as_deref() == Some("fixture-mac")),
            "failed:true must still consult peer host for failover"
        );

        let w_failover = coordinator.collect(&work_target, &work_template).await;
        assert_eq!(
            w_failover["status"], "ok",
            "work must fail over to Mac peer when Windows inventory fails: {w_failover}"
        );
        assert_eq!(
            w_failover["source"], "Verified quota on Mac (fallback)",
            "{w_failover}"
        );
        assert_eq!(w_failover["windows"][0]["usedPercent"], 19.0);
        assert_eq!(w_failover["windows"][0]["resetAt"], work_reset);

        let fresh_row = coordinator.collect(&fresh_target, &fresh_template).await;
        assert_eq!(fresh_row["status"], "unavailable", "{fresh_row}");
        assert_eq!(fresh_row["windows"], json!([]), "{fresh_row}");

        let shared_target = |id: &str, selector: &str, email: &str| UsageFailoverTarget {
            account_id: format!("claude:{id}"),
            provider: "claude".into(),
            ccs_dir: dir.path().to_owned(),
            binding: format!(r#"{{"id":"{id}","selector":"{selector}"}}"#),
            primary_sources: vec![PrimarySource {
                host: UsageHost {
                    host: "windows".into(),
                    platform: "windows".into(),
                    ssh_host: Some("fixture-windows".into()),
                },
                selector: selector.into(),
                claude_profile: None,
            }],
            claude_desktop_cadence: false,
            expected_email: Some(email.into()),
            expected_identity: None,
        };
        let code_a = shared_target("code-a", "claude-profile:default", "code-a@example.test");
        let code_b = shared_target("code-b", "claude-profile:alt", "code-b@example.test");
        let code_a_tmpl = template_for("code-a", "code-a@example.test");
        let code_b_tmpl = template_for("code-b", "code-b@example.test");
        let code_b_id = UsageIdentity {
            kind: "claude-account-org-v1".into(),
            key: "d".repeat(64),
        };
        let code_b_reset = "2026-12-02T23:45:00.000Z";
        {
            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
            s.now += 600_000.0;
            let at = aac_num::ecma::to_iso_string(s.now as i64).expect("iso");
            let ca = cand(
                "4",
                &["claude-profile:default", "discover"],
                "c",
                "code-a@example.test",
            );
            let cb = cand("5", &["claude-profile:alt"], "d", "code-b@example.test");
            s.inventories.insert(
                ("claude".into(), Some("fixture-windows".into()), None),
                Ok(json!({"version":1,"action":"inventory","candidates":[ca, cb]})),
            );
            s.collects.insert(
                ("windows".into(), "4".repeat(64)),
                Ok(ok_collect(&at, "code-a@example.test", 25.0, personal_reset)),
            );
            s.collects.insert(
                ("windows".into(), "5".repeat(64)),
                Ok(ok_collect(&at, "code-b@example.test", 61.0, code_b_reset)),
            );
        }
        assert_eq!(
            coordinator.collect(&code_a, &code_a_tmpl).await["status"],
            "ok"
        );
        assert_eq!(
            coordinator.collect(&code_b, &code_b_tmpl).await["status"],
            "ok"
        );

        for (label, failure_reply) in [
            (
                "failed-true",
                Ok(json!({"version":1,"action":"inventory","candidates":[],"failed":true})),
            ),
            ("transport-err", Err(())),
        ] {
            {
                let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
                s.now += 600_000.0;
                s.inventories.insert(
                    ("claude".into(), Some("fixture-windows".into()), None),
                    failure_reply,
                );
            }
            let row_a = coordinator.collect(&code_a, &code_a_tmpl).await;
            assert_eq!(row_a["status"], "cached", "{label} first lookup: {row_a}");
            {
                let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
                s.now += 5_000.0;
            }
            let row_b = coordinator.collect(&code_b, &code_b_tmpl).await;
            assert_eq!(
                row_b["status"], "cached",
                "{label} second lookup within 15 s must not wipe cache: {row_b}"
            );
            assert_eq!(row_b["windows"][0]["usedPercent"], 61.0, "{label}: {row_b}");
            assert_eq!(
                row_b["windows"][0]["resetAt"], code_b_reset,
                "{label}: {row_b}"
            );
            assert_eq!(
                coordinator.reading_identity(&code_b),
                Some(code_b_id.clone()),
                "{label}: code_b identity must survive"
            );
        }

        {
            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
            s.now += 600_000.0;
            s.inventories.insert(
                (
                    "claude".into(),
                    Some("fixture-windows".into()),
                    Some("personal".into()),
                ),
                Ok(json!({"version":1,"action":"inventory","candidates":[]})),
            );
        }
        let cleared = coordinator
            .collect(&personal_target, &personal_template)
            .await;
        assert_eq!(cleared["status"], "unavailable", "{cleared}");
        assert_eq!(coordinator.reading_identity(&personal_target), None);
    }

    #[tokio::test]
    async fn partial_incomplete_selector_keeps_unread_windows_profiles_cached() {
        #[derive(Default)]
        struct Fixture {
            now: f64,
            hosts: Vec<UsageHost>,
            windows_inventory: Value,
            mac_inventory: Value,
            collects: HashMap<(String, String), Value>,
        }
        struct Deps(Arc<Mutex<Fixture>>);
        impl FailoverDeps for Deps {
            fn transport<'a>(
                &'a self,
                host: &'a UsageHost,
                request: &'a Value,
            ) -> Pin<Box<dyn Future<Output = Result<Value, ()>> + Send + 'a>> {
                let state = Arc::clone(&self.0);
                let host = host.clone();
                let request = request.clone();
                Box::pin(async move {
                    let s = state.lock().unwrap_or_else(|e| e.into_inner());
                    if request["action"] == "inventory" {
                        return Ok(if host.host == "windows" {
                            s.windows_inventory.clone()
                        } else {
                            s.mac_inventory.clone()
                        });
                    }
                    let locator = request["candidate"]["locator"]
                        .as_str()
                        .unwrap_or("")
                        .to_owned();
                    let mut reply = s
                        .collects
                        .get(&(host.host.clone(), locator))
                        .cloned()
                        .unwrap_or_else(|| {
                            json!({
                                "version": 1,
                                "action": "collect",
                                "sample": Value::Null,
                                "failureCode": "unavailable"
                            })
                        });
                    if reply.get("candidate").is_none() {
                        reply["candidate"] = request["candidate"].clone();
                    }
                    Ok(reply)
                })
            }
            fn hosts<'a>(&'a self) -> Pin<Box<dyn Future<Output = Vec<UsageHost>> + Send + 'a>> {
                let state = Arc::clone(&self.0);
                Box::pin(async move {
                    state
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .hosts
                        .clone()
                })
            }
            fn now(&self) -> f64 {
                self.0.lock().unwrap_or_else(|e| e.into_inner()).now
            }
        }

        let cand = |locator: &str, selectors: &[&str], key: &str, email: &str| {
            json!({
                "locator": locator.repeat(64),
                "selectors": selectors,
                "revision": "2".repeat(64),
                "identity": {"kind": "claude-account-org-v1", "key": key.repeat(64)},
                "email": email,
                "plan": "Max"
            })
        };
        let ok_collect = |at: &str, email: &str, used: f64, reset_at: &str| {
            json!({
                "version": 1,
                "action": "collect",
                "failureCode": null,
                "sample": {
                    "status": "ok",
                    "email": email,
                    "plan": "Max",
                    "sampledAt": at,
                    "fetchedAt": at,
                    "windows": [{
                        "key": "five_hour",
                        "label": "5-hour limit",
                        "usedPercent": used,
                        "resetAt": reset_at
                    }]
                }
            })
        };

        let dir = tempfile::tempdir().expect("ccs");
        let start = 1_796_220_000_000_i64;
        let desktop_cand = cand(
            "1",
            &[
                "claude-desktop-profile:default",
                "claude-profile:default",
                "discover",
            ],
            "a",
            "owner@example.test",
        );
        let work_cand = cand(
            "3",
            &["claude-desktop-profile:work", "claude-profile:work"],
            "c",
            "work@example.test",
        );
        let code_cand = cand(
            "2",
            &["claude-profile:default", "discover"],
            "b",
            "code@example.test",
        );
        let desktop_reset = "2026-12-02T21:00:00.000Z";
        let work_reset = "2026-12-02T22:00:00.000Z";
        let code_reset = "2026-12-02T23:00:00.000Z";
        let at0 = aac_num::ecma::to_iso_string(start).expect("iso");
        let state = Arc::new(Mutex::new(Fixture {
            now: start as f64,
            hosts: vec![
                UsageHost {
                    host: "windows".into(),
                    platform: "windows".into(),
                    ssh_host: Some("fixture-windows".into()),
                },
                UsageHost {
                    host: "mac".into(),
                    platform: "mac".into(),
                    ssh_host: Some("fixture-mac".into()),
                },
            ],
            windows_inventory: json!({
                "version": 1,
                "action": "inventory",
                "candidates": [desktop_cand.clone(), work_cand.clone(), code_cand]
            }),
            mac_inventory: json!({"version": 1, "action": "inventory", "candidates": []}),
            collects: HashMap::from([
                (
                    ("windows".into(), "1".repeat(64)),
                    ok_collect(&at0, "owner@example.test", 30.0, desktop_reset),
                ),
                (
                    ("windows".into(), "3".repeat(64)),
                    ok_collect(&at0, "work@example.test", 48.0, work_reset),
                ),
                (
                    ("windows".into(), "2".repeat(64)),
                    ok_collect(&at0, "code@example.test", 55.0, code_reset),
                ),
            ]),
        }));
        let coordinator =
            FailoverCoordinator::new(Arc::new(Deps(state.clone())), collection_owners());

        let desktop_target = UsageFailoverTarget {
            account_id: "claude:default".into(),
            provider: "claude".into(),
            ccs_dir: dir.path().to_owned(),
            binding: r#"{"id":"default","email":"owner@example.test"}"#.into(),
            primary_sources: vec![PrimarySource {
                host: UsageHost {
                    host: "windows".into(),
                    platform: "windows".into(),
                    ssh_host: Some("fixture-windows".into()),
                },
                selector: "claude-desktop-profile:default".into(),
                claude_profile: Some(
                    json!({"id":"default","email":"owner@example.test","isDefault":true}),
                ),
            }],
            claude_desktop_cadence: true,
            expected_email: Some("owner@example.test".into()),
            expected_identity: None,
        };
        let work_target = UsageFailoverTarget {
            account_id: "claude:work".into(),
            provider: "claude".into(),
            ccs_dir: dir.path().to_owned(),
            binding: r#"{"id":"work","email":"work@example.test"}"#.into(),
            primary_sources: vec![PrimarySource {
                host: UsageHost {
                    host: "windows".into(),
                    platform: "windows".into(),
                    ssh_host: Some("fixture-windows".into()),
                },
                selector: "claude-desktop-profile:work".into(),
                claude_profile: Some(
                    json!({"id":"work","email":"work@example.test","isDefault":false}),
                ),
            }],
            claude_desktop_cadence: true,
            expected_email: Some("work@example.test".into()),
            expected_identity: None,
        };
        let code_target = UsageFailoverTarget {
            account_id: "claude:code-default".into(),
            provider: "claude".into(),
            ccs_dir: dir.path().to_owned(),
            binding: r#"{"id":"code-default","email":"code@example.test"}"#.into(),
            primary_sources: vec![PrimarySource {
                host: UsageHost {
                    host: "windows".into(),
                    platform: "windows".into(),
                    ssh_host: Some("fixture-windows".into()),
                },
                selector: "claude-profile:default".into(),
                claude_profile: None,
            }],
            claude_desktop_cadence: false,
            expected_email: Some("code@example.test".into()),
            expected_identity: None,
        };
        let desktop_tmpl = json!({
            "id":"claude:default","provider":"claude","platform":"windows",
            "status":"unavailable","email":"owner@example.test","windows":[]
        });
        let work_tmpl = json!({
            "id":"claude:work","provider":"claude","platform":"windows",
            "status":"unavailable","email":"work@example.test","windows":[]
        });
        let code_tmpl = json!({
            "id":"claude:code-default","provider":"claude","platform":"windows",
            "status":"unavailable","email":"code@example.test","windows":[]
        });

        assert_eq!(
            coordinator.collect(&desktop_target, &desktop_tmpl).await["status"],
            "ok"
        );
        assert_eq!(
            coordinator.collect(&work_target, &work_tmpl).await["status"],
            "ok"
        );
        assert_eq!(
            coordinator.collect(&code_target, &code_tmpl).await["status"],
            "ok"
        );

        {
            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
            s.now += 600_000.0;
            let at1 = aac_num::ecma::to_iso_string(s.now as i64).expect("iso");
            s.windows_inventory = json!({
                "version": 1,
                "action": "inventory",
                "candidates": [desktop_cand.clone(), work_cand],
                "incompleteSelectors": ["claude-profile:default", "discover"]
            });
            s.collects.insert(
                ("windows".into(), "1".repeat(64)),
                ok_collect(&at1, "owner@example.test", 35.0, desktop_reset),
            );
            s.collects.insert(
                ("windows".into(), "3".repeat(64)),
                ok_collect(&at1, "work@example.test", 50.0, work_reset),
            );
        }
        let d_row = coordinator.collect(&desktop_target, &desktop_tmpl).await;
        assert_eq!(d_row["status"], "ok", "{d_row}");
        assert_eq!(d_row["windows"][0]["usedPercent"], 35.0);
        assert_eq!(d_row["windows"][0]["resetAt"], desktop_reset);

        let w_row = coordinator.collect(&work_target, &work_tmpl).await;
        assert_eq!(w_row["status"], "ok", "{w_row}");
        assert_eq!(w_row["windows"][0]["usedPercent"], 50.0);
        assert_eq!(w_row["windows"][0]["resetAt"], work_reset);

        let c_row = coordinator.collect(&code_target, &code_tmpl).await;
        assert_eq!(c_row["status"], "cached", "{c_row}");
        assert_eq!(c_row["windows"][0]["usedPercent"], 55.0);
        assert_eq!(c_row["windows"][0]["resetAt"], code_reset);
        assert_eq!(c_row["sampledAt"], at0);

        {
            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
            s.now += 600_000.0;
            let at2 = aac_num::ecma::to_iso_string(s.now as i64).expect("iso");
            s.windows_inventory = json!({
                "version": 1,
                "action": "inventory",
                "candidates": [desktop_cand.clone()],
                "incompleteSelectors": ["claude-desktop-profile:work", "claude-profile:work"]
            });
            s.collects.insert(
                ("windows".into(), "1".repeat(64)),
                ok_collect(&at2, "owner@example.test", 38.0, desktop_reset),
            );
        }
        let d_row2 = coordinator.collect(&desktop_target, &desktop_tmpl).await;
        assert_eq!(d_row2["status"], "ok", "{d_row2}");
        assert_eq!(d_row2["windows"][0]["usedPercent"], 38.0);
        let w_cached = coordinator.collect(&work_target, &work_tmpl).await;
        assert_eq!(w_cached["status"], "cached", "{w_cached}");
        assert_eq!(w_cached["windows"][0]["usedPercent"], 50.0);
        assert_eq!(w_cached["windows"][0]["resetAt"], work_reset);

        {
            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
            s.now += 600_000.0;
            let at3 = aac_num::ecma::to_iso_string(s.now as i64).expect("iso");
            let mac_work = cand(
                "4",
                &["discover", "claude-profile:default"],
                "c",
                "work@example.test",
            );
            s.mac_inventory = json!({
                "version": 1,
                "action": "inventory",
                "candidates": [mac_work]
            });
            s.collects.insert(
                ("mac".into(), "4".repeat(64)),
                ok_collect(&at3, "work@example.test", 52.0, work_reset),
            );
        }
        let w_peer = coordinator.collect(&work_target, &work_tmpl).await;
        assert_eq!(w_peer["status"], "ok", "{w_peer}");
        assert_eq!(
            w_peer["source"], "Verified quota on Mac (fallback)",
            "{w_peer}"
        );
        assert_eq!(w_peer["windows"][0]["usedPercent"], 52.0);
        assert_eq!(w_peer["windows"][0]["resetAt"], work_reset);

        {
            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
            s.now += 600_000.0;
            let at4 = aac_num::ecma::to_iso_string(s.now as i64).expect("iso");
            let swapped = cand(
                "5",
                &["claude-desktop-profile:default", "claude-profile:default"],
                "d",
                "replacement@example.test",
            );
            s.windows_inventory = json!({
                "version": 1,
                "action": "inventory",
                "candidates": [swapped, work_cand],
                "incompleteSelectors": ["claude-desktop-profile:*", "claude-profile:*"]
            });
            s.collects.insert(
                ("windows".into(), "3".repeat(64)),
                ok_collect(&at4, "work@example.test", 54.0, work_reset),
            );
        }
        let swapped_row = coordinator.collect(&desktop_target, &desktop_tmpl).await;
        assert_eq!(swapped_row["status"], "cached", "{swapped_row}");
        assert_eq!(swapped_row["windows"][0]["usedPercent"], 38.0);
        assert_eq!(swapped_row["sampledAt"], d_row2["sampledAt"]);
        assert_eq!(
            coordinator
                .reading_identity(&desktop_target)
                .map(|identity| identity.key),
            Some("a".repeat(64))
        );

        {
            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
            s.now += 600_000.0;
            s.windows_inventory["incompleteSelectors"] =
                json!(["claude-code-instances:*", "claude-profile:*"]);
        }
        let cleared = coordinator.collect(&desktop_target, &desktop_tmpl).await;
        assert_eq!(cleared["status"], "unavailable", "{cleared}");
        assert_eq!(cleared["windows"], json!([]));
        assert!(cleared["sampledAt"].is_null());
        assert_eq!(coordinator.reading_identity(&desktop_target), None);
        let peeked = coordinator.peek(&desktop_target, &desktop_tmpl);
        assert_eq!(peeked["status"], "unavailable", "{peeked}");
        assert_eq!(peeked["windows"], json!([]));
        let healthy = coordinator.collect(&work_target, &work_tmpl).await;
        assert_eq!(healthy["status"], "ok", "{healthy}");
        assert_eq!(healthy["windows"][0]["usedPercent"], 54.0);
    }

    struct WindowsClaudeFixture {
        now: Mutex<f64>,
        peer: UsageHost,
        replies: Mutex<HashMap<(String, String), Value>>,
        collect_calls: Mutex<Vec<String>>,
    }

    impl FailoverDeps for WindowsClaudeFixture {
        fn transport<'a>(
            &'a self,
            host: &'a UsageHost,
            request: &'a Value,
        ) -> Pin<Box<dyn Future<Output = Result<Value, ()>> + Send + 'a>> {
            Box::pin(async move {
                let alias = host.ssh_host.as_deref().expect("fixture alias");
                let action = request["action"].as_str().expect("fixture action");
                let mut reply = self.replies.lock().expect("replies")
                    [&(alias.to_owned(), action.to_owned())]
                    .clone();
                if action == "collect" {
                    self.collect_calls
                        .lock()
                        .expect("calls")
                        .push(alias.to_owned());
                    reply["candidate"] = request["candidate"].clone();
                }
                Ok(reply)
            })
        }

        fn hosts(&self) -> Pin<Box<dyn Future<Output = Vec<UsageHost>> + Send + '_>> {
            Box::pin(async { vec![self.peer.clone()] })
        }

        fn now(&self) -> f64 {
            *self.now.lock().expect("clock")
        }
    }

    impl WindowsClaudeFixture {
        fn reply(&self, alias: &str, action: &str, value: Value) {
            self.replies
                .lock()
                .expect("replies")
                .insert((alias.to_owned(), action.to_owned()), value);
        }

        fn inventory(&self, alias: &str, candidates: &[Value], unread: &[&str]) {
            self.reply(
                alias,
                "inventory",
                json!({"version":1,"action":"inventory","candidates":candidates,"incompleteSelectors":unread}),
            );
        }

        fn sample(&self, alias: &str, percent: u32) {
            self.sample_as(alias, percent, self.now(), "ok", "owner@example.test");
        }

        fn sample_as(&self, alias: &str, percent: u32, stamp_ms: f64, status: &str, email: &str) {
            let at = aac_num::ecma::to_iso_string(stamp_ms as i64).expect("iso");
            self.reply(alias, "collect", json!({
                "version":1,"action":"collect","failureCode":null,
                "sample":{"status":status,"email":email,"sampledAt":at,"fetchedAt":at,
                    "windows":[{"key":"five_hour","label":"5-hour limit","usedPercent":percent}]}
            }));
        }

        fn advance(&self) {
            self.advance_by(600_000.0);
        }

        fn advance_by(&self, ms: f64) {
            *self.now.lock().expect("clock") += ms;
        }
    }

    fn windows_claude_setup(ccs: &Path) -> (Arc<WindowsClaudeFixture>, UsageFailoverTarget, Value) {
        let host = |alias: &str| UsageHost {
            host: "windows".into(),
            platform: "windows".into(),
            ssh_host: Some(alias.into()),
        };
        let fixture = Arc::new(WindowsClaudeFixture {
            now: Mutex::new(1_796_220_000_000.0),
            peer: host("spare-windows"),
            replies: Mutex::new(HashMap::new()),
            collect_calls: Mutex::new(Vec::new()),
        });
        fixture.inventory("spare-windows", &[], &[]);
        let target = UsageFailoverTarget {
            account_id: "claude:default".into(),
            provider: "claude".into(),
            ccs_dir: ccs.to_owned(),
            binding: "fixture".into(),
            primary_sources: vec![PrimarySource {
                host: host("alexis-windows"),
                selector: "claude-desktop-profile:default".into(),
                claude_profile: Some(
                    json!({"id":"default","email":"owner@example.test","isDefault":true}),
                ),
            }],
            claude_desktop_cadence: true,
            expected_email: Some("owner@example.test".into()),
            expected_identity: None,
        };
        let template = json!({
            "id":"claude:default","provider":"claude","platform":"windows",
            "email":"owner@example.test","status":"unavailable","windows":[]
        });
        (fixture, target, template)
    }

    fn windows_claude_candidate(locator: &str, selectors: &[&str]) -> Value {
        claude_candidate(locator, selectors, "a", Some("owner@example.test"))
    }

    fn claude_candidate(
        locator: &str,
        selectors: &[&str],
        key: &str,
        email: Option<&str>,
    ) -> Value {
        json!({
            "locator":locator.repeat(64), "revision":"2".repeat(64), "selectors":selectors,
            "identity":{"kind":"claude-account-org-v1","key":key.repeat(64)}, "email":email
        })
    }

    const CONFIGURED: &str = "claude-desktop-profile:default";
    const DEFAULT_ROOT: [&str; 3] = [CONFIGURED, "claude-profile:default", "discover"];
    const CODE_LOGIN: [&str; 2] = ["claude-profile:default", "discover"];

    async fn saved_configured_reading(
        fixture: &WindowsClaudeFixture,
        coordinator: &FailoverCoordinator,
        target: &UsageFailoverTarget,
        template: &Value,
    ) -> Value {
        fixture.inventory(
            "alexis-windows",
            &[windows_claude_candidate("1", &DEFAULT_ROOT)],
            &[],
        );
        fixture.sample("alexis-windows", 30);
        let first = coordinator.collect(target, template).await;
        assert_eq!(first["status"], "ok", "{first}");
        assert_eq!(first["source"], "Verified quota on Windows", "{first}");
        assert_eq!(first["windows"][0]["usedPercent"], 30.0, "{first}");
        first
    }

    fn held_key(coordinator: &FailoverCoordinator, target: &UsageFailoverTarget) -> Option<String> {
        coordinator
            .reading_identity(target)
            .map(|identity| identity.key)
    }

    fn assert_kept(row: &Value, first: &Value, label: &str) {
        assert_eq!(row["status"], "cached", "{label}: {row}");
        assert_eq!(row["cacheReason"], "read_failed", "{label}: {row}");
        assert_eq!(row["windows"][0]["usedPercent"], 30.0, "{label}: {row}");
        assert_eq!(row["sampledAt"], first["sampledAt"], "{label}: {row}");
        assert_eq!(row["fetchedAt"], first["fetchedAt"], "{label}: {row}");
    }

    fn assert_cleared(row: &Value, label: &str) {
        assert_eq!(row["status"], "unavailable", "{label}: {row}");
        assert_eq!(row["windows"], json!([]), "{label}: {row}");
        assert!(row["sampledAt"].is_null(), "{label}: {row}");
    }

    #[tokio::test]
    async fn unread_windows_launcher_preserves_other_windows_computers_cached_quota() {
        let dir = tempfile::tempdir().expect("ccs");
        let (fixture, target, template) = windows_claude_setup(dir.path());
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        let selector = "claude-desktop-profile:default";
        let desktop = windows_claude_candidate("1", &[selector, "claude-profile:default"]);
        fixture.inventory("alexis-windows", std::slice::from_ref(&desktop), &[]);
        fixture.inventory("spare-windows", &[desktop], &[]);
        fixture.sample("alexis-windows", 30);
        assert_eq!(
            coordinator.collect(&target, &template).await["status"],
            "ok"
        );

        fixture.advance();
        fixture.inventory("alexis-windows", &[], &[selector]);
        fixture.sample("spare-windows", 52);
        let fallback = coordinator.collect(&target, &template).await;
        assert_eq!(
            fallback["source"], "Verified quota on Windows (fallback)",
            "{fallback}"
        );
        assert_eq!(fallback["windows"][0]["usedPercent"], 52.0);

        fixture.advance();
        fixture.reply(
            "spare-windows",
            "collect",
            json!({
                "version":1,"action":"collect","sample":null,"failureCode":"unavailable"
            }),
        );
        let restarted = FailoverCoordinator::new(fixture.clone(), collection_owners());
        let cached = restarted.collect(&target, &template).await;
        assert_eq!(cached["status"], "cached", "{cached}");
        assert_eq!(cached["windows"][0]["usedPercent"], 52.0);
        assert_eq!(
            *fixture.collect_calls.lock().expect("calls"),
            ["alexis-windows", "spare-windows", "spare-windows"]
        );
    }

    #[tokio::test]
    async fn unread_windows_claude_code_login_keeps_its_cached_fallback_quota() {
        let dir = tempfile::tempdir().expect("ccs");
        let (fixture, target, template) = windows_claude_setup(dir.path());
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        let selector = "claude-desktop-profile:default";
        let code_selector = "claude-profile:default";
        let desktop = windows_claude_candidate("1", &[selector, code_selector]);
        let code = windows_claude_candidate("3", &[code_selector, "discover"]);
        fixture.inventory("alexis-windows", &[desktop], &[]);
        fixture.sample("alexis-windows", 30);
        assert_eq!(
            coordinator.collect(&target, &template).await["status"],
            "ok"
        );

        fixture.advance();
        fixture.inventory("alexis-windows", &[], &[selector]);
        fixture.inventory("spare-windows", std::slice::from_ref(&code), &[]);
        fixture.sample("spare-windows", 61);
        let fallback = coordinator.collect(&target, &template).await;
        assert_eq!(
            fallback["source"], "Verified quota on Windows (fallback)",
            "{fallback}"
        );
        assert_eq!(fallback["windows"][0]["usedPercent"], 61.0);

        fixture.advance();
        fixture.inventory("spare-windows", &[code], &[code_selector]);
        fixture.reply(
            "spare-windows",
            "collect",
            json!({"version":1,"action":"collect","sample":null,"failureCode":"unavailable"}),
        );
        let cached = coordinator.collect(&target, &template).await;
        assert_eq!(cached["status"], "cached", "{cached}");
        assert_eq!(cached["windows"][0]["usedPercent"], 61.0);

        fixture.advance();
        fixture.inventory("spare-windows", &[], &[code_selector]);
        let restarted = FailoverCoordinator::new(fixture, collection_owners());
        let kept = restarted.collect(&target, &template).await;
        assert_eq!(kept["status"], "cached", "{kept}");
        assert_eq!(kept["windows"][0]["usedPercent"], 61.0);
        assert_eq!(kept["sampledAt"], fallback["sampledAt"]);
        assert_eq!(kept["source"], "Verified quota on Windows (fallback)");
        assert_eq!(held_key(&restarted, &target), Some("a".repeat(64)));
    }

    #[tokio::test]
    async fn a_clean_empty_windows_signout_clears_the_row_and_a_moved_root_recovers() {
        let dir = tempfile::tempdir().expect("ccs");
        let (fixture, target, template) = windows_claude_setup(dir.path());
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        let selector = "claude-desktop-profile:default";
        let desktop = windows_claude_candidate("1", &[selector, "claude-profile:default"]);
        fixture.inventory("alexis-windows", std::slice::from_ref(&desktop), &[]);
        fixture.sample("alexis-windows", 30);
        assert_eq!(
            coordinator.collect(&target, &template).await["status"],
            "ok"
        );

        fixture.advance();
        fixture.inventory("alexis-windows", &[], &[]);
        let signed_out = coordinator.collect(&target, &template).await;
        assert_eq!(signed_out["status"], "unavailable", "{signed_out}");
        assert_eq!(signed_out["windows"], json!([]));
        assert_eq!(coordinator.reading_identity(&target), None);

        fixture.advance();
        fixture.inventory("alexis-windows", std::slice::from_ref(&desktop), &[]);
        fixture.sample("alexis-windows", 35);
        let recovered = coordinator.collect(&target, &template).await;
        assert_eq!(recovered["status"], "ok", "{recovered}");
        assert_eq!(recovered["windows"][0]["usedPercent"], 35.0);

        fixture.advance();
        fixture.inventory("alexis-windows", &[], &[selector]);
        let moved = coordinator.collect(&target, &template).await;
        assert_eq!(moved["status"], "cached", "{moved}");
        assert_eq!(moved["windows"][0]["usedPercent"], 35.0);
        assert_eq!(moved["sampledAt"], recovered["sampledAt"]);

        fixture.advance();
        fixture.inventory("alexis-windows", std::slice::from_ref(&desktop), &[]);
        fixture.sample("alexis-windows", 40);
        let recovered_again = coordinator.collect(&target, &template).await;
        assert_eq!(recovered_again["status"], "ok", "{recovered_again}");
        assert_eq!(recovered_again["windows"][0]["usedPercent"], 40.0);
    }

    #[tokio::test]
    async fn release_69_windows_claude_observation_loads_without_source_host_key() {
        let dir = tempfile::tempdir().expect("ccs");
        let (fixture, target, template) = windows_claude_setup(dir.path());
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        let selector = "claude-desktop-profile:default";
        let desktop = windows_claude_candidate("1", &[selector, "claude-profile:default"]);
        fixture.inventory("alexis-windows", &[desktop], &[]);
        fixture.sample("alexis-windows", 30);
        assert_eq!(
            coordinator.collect(&target, &template).await["status"],
            "ok"
        );

        let file = coordinator.file(&target);
        let mut observation = contract::read_private_cache(&file);
        observation["saved"]
            .as_object_mut()
            .expect("saved observation")
            .remove("sourceHostKey");
        std::fs::write(file, js_json::write(&observation)).expect("release 69 observation");

        let restarted = FailoverCoordinator::new(fixture.clone(), collection_owners());
        let restored = restarted.peek(&target, &template);
        assert_eq!(restored["windows"][0]["usedPercent"], 30.0);

        fixture.advance();
        fixture.inventory("alexis-windows", &[], &[selector]);
        let kept = restarted.collect(&target, &template).await;
        assert_eq!(kept["status"], "cached", "{kept}");
        assert_eq!(kept["windows"][0]["usedPercent"], 30.0);
        assert_eq!(kept["sampledAt"], restored["sampledAt"]);
    }

    #[tokio::test]
    async fn dec11_unread_configured_store_keeps_its_reading_cached_across_restart() {
        let dir = tempfile::tempdir().expect("ccs");
        let (fixture, target, template) = windows_claude_setup(dir.path());
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        let first = saved_configured_reading(&fixture, &coordinator, &target, &template).await;

        fixture.advance();
        fixture.inventory("alexis-windows", &[], &DEFAULT_ROOT);
        let kept = coordinator.collect(&target, &template).await;
        assert_kept(&kept, &first, "empty inventory, configured store unread");
        assert_eq!(held_key(&coordinator, &target), Some("a".repeat(64)));

        fixture.advance();
        let restarted = FailoverCoordinator::new(fixture.clone(), collection_owners());
        let reloaded = restarted.collect(&target, &template).await;
        assert_kept(&reloaded, &first, "after a dashboard restart");

        fixture.advance();
        let work = claude_candidate(
            "3",
            &["claude-desktop-profile:work", "claude-profile:work"],
            "c",
            Some("work@example.test"),
        );
        let code = claude_candidate("4", &CODE_LOGIN, "d", Some("code@example.test"));
        fixture.inventory("alexis-windows", &[work, code], &DEFAULT_ROOT);
        let mixed = restarted.collect(&target, &template).await;
        assert_kept(&mixed, &first, "other stores still read");
        assert_eq!(held_key(&restarted, &target), Some("a".repeat(64)));
        assert_eq!(
            *fixture.collect_calls.lock().expect("calls"),
            ["alexis-windows"]
        );
    }

    #[tokio::test]
    async fn a_desktop_reading_names_its_computer_and_a_code_fallback_does_not() {
        let dir = tempfile::tempdir().expect("ccs");
        let root = dir.path().canonicalize().expect("ccs");
        let primary = UsageHost {
            host: "windows".into(),
            platform: "windows".into(),
            ssh_host: Some("alexis-windows".into()),
        };
        let peer = UsageHost {
            host: "windows".into(),
            platform: "windows".into(),
            ssh_host: Some("spare-windows".into()),
        };
        let fixture = Arc::new(WindowsClaudeFixture {
            now: Mutex::new(1_796_220_000_000.0),
            peer: peer.clone(),
            replies: Mutex::new(HashMap::new()),
            collect_calls: Mutex::new(Vec::new()),
        });
        fixture.inventory("spare-windows", &[], &[]);
        let target = UsageFailoverTarget {
            account_id: "claude:default".into(),
            provider: "claude".into(),
            ccs_dir: root,
            binding: "fixture".into(),
            primary_sources: vec![PrimarySource {
                host: primary,
                selector: CONFIGURED.into(),
                claude_profile: Some(
                    json!({"id":"default","email":"owner@example.test","isDefault":true}),
                ),
            }],
            claude_desktop_cadence: true,
            expected_email: Some("owner@example.test".into()),
            expected_identity: None,
        };
        let template = json!({
            "id":"claude:default","provider":"claude","platform":"windows",
            "email":"owner@example.test","status":"unavailable","windows":[]
        });
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        let desktop = windows_claude_candidate("1", &DEFAULT_ROOT);
        fixture.inventory("alexis-windows", std::slice::from_ref(&desktop), &[]);
        fixture.sample("alexis-windows", 30);
        let first = coordinator.collect(&target, &template).await;
        assert_eq!(first["status"], "ok", "{first}");
        assert!(first.get("host").is_none(), "{first}");
        assert_eq!(first["source"], "Verified quota on Windows", "{first}");
        assert_eq!(
            first["claudeDesktop"],
            json!({"host":"alexis","profiles":["default"]}),
            "{first}"
        );

        let restarted = FailoverCoordinator::new(fixture.clone(), collection_owners());
        let restored = restarted.peek(&target, &template);
        assert_eq!(
            restored["claudeDesktop"],
            json!({"host":"alexis","profiles":["default"]}),
            "{restored}"
        );

        let file = coordinator.file(&target);
        let mut observation = contract::read_private_cache(&file);
        observation["saved"]
            .as_object_mut()
            .expect("saved observation")
            .remove("claudeDesktop");
        std::fs::write(&file, js_json::write(&observation)).expect("older observation");
        let older = FailoverCoordinator::new(fixture.clone(), collection_owners());
        let unmarked = older.peek(&target, &template);
        assert!(unmarked.get("claudeDesktop").is_none(), "{unmarked}");

        fixture.advance();
        fixture.inventory("alexis-windows", &[], &[CONFIGURED]);
        let code = windows_claude_candidate("3", &CODE_LOGIN);
        fixture.inventory("spare-windows", std::slice::from_ref(&code), &[]);
        fixture.sample("spare-windows", 52);
        let fallback = coordinator.collect(&target, &template).await;
        assert_eq!(
            fallback["source"], "Verified quota on Windows (fallback)",
            "{fallback}"
        );
        assert_eq!(fallback["windows"][0]["usedPercent"], 52.0, "{fallback}");
        assert!(fallback.get("claudeDesktop").is_none(), "{fallback}");
    }

    #[tokio::test]
    async fn only_the_desktop_profile_really_read_clears_its_step() {
        let dir = tempfile::tempdir().expect("ccs");
        let root = dir.path().canonicalize().expect("ccs");
        let (fixture, mut target, template) = windows_claude_setup(&root);
        target.account_id = "claude:work".into();
        target.primary_sources[0].host.ssh_host = Some("owner-windows".into());
        target.primary_sources[0].selector = "claude-desktop-profile:work".into();
        target.primary_sources[0].claude_profile =
            Some(json!({"id":"work","email":"owner@example.test"}));
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        let profile = json!({"id":"work","email":"owner@example.test","windows":{}});
        let checked_at =
            aac_num::ecma::to_iso_string(1_796_220_000_000_i64 - 60_000).expect("checked time");
        let step_is_kept = |read: &Value| {
            let row = crate::account_usage::rows::claude(
                &profile,
                crate::account_usage::Desktop::Windows,
                Some(read),
                None,
            )
            .expect("row");
            let machines = serde_json::Map::from_iter([(
                "windows".to_owned(),
                json!([{"name":"Claude Desktop work","provider":"claude",
                    "email":"owner@example.test","machine":"windows","state":"unavailable",
                    "checkedAt":checked_at,
                    "error":aac_core::signin::CLAUDE_DESKTOP_UNREADABLE_STEP}]),
            )]);
            crate::public_auth::native_owners::drop_accounted_desktop_rows(machines, &[row])
                ["windows"]
                .as_array()
                .expect("rows")
                .len()
                == 1
        };
        let work =
            windows_claude_candidate("1", &["claude-desktop-profile:work", "claude-profile:work"]);
        fixture.inventory("owner-windows", std::slice::from_ref(&work), &[]);
        fixture.sample("owner-windows", 30);
        let own = coordinator.collect(&target, &template).await;
        assert_eq!(own["status"], "ok", "{own}");
        assert_eq!(
            own["claudeDesktop"],
            json!({"host":"windows","profiles":["work"]}),
            "{own}"
        );
        assert!(
            !step_is_kept(&own),
            "own profile read clears its step: {own}"
        );

        fixture.advance();
        let other = windows_claude_candidate("3", &DEFAULT_ROOT);
        fixture.inventory(
            "owner-windows",
            std::slice::from_ref(&other),
            &["claude-desktop-profile:work", "claude-profile:work"],
        );
        fixture.sample("owner-windows", 52);
        let fallback = coordinator.collect(&target, &template).await;
        assert_eq!(fallback["status"], "ok", "{fallback}");
        assert_eq!(fallback["windows"][0]["usedPercent"], 52.0, "{fallback}");
        assert_eq!(
            fallback["claudeDesktop"],
            json!({"host":"windows","profiles":["default"]}),
            "{fallback}"
        );
        assert!(
            step_is_kept(&fallback),
            "the work profile was not read, yet its step is gone: {fallback}"
        );
    }

    #[tokio::test]
    async fn fresh_reading_after_unread_period_replaces_the_kept_reading() {
        let dir = tempfile::tempdir().expect("ccs");
        let (fixture, target, template) = windows_claude_setup(dir.path());
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        let first = saved_configured_reading(&fixture, &coordinator, &target, &template).await;

        fixture.advance();
        fixture.inventory("alexis-windows", &[], &DEFAULT_ROOT);
        let kept = coordinator.collect(&target, &template).await;
        assert_kept(&kept, &first, "unread");

        fixture.advance();
        fixture.inventory(
            "alexis-windows",
            &[windows_claude_candidate("1", &DEFAULT_ROOT)],
            &[],
        );
        fixture.sample("alexis-windows", 44);
        let fresh = coordinator.collect(&target, &template).await;
        assert_eq!(fresh["status"], "ok", "{fresh}");
        assert_eq!(fresh["windows"][0]["usedPercent"], 44.0);
        assert_eq!(fresh["source"], "Verified quota on Windows");
        assert_ne!(fresh["sampledAt"], first["sampledAt"]);
    }

    #[tokio::test]
    async fn fresh_peer_reading_beats_the_kept_cached_reading() {
        let dir = tempfile::tempdir().expect("ccs");
        let (fixture, target, template) = windows_claude_setup(dir.path());
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        let first = saved_configured_reading(&fixture, &coordinator, &target, &template).await;

        fixture.advance();
        fixture.inventory("alexis-windows", &[], &DEFAULT_ROOT);
        let kept = coordinator.collect(&target, &template).await;
        assert_kept(&kept, &first, "unread");

        fixture.advance();
        fixture.inventory(
            "spare-windows",
            &[windows_claude_candidate("6", &DEFAULT_ROOT)],
            &[],
        );
        fixture.sample("spare-windows", 52);
        let fresh = coordinator.collect(&target, &template).await;
        assert_eq!(fresh["status"], "ok", "{fresh}");
        assert_eq!(fresh["windows"][0]["usedPercent"], 52.0);
        assert_eq!(fresh["source"], "Verified quota on Windows (fallback)");
    }

    #[tokio::test]
    async fn only_the_configured_selector_decides_unread_in_the_fix2_recheck_probes() {
        struct Probe {
            label: &'static str,
            unread: &'static [&'static str],
            sign_in: &'static [&'static str],
            spare_holds_old_account: bool,
            kept: bool,
        }
        const SIGNED_OUT: [&str; 2] = [CONFIGURED, "claude-profile:default"];
        const WILDCARD_GAP: [&str; 2] = ["claude-code-instances:*", "claude-profile:*"];
        const WILDCARD_AND_ALIAS_GAP: [&str; 3] = [
            "claude-code-instances:*",
            "claude-profile:*",
            "claude-profile:default",
        ];
        fn cleared(
            label: &'static str,
            unread: &'static [&'static str],
            sign_in: &'static [&'static str],
            spare_holds_old_account: bool,
        ) -> Probe {
            Probe {
                label,
                unread,
                sign_in,
                spare_holds_old_account,
                kept: false,
            }
        }
        let probes = [
            cleared("p1", &CODE_LOGIN, &SIGNED_OUT, false),
            cleared("p2", &WILDCARD_GAP, &SIGNED_OUT, false),
            cleared("p3", &WILDCARD_AND_ALIAS_GAP, &SIGNED_OUT, false),
            cleared("p4", &CODE_LOGIN, &[], false),
            cleared("p5", &CODE_LOGIN, &[], true),
            Probe {
                label: "p6",
                unread: &DEFAULT_ROOT,
                sign_in: &[],
                spare_holds_old_account: false,
                kept: true,
            },
        ];
        for Probe {
            label,
            unread,
            sign_in,
            spare_holds_old_account,
            kept,
        } in probes
        {
            let dir = tempfile::tempdir().expect("ccs");
            let (fixture, target, template) = windows_claude_setup(dir.path());
            let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
            let first = saved_configured_reading(&fixture, &coordinator, &target, &template).await;

            fixture.advance();
            fixture.reply(
                "alexis-windows",
                "inventory",
                json!({"version":1,"action":"inventory","candidates":[],
                    "incompleteSelectors":unread,"signInNeededSelectors":sign_in}),
            );
            if spare_holds_old_account {
                fixture.inventory(
                    "spare-windows",
                    &[windows_claude_candidate("6", &DEFAULT_ROOT)],
                    &[],
                );
                fixture.sample("spare-windows", 61);
            }
            let row = coordinator.collect(&target, &template).await;
            if kept {
                assert_kept(&row, &first, label);
                assert_eq!(
                    held_key(&coordinator, &target),
                    Some("a".repeat(64)),
                    "{label}"
                );
            } else {
                assert_cleared(&row, label);
                assert_eq!(held_key(&coordinator, &target), None, "{label}");
            }
        }
    }

    #[tokio::test]
    async fn sibling_on_the_unread_alias_cannot_replace_the_configured_store() {
        let dir = tempfile::tempdir().expect("ccs");
        let (fixture, target, template) = windows_claude_setup(dir.path());
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        let first = saved_configured_reading(&fixture, &coordinator, &target, &template).await;

        fixture.advance();
        let sibling = claude_candidate("7", &DEFAULT_ROOT, "b", None);
        fixture.inventory(
            "alexis-windows",
            std::slice::from_ref(&sibling),
            &DEFAULT_ROOT,
        );
        fixture.sample_as(
            "alexis-windows",
            90,
            fixture.now(),
            "ok",
            "sibling@example.test",
        );
        let kept = coordinator.collect(&target, &template).await;
        assert_kept(&kept, &first, "sibling on the unread alias");
        assert_eq!(held_key(&coordinator, &target), Some("a".repeat(64)));
        assert_eq!(
            *fixture.collect_calls.lock().expect("calls"),
            ["alexis-windows"]
        );

        fixture.advance();
        let same_account = claude_candidate("8", &DEFAULT_ROOT, "a", None);
        fixture.inventory("alexis-windows", &[sibling, same_account], &DEFAULT_ROOT);
        fixture.sample("alexis-windows", 33);
        let served = coordinator.collect(&target, &template).await;
        assert_eq!(served["status"], "ok", "{served}");
        assert_eq!(served["windows"][0]["usedPercent"], 33.0);
        assert_eq!(served["source"], "Verified quota on Windows", "{served}");
    }

    #[tokio::test]
    async fn sibling_on_the_unread_alias_leaves_the_held_account_to_a_verified_peer() {
        let dir = tempfile::tempdir().expect("ccs");
        let (fixture, target, template) = windows_claude_setup(dir.path());
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        saved_configured_reading(&fixture, &coordinator, &target, &template).await;

        fixture.advance();
        fixture.inventory(
            "alexis-windows",
            &[claude_candidate("7", &DEFAULT_ROOT, "b", None)],
            &DEFAULT_ROOT,
        );
        fixture.sample_as(
            "alexis-windows",
            90,
            fixture.now(),
            "ok",
            "sibling@example.test",
        );
        fixture.inventory(
            "spare-windows",
            &[windows_claude_candidate("6", &DEFAULT_ROOT)],
            &[],
        );
        fixture.sample("spare-windows", 52);
        let fresh = coordinator.collect(&target, &template).await;
        assert_eq!(fresh["status"], "ok", "{fresh}");
        assert_eq!(fresh["windows"][0]["usedPercent"], 52.0);
        assert_eq!(fresh["source"], "Verified quota on Windows (fallback)");
        assert_eq!(held_key(&coordinator, &target), Some("a".repeat(64)));
    }

    #[tokio::test]
    async fn sibling_on_a_cleanly_read_configured_selector_clears_the_reading() {
        let dir = tempfile::tempdir().expect("ccs");
        let (fixture, target, template) = windows_claude_setup(dir.path());
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        saved_configured_reading(&fixture, &coordinator, &target, &template).await;

        fixture.advance();
        fixture.inventory(
            "alexis-windows",
            &[claude_candidate("7", &DEFAULT_ROOT, "b", None)],
            &["claude-profile:default"],
        );
        fixture.sample_as(
            "alexis-windows",
            90,
            fixture.now(),
            "ok",
            "sibling@example.test",
        );
        let cleared = coordinator.collect(&target, &template).await;
        assert_cleared(
            &cleared,
            "configured store read cleanly, no configured candidate",
        );
        assert_eq!(held_key(&coordinator, &target), None);
    }

    #[tokio::test]
    async fn configured_store_is_read_while_a_sibling_marks_the_alias_unread() {
        let dir = tempfile::tempdir().expect("ccs");
        let (fixture, target, template) = windows_claude_setup(dir.path());
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        saved_configured_reading(&fixture, &coordinator, &target, &template).await;

        fixture.advance();
        fixture.inventory(
            "alexis-windows",
            &[windows_claude_candidate("1", &DEFAULT_ROOT)],
            &DEFAULT_ROOT,
        );
        fixture.sample("alexis-windows", 33);
        let same = coordinator.collect(&target, &template).await;
        assert_eq!(same["status"], "ok", "{same}");
        assert_eq!(same["windows"][0]["usedPercent"], 33.0);

        fixture.advance();
        let switched = claude_candidate("5", &DEFAULT_ROOT, "e", Some("owner@example.test"));
        fixture.inventory(
            "alexis-windows",
            std::slice::from_ref(&switched),
            &DEFAULT_ROOT,
        );
        fixture.inventory(
            "spare-windows",
            &[windows_claude_candidate("6", &DEFAULT_ROOT)],
            &[],
        );
        fixture.sample("alexis-windows", 44);
        fixture.sample("spare-windows", 61);
        let second = coordinator.collect(&target, &template).await;
        assert_eq!(second["status"], "ok", "{second}");
        assert_eq!(second["windows"][0]["usedPercent"], 44.0);
        assert_eq!(second["source"], "Verified quota on Windows", "{second}");
        assert_eq!(held_key(&coordinator, &target), Some("e".repeat(64)));

        fixture.advance();
        fixture.sample("alexis-windows", 45);
        let third = coordinator.collect(&target, &template).await;
        assert_eq!(third["status"], "ok", "{third}");
        assert_eq!(third["windows"][0]["usedPercent"], 45.0);

        fixture.advance();
        fixture.inventory(
            "alexis-windows",
            &[claude_candidate(
                "9",
                &DEFAULT_ROOT,
                "f",
                Some("owner@example.test"),
            )],
            &DEFAULT_ROOT,
        );
        fixture.reply(
            "alexis-windows",
            "collect",
            json!({"version":1,"action":"collect","sample":null,"failureCode":"identity_mismatch"}),
        );
        let mismatch = coordinator.collect(&target, &template).await;
        assert_cleared(&mismatch, "switched store answers identity_mismatch");
        assert_eq!(held_key(&coordinator, &target), None);
    }

    #[tokio::test]
    async fn desktop_login_on_the_shared_alias_keeps_a_code_fallback_reading() {
        let dir = tempfile::tempdir().expect("ccs");
        let (fixture, target, template) = windows_claude_setup(dir.path());
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        saved_configured_reading(&fixture, &coordinator, &target, &template).await;

        fixture.advance();
        fixture.inventory("alexis-windows", &[], &DEFAULT_ROOT);
        fixture.inventory(
            "spare-windows",
            &[windows_claude_candidate("3", &CODE_LOGIN)],
            &[],
        );
        fixture.sample("spare-windows", 61);
        let fallback = coordinator.collect(&target, &template).await;
        assert_eq!(fallback["status"], "ok", "{fallback}");
        assert_eq!(fallback["source"], "Verified quota on Windows (fallback)");

        fixture.advance();
        fixture.inventory(
            "spare-windows",
            &[claude_candidate(
                "8",
                &DEFAULT_ROOT,
                "d",
                Some("different@example.test"),
            )],
            &[],
        );
        let kept = coordinator.collect(&target, &template).await;
        assert_eq!(kept["status"], "cached", "{kept}");
        assert_eq!(kept["windows"][0]["usedPercent"], 61.0);
        assert_eq!(kept["sampledAt"], fallback["sampledAt"]);
        assert_eq!(held_key(&coordinator, &target), Some("a".repeat(64)));
    }

    #[tokio::test]
    async fn code_login_on_the_shared_alias_keeps_a_desktop_fallback_reading() {
        let dir = tempfile::tempdir().expect("ccs");
        let (fixture, target, template) = windows_claude_setup(dir.path());
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        saved_configured_reading(&fixture, &coordinator, &target, &template).await;

        fixture.advance();
        fixture.inventory("alexis-windows", &[], &DEFAULT_ROOT);
        fixture.inventory(
            "spare-windows",
            &[windows_claude_candidate("6", &DEFAULT_ROOT)],
            &[],
        );
        fixture.sample("spare-windows", 52);
        let fallback = coordinator.collect(&target, &template).await;
        assert_eq!(fallback["status"], "ok", "{fallback}");
        assert_eq!(fallback["windows"][0]["usedPercent"], 52.0);

        fixture.advance();
        fixture.inventory(
            "spare-windows",
            &[claude_candidate(
                "9",
                &CODE_LOGIN,
                "d",
                Some("different@example.test"),
            )],
            &[],
        );
        let kept = coordinator.collect(&target, &template).await;
        assert_eq!(kept["status"], "cached", "{kept}");
        assert_eq!(kept["windows"][0]["usedPercent"], 52.0);
        assert_eq!(kept["sampledAt"], fallback["sampledAt"]);
        assert_eq!(held_key(&coordinator, &target), Some("a".repeat(64)));
    }

    #[tokio::test]
    async fn fallback_store_switch_waits_for_the_configured_profile_to_decide() {
        let dir = tempfile::tempdir().expect("ccs");
        let (fixture, target, template) = windows_claude_setup(dir.path());
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        saved_configured_reading(&fixture, &coordinator, &target, &template).await;

        fixture.advance();
        fixture.inventory("alexis-windows", &[], &DEFAULT_ROOT);
        fixture.inventory(
            "spare-windows",
            &[windows_claude_candidate("3", &CODE_LOGIN)],
            &[],
        );
        fixture.sample("spare-windows", 61);
        let fallback = coordinator.collect(&target, &template).await;
        assert_eq!(fallback["source"], "Verified quota on Windows (fallback)");

        for (label, spare) in [
            (
                "Code store switched, unrelated Desktop gap",
                json!({"version":1,"action":"inventory",
                    "candidates":[claude_candidate("3", &CODE_LOGIN, "d", Some("different@example.test"))],
                    "incompleteSelectors":["claude-desktop-profile:*"]}),
            ),
            (
                "spare Desktop store switched, configured email",
                json!({"version":1,"action":"inventory",
                    "candidates":[claude_candidate("5", &DEFAULT_ROOT, "d", Some("owner@example.test"))],
                    "incompleteSelectors":[]}),
            ),
        ] {
            fixture.advance();
            fixture.reply("spare-windows", "inventory", spare);
            let kept = coordinator.collect(&target, &template).await;
            assert_eq!(kept["status"], "cached", "{label}: {kept}");
            assert_eq!(kept["windows"][0]["usedPercent"], 61.0, "{label}");
            assert_eq!(kept["sampledAt"], fallback["sampledAt"], "{label}");
            assert_eq!(
                held_key(&coordinator, &target),
                Some("a".repeat(64)),
                "{label}"
            );
        }

        fixture.advance();
        fixture.inventory("spare-windows", &[], &[]);
        fixture.inventory(
            "alexis-windows",
            &[claude_candidate(
                "9",
                &DEFAULT_ROOT,
                "d",
                Some("owner@example.test"),
            )],
            &[],
        );
        fixture.sample_as(
            "alexis-windows",
            70,
            fixture.now(),
            "ok",
            "replacement@example.test",
        );
        let cleared = coordinator.collect(&target, &template).await;
        assert_cleared(
            &cleared,
            "configured store read cleanly with another account",
        );
        assert_eq!(held_key(&coordinator, &target), None);
    }

    #[tokio::test]
    async fn peer_reading_from_a_slower_clock_replaces_the_kept_reading() {
        let dir = tempfile::tempdir().expect("ccs");
        let (fixture, target, template) = windows_claude_setup(dir.path());
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        let t0 = fixture.now();
        let iso = |ms: f64| aac_num::ecma::to_iso_string(ms as i64).expect("iso");
        fixture.inventory(
            "alexis-windows",
            &[windows_claude_candidate("1", &DEFAULT_ROOT)],
            &[],
        );
        fixture.sample_as(
            "alexis-windows",
            30,
            t0 + 240_000.0,
            "ok",
            "owner@example.test",
        );
        let saved = coordinator.collect(&target, &template).await;
        assert_eq!(saved["status"], "ok", "{saved}");
        assert_eq!(saved["sampledAt"], iso(t0 + 240_000.0));

        fixture.advance_by(450_000.0);
        fixture.inventory("alexis-windows", &[], &DEFAULT_ROOT);
        let kept = coordinator.collect(&target, &template).await;
        assert_kept(&kept, &saved, "unread at T+7m30s");

        fixture.advance_by(30_000.0);
        fixture.inventory(
            "spare-windows",
            &[windows_claude_candidate("6", &DEFAULT_ROOT)],
            &[],
        );
        fixture.sample_as(
            "spare-windows",
            52,
            t0 + 180_000.0,
            "cached",
            "owner@example.test",
        );
        let older_cached = coordinator.collect(&target, &template).await;
        assert_kept(&older_cached, &saved, "an older non-ok peer sample");

        fixture.advance_by(30_000.0);
        fixture.sample_as(
            "spare-windows",
            52,
            t0 + 210_000.0,
            "ok",
            "owner@example.test",
        );
        let fresh = coordinator.collect(&target, &template).await;
        assert_eq!(fresh["status"], "ok", "{fresh}");
        assert_eq!(fresh["windows"][0]["usedPercent"], 52.0);
        assert_eq!(fresh["sampledAt"], iso(t0 + 210_000.0));
        assert_eq!(fresh["fetchedAt"], iso(t0 + 210_000.0));
        assert_eq!(fresh["source"], "Verified quota on Windows (fallback)");
    }

    #[test]
    fn parse_reading_and_project_carry_allowlisted_reset_ineligible_reason() {
        let now = 1_791_979_200_000.0;
        let at = aac_num::ecma::to_iso_string(now as i64).expect("iso time");
        for (raw, expected) in [
            ("surface", Some("surface")),
            ("cli_version", Some("cli_version")),
            ("other", Some("other")),
            ("provider secret", None),
        ] {
            let reading = parse_reading(
                &json!({
                    "status":"ok", "sampledAt":at, "fetchedAt":at,
                    "windows":[{"key":"seven_day","label":"Weekly usage","usedPercent":10}],
                    "optionalExtras":{"resetCredits":"unavailable","prepaidBalance":"ok"},
                    "resetIneligibleReason":raw
                }),
                now,
            )
            .expect("reading");
            let serialized = reading.value();
            assert_eq!(
                serialized
                    .get("resetIneligibleReason")
                    .and_then(Value::as_str),
                expected,
                "raw={raw}"
            );
            let stripped = contract::strip_claude_extras(&reading).value();
            assert!(stripped.get("resetIneligibleReason").is_none());
        }
    }

    struct Refused {
        now: f64,
        reply: Option<Value>,
    }

    struct Refusing(Arc<Mutex<Refused>>);

    impl FailoverDeps for Refusing {
        fn transport<'a>(
            &'a self,
            _host: &'a UsageHost,
            request: &'a Value,
        ) -> Pin<Box<dyn Future<Output = Result<Value, ()>> + Send + 'a>> {
            let state = Arc::clone(&self.0);
            let request = request.clone();
            Box::pin(async move {
                let fixture = state.lock().unwrap_or_else(|e| e.into_inner());
                if request["action"] == "inventory" {
                    return Ok(json!({
                        "version":1,"action":"inventory",
                        "candidates":[{
                            "locator":"1".repeat(64),
                            "selectors":["aac-key:2e034ec2"],
                            "revision":"2".repeat(64),
                            "identity":{"kind":"opencode-go-key","key":"a".repeat(64)},
                            "email":Value::Null,"plan":Value::Null
                        }]
                    }));
                }
                let Some(reply) = fixture.reply.clone() else {
                    let at = aac_num::ecma::to_iso_string(fixture.now as i64).expect("iso");
                    return Ok(json!({
                        "version":1,"action":"collect","candidate":request["candidate"].clone(),
                        "failureCode":Value::Null,
                        "sample":{"status":"ok","sampledAt":at,"fetchedAt":at,
                            "windows":[{"key":"monthly","label":"Monthly","usedPercent":42}]}
                    }));
                };
                let mut reply = reply;
                reply["candidate"] = request["candidate"].clone();
                Ok(reply)
            })
        }
        fn hosts<'a>(&'a self) -> Pin<Box<dyn Future<Output = Vec<UsageHost>> + Send + 'a>> {
            Box::pin(async { Vec::new() })
        }
        fn now(&self) -> f64 {
            self.0.lock().unwrap_or_else(|e| e.into_inner()).now
        }
    }

    const REFUSED_KEY_REPLIES: &str =
        include_str!("../../../../tests/fixtures/refused-key-replies.json");

    fn refused_key_replies() -> Value {
        serde_json::from_str(REFUSED_KEY_REPLIES).expect("the shared replies")
    }

    fn refused_key_reply(case: &str) -> Value {
        refused_key_replies()[case].clone()
    }

    #[tokio::test]
    async fn rev2_the_shared_refused_key_replies_read_as_their_word_and_their_badge_on_the_row() {
        const LOGIN: &str = "Sign in again on the configured source to refresh usage.";
        const EXPIRED_OPENCODE: &str =
            "This key has expired; make a new one and replace it in OpenCode.";
        const KEY_BADGE: &str = "New key needed";
        for (case, reply) in refused_key_replies().as_object().expect("cases").iter() {
            let dir = tempfile::tempdir().expect("account root");
            let state = Arc::new(Mutex::new(Refused {
                now: 1_791_979_200_000.0,
                reply: Some(reply.clone()),
            }));
            let coordinator = FailoverCoordinator::new(
                Arc::new(Refusing(Arc::clone(&state))),
                collection_owners(),
            );
            let target = peek_target(dir.path().to_owned());
            let template = json!({
                "id": "opencode-go:acct:2e034ec2", "provider": "opencode-go",
                "providerLabel": "OpenCode Go", "label": "Key 2e034ec2",
                "platform": "ubuntu", "status": "unavailable", "email": Value::Null,
                "windows": []
            });
            let row = coordinator.collect(&target, &template).await;
            let expired = reply["refusedCredentialExpired"] == json!(true);
            let expected = match (reply["refusedCredential"].as_str(), expired) {
                (Some("opencode_key"), true) => EXPIRED_OPENCODE,
                (word, _) => word
                    .and_then(aac_core::usage_words::refusal_sentence)
                    .unwrap_or(LOGIN),
            };
            let badge = match reply["refusedCredential"].as_str() {
                Some("settings_key" | "opencode_key" | "omp_key" | "environment_key") => {
                    json!(KEY_BADGE)
                }
                _ => Value::Null,
            };
            assert_eq!(row["status"], "needs_sign_in", "{case}: {row}");
            assert_eq!(row["message"], expected, "{case}: {row}");
            assert_eq!(
                row.get("badge").cloned().unwrap_or(Value::Null),
                badge,
                "{case}: {row}"
            );
        }
    }

    fn write_private_file(home: &Path, relative: &str, bytes: &[u8]) {
        let path = home.join(relative);
        let parent = path.parent().expect("a parent folder");
        std::fs::create_dir_all(parent).expect("a folder");
        std::fs::write(&path, bytes).expect("a file");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
                .expect("a private file");
            let mut folder = Some(parent.to_path_buf());
            while let Some(current) = folder {
                if !current.starts_with(home) || current == home {
                    break;
                }
                std::fs::set_permissions(&current, std::fs::Permissions::from_mode(0o700))
                    .expect("a private folder");
                folder = current.parent().map(Path::to_path_buf);
            }
        }
    }

    fn stand_in_refusal(body: &'static str) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("address");
        std::thread::spawn(move || {
            let Ok((mut socket, _)) = listener.accept() else {
                return;
            };
            let mut request = [0u8; 4096];
            let _ = socket.read(&mut request);
            let answer = format!(
                "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(answer.as_bytes());
            let _ = socket.flush();
        });
        format!("http://{address}/usage")
    }

    fn refused_answer(url: &str) -> (u16, Vec<u8>) {
        let rest = url.strip_prefix("http://").expect("a stand-in address");
        let (authority, path) = match rest.split_once('/') {
            Some((authority, path)) => (authority, format!("/{path}")),
            None => (rest, "/".to_owned()),
        };
        let mut socket = std::net::TcpStream::connect(authority).expect("connect");
        socket
            .write_all(format!("GET {path} HTTP/1.1\r\nHost: {authority}\r\n\r\n").as_bytes())
            .expect("request");
        let mut raw = Vec::new();
        socket.read_to_end(&mut raw).expect("answer");
        let split = raw
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("headers");
        let head = String::from_utf8_lossy(&raw[..split]).into_owned();
        let status = head
            .split_whitespace()
            .nth(1)
            .and_then(|code| code.parse().ok())
            .expect("a status");
        (status, raw[split + 4..].to_vec())
    }

    struct PlanReplay(CollectionError);

    impl PlanTransport for PlanReplay {
        fn request<'a>(
            &'a self,
            _url: &'a str,
            _headers: &'a [(String, String)],
            _body: Option<&'a [u8]>,
            _text: bool,
        ) -> Pin<Box<dyn Future<Output = Result<PlanHttpBody, CollectionError>> + Send + 'a>>
        {
            Box::pin(async move { Err(self.0.clone()) })
        }
    }

    #[tokio::test]
    async fn a_stand_in_403_entitlement_answer_reaches_the_page_sentence_through_the_collector() {
        let body = r#"{"type":"error","error":{"type":"EntitlementError","message":"OpenCode Go subscription required."}}"#;
        let url = stand_in_refusal(body);
        let (status, raw) = refused_answer(&url);
        assert_eq!(status, 403);
        let words = aac_agent::refusal(aac_agent::OPENCODE_GO_URL, status, &raw)
            .expect("the stand-in's 403 is a refusal");
        assert_eq!(words.failure_code, Some("inactive_subscription"));
        assert_eq!(words.status, "error");

        let dir = tempfile::tempdir().expect("home");
        let home = dir.path().canonicalize().expect("canonical home");
        write_private_file(
            &home,
            ".local/share/opencode/auth.json",
            json!({"opencode-go": {"type": "api", "key": "sk-opencode-go-fixture-cccccccc"}})
                .to_string()
                .as_bytes(),
        );
        let mut vars = BTreeMap::new();
        vars.insert(
            "XDG_CONFIG_HOME".to_owned(),
            home.join(".config").to_string_lossy().into_owned(),
        );
        let env = AdditionalEnv {
            env_vars: Some(&vars),
            ..Default::default()
        };
        let inventory = inventory_with("opencode-go", &home, "ubuntu", None, &env);
        let candidate = inventory
            .candidates
            .first()
            .cloned()
            .expect("the key auth.json holds");
        assert_eq!(candidate["selectors"][0], "discover");

        let replay = PlanReplay(aac_agent::failover_additional::CollectionError {
            credential_rejected: words.credential_rejected,
            credential_expired: false,
            status: words.status,
            message: words.message,
            failure_code: words.failure_code,
            retry_after: words.retry_after.then_some(60.0),
        });
        let reply = collect_with(
            &candidate,
            &home,
            "ubuntu",
            None,
            &AdditionalEnv {
                env_vars: Some(&vars),
                plan_transport: Some(&replay),
                ..Default::default()
            },
        )
        .await;
        assert_eq!(reply["failureCode"], "inactive_subscription", "{reply}");
        assert_eq!(reply["sample"], Value::Null, "{reply}");

        let mut reply = reply;
        reply["version"] = json!(1);
        reply["action"] = json!("collect");
        let state = Arc::new(Mutex::new(Refused {
            now: 1_791_979_200_000.0,
            reply: Some(reply),
        }));
        let ccs = tempfile::tempdir().expect("account root");
        let coordinator =
            FailoverCoordinator::new(Arc::new(Refusing(Arc::clone(&state))), collection_owners());
        let target = peek_target(ccs.path().to_path_buf());
        let template = json!({
            "id": "opencode-go:acct:2e034ec2", "provider": "opencode-go",
            "providerLabel": "OpenCode Go", "label": "OpenCode Go key",
            "platform": "ubuntu", "status": "unavailable", "email": Value::Null,
            "windows": []
        });
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(row["status"], "unavailable", "{row}");
        assert_eq!(row["windows"], json!([]), "no number is invented: {row}");
        assert_eq!(
            row["message"], "The configured account subscription is inactive.",
            "{row}"
        );
        assert_eq!(
            row["message"], words.message,
            "one sentence, wherever it is produced"
        );
    }

    fn answer_with_code(code: &str) -> Value {
        json!({"version":1,"action":"collect","sample":Value::Null,"failureCode":code})
    }

    #[tokio::test]
    async fn rev1_c_the_words_follow_each_next_answer_and_survive_a_restart() {
        const KEY: &str = "The provider no longer accepts this key; replace it on this account.";
        const LOGIN: &str = "Sign in again on the configured source to refresh usage.";
        const ENDED: &str = "The configured account subscription is inactive.";
        const BADGE: &str = "New key needed";
        let dir = tempfile::tempdir().expect("account root");
        let state = Arc::new(Mutex::new(Refused {
            now: 1_791_979_200_000.0,
            reply: None,
        }));
        let fresh = || {
            FailoverCoordinator::new(Arc::new(Refusing(Arc::clone(&state))), collection_owners())
        };
        let coordinator = fresh();
        let target = peek_target(dir.path().to_owned());
        let template = json!({
            "id": "opencode-go:acct:2e034ec2", "provider": "opencode-go",
            "providerLabel": "OpenCode Go", "label": "Key 2e034ec2",
            "platform": "ubuntu", "status": "unavailable", "email": Value::Null,
            "windows": []
        });
        let next = |reply: Option<Value>| {
            let mut held = state.lock().unwrap_or_else(|e| e.into_inner());
            held.now += 3_600_000.0;
            held.reply = reply;
        };
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(row["status"], "ok", "{row}");
        next(Some(answer_with_code("inactive_subscription")));
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(row["status"], "unavailable", "{row}");
        assert_eq!(row["message"], ENDED, "{row}");
        assert_eq!(row["windows"][0]["status"], "cached", "{row}");
        next(None);
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(row["status"], "ok", "{row}");
        assert_eq!(row["message"], Value::Null, "{row}");
        next(Some(answer_with_code("provider_error")));
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(row["status"], "cached", "{row}");
        assert_ne!(row["message"], ENDED, "{row}");
        next(Some(refused_key_reply("a_settings_key_refused_with_401")));
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(row["message"], KEY, "{row}");
        assert_eq!(row["status"], "needs_sign_in", "on a kept reading: {row}");
        assert_eq!(row["badge"], BADGE, "on a kept reading: {row}");
        let restarted = fresh();
        let row = restarted.collect(&target, &template).await;
        assert_eq!(row["message"], KEY, "after a restart: {row}");
        assert_eq!(row["badge"], BADGE, "after a restart: {row}");
        next(None);
        let row = restarted.collect(&target, &template).await;
        assert_eq!(row["status"], "ok", "{row}");
        assert_eq!(row["message"], Value::Null, "{row}");
        assert_eq!(
            row.get("badge").cloned().unwrap_or(Value::Null),
            Value::Null,
            "with the first good reading: {row}"
        );
        next(Some(refused_key_reply("a_403_without_an_ended_plan")));
        let row = restarted.collect(&target, &template).await;
        assert_eq!(
            row["message"], LOGIN,
            "an older agent after a newer one: {row}"
        );
    }

    #[tokio::test]
    async fn a_source_read_without_a_login_leaves_the_row_without_numbers() {
        #[derive(Default)]
        struct Fixture {
            now: f64,
            inventories: HashMap<String, Value>,
            collects: HashMap<String, Value>,
        }
        struct Deps(Arc<Mutex<Fixture>>);
        impl FailoverDeps for Deps {
            fn transport<'a>(
                &'a self,
                _host: &'a UsageHost,
                request: &'a Value,
            ) -> Pin<Box<dyn Future<Output = Result<Value, ()>> + Send + 'a>> {
                let state = Arc::clone(&self.0);
                let request = request.clone();
                Box::pin(async move {
                    let s = state.lock().unwrap_or_else(|e| e.into_inner());
                    let provider = request["provider"].as_str().unwrap_or("").to_owned();
                    let reply = if request["action"] == "inventory" {
                        s.inventories.get(&provider).cloned()
                    } else {
                        s.collects.get(&provider).cloned()
                    };
                    let mut reply = reply.unwrap_or_else(
                        || json!({"version":1,"action":"inventory","candidates":[]}),
                    );
                    if request["action"] == "collect" && reply.get("candidate").is_none() {
                        reply["candidate"] = request["candidate"].clone();
                    }
                    Ok(reply)
                })
            }
            fn hosts<'a>(&'a self) -> Pin<Box<dyn Future<Output = Vec<UsageHost>> + Send + 'a>> {
                Box::pin(async { Vec::new() })
            }
            fn now(&self) -> f64 {
                self.0.lock().unwrap_or_else(|e| e.into_inner()).now
            }
        }

        let dir = tempfile::tempdir().expect("account root");
        let start = 1_796_220_000_000_i64;
        let at = aac_num::ecma::to_iso_string(start).expect("iso");
        let confirmed = json!({"version":1,"action":"inventory","candidates":[{
            "locator": "1".repeat(64),
            "selectors": ["discover"],
            "revision": "2".repeat(64),
            "identity": {"kind": "antigravity-subject", "key": "a".repeat(64)},
            "email": "person@example.test"
        }]});
        let missing = json!({"version":1,"action":"inventory","candidates":[]});
        let incomplete = json!({"version":1,"action":"inventory","candidates":[],"incompleteSelectors":["discover"]});
        let reading = json!({"version":1,"action":"collect","sample":{
            "status": "ok", "email": "person@example.test", "sampledAt": at, "fetchedAt": at,
            "windows": [{
                "key": "gemini-5h", "label": "5-Hour Limit Remaining",
                "usedPercent": 25.0, "remainingPercent": 75.0,
                "resetAt": at, "windowMinutes": 300
            }]
        }});
        let other_reading = json!({"version":1,"action":"collect","sample":{
            "status": "ok", "sampledAt": at, "fetchedAt": at,
            "windows": [{"key": "five_hour", "label": "5-hour", "usedPercent": 31.0}]
        }});
        let state = Arc::new(Mutex::new(Fixture {
            now: start as f64,
            inventories: HashMap::from([
                ("antigravity".to_owned(), confirmed),
                (
                    "zai".to_owned(),
                    json!({"version":1,"action":"inventory","candidates":[{
                        "locator": "4".repeat(64),
                        "selectors": ["discover"],
                        "revision": "2".repeat(64),
                        "identity": {"kind": "zai-credential", "key": "b".repeat(64)},
                        "email": null,
                        "plan": null
                    }]}),
                ),
            ]),
            collects: HashMap::from([
                ("antigravity".to_owned(), reading),
                ("zai".to_owned(), other_reading),
            ]),
        }));
        let coordinator =
            FailoverCoordinator::new(Arc::new(Deps(state.clone())), collection_owners());
        let source = crate::account_usage::sources::Source {
            id: "antigravity:usage".into(),
            provider: "antigravity".into(),
            platform: "ubuntu".into(),
            ssh_host: None,
            label: None,
            email: None,
            credential: crate::account_usage::sources::Credential::Discover,
            created_at: None,
            created_by: Some("migration".into()),
            discovered_key: None,
        };
        let template =
            crate::account_usage::rows::additional(&source, "ubuntu", "This computer", None);
        let target = UsageFailoverTarget {
            account_id: "antigravity:usage".into(),
            provider: "antigravity".into(),
            ccs_dir: dir.path().to_owned(),
            binding: r#"["antigravity:usage","antigravity","ubuntu",null,{"kind":"discover"}]"#
                .into(),
            primary_sources: vec![PrimarySource {
                host: UsageHost {
                    host: "ubuntu".into(),
                    platform: "ubuntu".into(),
                    ssh_host: None,
                },
                selector: "discover".into(),
                claude_profile: None,
            }],
            claude_desktop_cadence: false,
            expected_email: None,
            expected_identity: None,
        };
        let other = UsageFailoverTarget {
            account_id: "zai:usage".into(),
            provider: "zai".into(),
            ccs_dir: dir.path().to_owned(),
            binding: r#"["zai:usage","zai","ubuntu",null,{"kind":"discover"}]"#.into(),
            primary_sources: vec![PrimarySource {
                host: UsageHost {
                    host: "ubuntu".into(),
                    platform: "ubuntu".into(),
                    ssh_host: None,
                },
                selector: "discover".into(),
                claude_profile: None,
            }],
            claude_desktop_cadence: false,
            expected_email: None,
            expected_identity: None,
        };
        let other_template = json!({
            "id": "zai:usage", "provider": "zai", "platform": "ubuntu",
            "status": "unavailable", "email": null, "windows": []
        });

        let other_first = coordinator.collect(&other, &other_template).await;
        assert_eq!(
            other_first["windows"][0]["usedPercent"], 31.0,
            "another account's row reads its own numbers: {other_first}"
        );

        for (field, answer) in [("incomplete", incomplete), ("missing", missing)] {
            {
                let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
                s.now += 15.0 * 60_000.0;
                s.inventories.insert("antigravity".to_owned(), answer);
            }
            let row = coordinator.collect(&target, &template).await;
            assert!(
                row["windows"]
                    .as_array()
                    .is_none_or(|windows| windows.is_empty()),
                "{field}: a login the tool did not confirm leaves no numbers in the row: {row}"
            );
            assert_ne!(
                row["status"], "needs_sign_in",
                "{field}: an unconfirmed login is not a signed-out one: {row}"
            );
            assert_eq!(row["status"], "unavailable", "{field}: {row}");
            let other_row = coordinator.collect(&other, &other_template).await;
            assert_eq!(
                other_row["windows"][0]["usedPercent"], 31.0,
                "{field}: another account's row is untouched: {other_row}"
            );
        }
    }

    async fn discovered_of(answer: Value) -> Option<(usize, Vec<String>)> {
        struct Deps(Value);
        impl FailoverDeps for Deps {
            fn transport<'a>(
                &'a self,
                _host: &'a UsageHost,
                _request: &'a Value,
            ) -> Pin<Box<dyn Future<Output = Result<Value, ()>> + Send + 'a>> {
                Box::pin(async move { Ok(self.0.clone()) })
            }
            fn hosts<'a>(&'a self) -> Pin<Box<dyn Future<Output = Vec<UsageHost>> + Send + 'a>> {
                Box::pin(async { Vec::new() })
            }
            fn now(&self) -> f64 {
                1_796_220_000_000.0
            }
        }
        let dir = tempfile::tempdir().expect("account root");
        let coordinator = FailoverCoordinator::new(Arc::new(Deps(answer)), collection_owners());
        let target = UsageFailoverTarget {
            account_id: "antigravity:usage".into(),
            provider: "antigravity".into(),
            ccs_dir: dir.path().to_owned(),
            binding: r#"["antigravity:usage","antigravity","ubuntu",null,{"kind":"discover"}]"#
                .into(),
            primary_sources: vec![PrimarySource {
                host: UsageHost {
                    host: "ubuntu".into(),
                    platform: "ubuntu".into(),
                    ssh_host: None,
                },
                selector: "discover".into(),
                claude_profile: None,
            }],
            claude_desktop_cadence: false,
            expected_email: None,
            expected_identity: None,
        };
        coordinator
            .discovered_identities(&target, &[])
            .await
            .map(|discovered| {
                let selectors = discovered
                    .unread
                    .iter()
                    .map(|gap| gap.selector.clone())
                    .collect();
                (discovered.found.len(), selectors)
            })
    }

    #[tokio::test]
    async fn discovery_keeps_the_gap_when_the_tool_did_not_confirm_the_login() {
        let answer = json!({"version":1,"action":"inventory","candidates":[],"unconfirmedSelectors":["discover"]});
        assert_eq!(
            discovered_of(answer).await,
            Some((0, vec!["discover".to_owned()])),
            "a login the tool found but did not confirm is the gap discover, and a gap is no answer of none"
        );
    }

    #[tokio::test]
    async fn discovery_reads_a_read_of_no_login_as_none() {
        let answer = json!({"version":1,"action":"inventory","candidates":[]});
        assert_eq!(
            discovered_of(answer).await,
            Some((0, Vec::new())),
            "a read that found no login is a read of none, not an unread one"
        );
    }

    struct Sources {
        now: f64,
        candidates: Vec<Value>,
        replies: HashMap<String, Value>,
    }

    struct Answering(Arc<Mutex<Sources>>);

    impl FailoverDeps for Answering {
        fn transport<'a>(
            &'a self,
            _host: &'a UsageHost,
            request: &'a Value,
        ) -> Pin<Box<dyn Future<Output = Result<Value, ()>> + Send + 'a>> {
            let state = Arc::clone(&self.0);
            let request = request.clone();
            Box::pin(async move {
                let held = state.lock().unwrap_or_else(|e| e.into_inner());
                if request["action"] == "inventory" {
                    return Ok(json!({
                        "version":1,"action":"inventory","candidates":held.candidates
                    }));
                }
                let locator = request["candidate"]["locator"]
                    .as_str()
                    .unwrap_or("")
                    .to_owned();
                let Some(mut reply) = held.replies.get(&locator).cloned() else {
                    return Ok(answer_with_code("provider_error"));
                };
                reply["candidate"] = request["candidate"].clone();
                Ok(reply)
            })
        }
        fn hosts<'a>(&'a self) -> Pin<Box<dyn Future<Output = Vec<UsageHost>> + Send + 'a>> {
            Box::pin(async { Vec::new() })
        }
        fn now(&self) -> f64 {
            self.0.lock().unwrap_or_else(|e| e.into_inner()).now
        }
    }

    fn a_candidate(locator: &str, selector: &str, revision: &str) -> Value {
        json!({
            "locator": locator.repeat(64), "selectors": [selector],
            "revision": revision.repeat(64),
            "identity": {"kind": "opencode-go-key", "key": "a".repeat(64)},
            "email": Value::Null, "plan": Value::Null
        })
    }

    fn a_reading(now: f64) -> Value {
        let at = aac_num::ecma::to_iso_string(now as i64).expect("iso");
        json!({
            "version": 1, "action": "collect", "failureCode": Value::Null,
            "sample": {"status": "ok", "sampledAt": at, "fetchedAt": at,
                "windows": [{"key": "weekly", "label": "Weekly", "usedPercent": 16}]}
        })
    }

    fn refused_key_template() -> Value {
        json!({
            "id": "opencode-go:acct:2e034ec2", "provider": "opencode-go",
            "providerLabel": "OpenCode Go", "label": "Key 2e034ec2",
            "platform": "ubuntu", "status": "unavailable", "email": Value::Null,
            "windows": []
        })
    }

    #[tokio::test]
    async fn a_clean_reading_from_another_source_keeps_the_refused_keys_words() {
        const KEY: &str = "The provider no longer accepts this key; replace it on this account.";
        const BADGE: &str = "New key needed";
        let dir = tempfile::tempdir().expect("account root");
        let now = 1_795_280_400_000.0;
        let mut replies = HashMap::new();
        replies.insert(
            "1".repeat(64),
            refused_key_reply("a_settings_key_refused_with_401"),
        );
        replies.insert("3".repeat(64), a_reading(now));
        let state = Arc::new(Mutex::new(Sources {
            now,
            candidates: vec![
                a_candidate("1", "aac-key:2e034ec2", "2"),
                a_candidate("3", "discover", "2"),
            ],
            replies,
        }));
        let coordinator =
            FailoverCoordinator::new(Arc::new(Answering(Arc::clone(&state))), collection_owners());
        let target = peek_target(dir.path().to_owned());
        let row = coordinator.collect(&target, &refused_key_template()).await;
        assert_eq!(
            row["message"], KEY,
            "the refused key keeps its sentence: {row}"
        );
        assert_eq!(row["badge"], BADGE, "and its badge: {row}");
        assert_eq!(row["status"], "needs_sign_in", "{row}");
    }

    #[tokio::test]
    async fn the_refused_keys_own_source_reading_cleanly_ends_the_refusal() {
        const KEY: &str = "The provider no longer accepts this key; replace it on this account.";
        const BADGE: &str = "New key needed";
        let dir = tempfile::tempdir().expect("account root");
        let state = Arc::new(Mutex::new(Refused {
            now: 1_795_280_400_000.0,
            reply: Some(refused_key_reply("a_settings_key_refused_with_401")),
        }));
        let coordinator =
            FailoverCoordinator::new(Arc::new(Refusing(Arc::clone(&state))), collection_owners());
        let target = peek_target(dir.path().to_owned());
        let refused = coordinator.collect(&target, &refused_key_template()).await;
        assert_eq!(refused["message"], KEY, "{refused}");
        assert_eq!(refused["badge"], BADGE, "{refused}");
        {
            let mut held = state.lock().unwrap_or_else(|e| e.into_inner());
            held.now += 3_600_000.0;
            held.reply = None;
        }
        let row = coordinator.collect(&target, &refused_key_template()).await;
        assert_eq!(
            row.get("badge").cloned().unwrap_or(Value::Null),
            Value::Null,
            "the key works again, so nothing is refused: {row}"
        );
        assert_ne!(row["message"], json!(KEY), "{row}");
    }

    #[tokio::test]
    async fn a_new_key_does_not_inherit_the_refusal_of_the_one_it_replaced() {
        const KEY: &str = "The provider no longer accepts this key; replace it on this account.";
        const BADGE: &str = "New key needed";
        let dir = tempfile::tempdir().expect("account root");
        let now = 1_795_280_400_000.0;
        let mut replies = HashMap::new();
        replies.insert(
            "1".repeat(64),
            refused_key_reply("a_settings_key_refused_with_401"),
        );
        let state = Arc::new(Mutex::new(Sources {
            now,
            candidates: vec![a_candidate("1", "aac-key:2e034ec2", "2")],
            replies,
        }));
        let coordinator =
            FailoverCoordinator::new(Arc::new(Answering(Arc::clone(&state))), collection_owners());
        let target = peek_target(dir.path().to_owned());
        let refused = coordinator.collect(&target, &refused_key_template()).await;
        assert_eq!(refused["message"], KEY, "{refused}");
        assert_eq!(refused["badge"], BADGE, "{refused}");
        {
            let mut held = state.lock().unwrap_or_else(|e| e.into_inner());
            held.now += 3_600_000.0;
            held.candidates = vec![a_candidate("1", "aac-key:2e034ec2", "5")];
            held.replies
                .insert("1".repeat(64), answer_with_code("provider_error"));
        }
        let replaced = coordinator.collect(&target, &refused_key_template()).await;
        assert_eq!(
            replaced.get("badge").cloned().unwrap_or(Value::Null),
            Value::Null,
            "the key that was refused is gone, so no badge: {replaced}"
        );
        assert_ne!(replaced["message"], json!(KEY), "{replaced}");
    }

    #[tokio::test]
    async fn the_same_key_timing_out_keeps_the_refusal() {
        const KEY: &str = "The provider no longer accepts this key; replace it on this account.";
        const BADGE: &str = "New key needed";
        let dir = tempfile::tempdir().expect("account root");
        let state = Arc::new(Mutex::new(Refused {
            now: 1_795_280_400_000.0,
            reply: Some(refused_key_reply("a_settings_key_refused_with_401")),
        }));
        let coordinator =
            FailoverCoordinator::new(Arc::new(Refusing(Arc::clone(&state))), collection_owners());
        let target = peek_target(dir.path().to_owned());
        let refused = coordinator.collect(&target, &refused_key_template()).await;
        assert_eq!(refused["badge"], BADGE, "{refused}");
        {
            let mut held = state.lock().unwrap_or_else(|e| e.into_inner());
            held.now += 3_600_000.0;
            held.reply = Some(answer_with_code("provider_error"));
        }
        let row = coordinator.collect(&target, &refused_key_template()).await;
        assert_eq!(
            row["message"], KEY,
            "the key is still the one refused: {row}"
        );
        assert_eq!(row["badge"], BADGE, "{row}");
    }

    #[tokio::test]
    async fn a_badge_comes_from_a_refusal_and_the_next_answer_that_names_its_own_cause_takes_it_away()
     {
        const KEY: &str = "The provider no longer accepts this key; replace it on this account.";
        const SESSION: &str = "Connect a browser quota session for the configured account.";
        const TEAM: &str = "Choose a team in the configured browser quota session.";
        const BADGE: &str = "New key needed";
        let dir = tempfile::tempdir().expect("account root");
        let state = Arc::new(Mutex::new(Refused {
            now: 1_791_979_200_000.0,
            reply: Some(refused_key_reply("a_settings_key_refused_with_401")),
        }));
        let coordinator =
            FailoverCoordinator::new(Arc::new(Refusing(Arc::clone(&state))), collection_owners());
        let target = peek_target(dir.path().to_owned());
        let template = json!({
            "id": "opencode-go:acct:2e034ec2", "provider": "opencode-go",
            "providerLabel": "OpenCode Go", "label": "Key 2e034ec2",
            "platform": "ubuntu", "status": "unavailable", "email": Value::Null,
            "windows": []
        });
        let next = |reply: Option<Value>| {
            let mut held = state.lock().unwrap_or_else(|e| e.into_inner());
            held.now += 3_600_000.0;
            held.reply = reply;
        };
        let badge = |row: &Value| row.get("badge").cloned().unwrap_or(Value::Null);
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(badge(&row), json!(BADGE), "{row}");
        for (code, sentence) in [("no_browser_cookie", SESSION), ("choose_team", TEAM)] {
            next(Some(answer_with_code(code)));
            let row = coordinator.collect(&target, &template).await;
            assert_eq!(row["status"], "needs_sign_in", "{code}: {row}");
            assert_eq!(row["message"], sentence, "{code}: {row}");
            assert_eq!(badge(&row), Value::Null, "{code}: {row}");
            next(Some(refused_key_reply("a_settings_key_refused_with_401")));
            let row = coordinator.collect(&target, &template).await;
            assert_eq!(row["message"], KEY, "{code}: {row}");
            assert_eq!(badge(&row), json!(BADGE), "{code}: {row}");
        }
        next(Some(answer_with_code("provider_error")));
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(
            row["message"], KEY,
            "a timeout says nothing about the key: {row}"
        );
        assert_eq!(row["status"], "needs_sign_in", "{row}");
        assert_eq!(badge(&row), json!(BADGE), "{row}");
    }

    struct Answers {
        now: f64,
        candidates: Vec<Value>,
        replies: HashMap<String, Value>,
    }

    struct AnswerDeps(Arc<Mutex<Answers>>);

    impl FailoverDeps for AnswerDeps {
        fn transport<'a>(
            &'a self,
            _host: &'a UsageHost,
            request: &'a Value,
        ) -> Pin<Box<dyn Future<Output = Result<Value, ()>> + Send + 'a>> {
            let state = Arc::clone(&self.0);
            let request = request.clone();
            Box::pin(async move {
                let held = state.lock().unwrap_or_else(|e| e.into_inner());
                if request["action"] == "inventory" {
                    return Ok(
                        json!({"version":1,"action":"inventory","candidates":held.candidates}),
                    );
                }
                let locator = request["candidate"]["locator"]
                    .as_str()
                    .unwrap_or("")
                    .to_owned();
                let Some(mut reply) = held.replies.get(&locator).cloned() else {
                    return Err(());
                };
                reply["candidate"] = request["candidate"].clone();
                Ok(reply)
            })
        }
        fn hosts<'a>(&'a self) -> Pin<Box<dyn Future<Output = Vec<UsageHost>> + Send + 'a>> {
            Box::pin(async { Vec::new() })
        }
        fn now(&self) -> f64 {
            self.0.lock().unwrap_or_else(|e| e.into_inner()).now
        }
    }

    struct RefusalRig {
        dir: tempfile::TempDir,
        state: Arc<Mutex<Answers>>,
        coordinator: FailoverCoordinator,
    }

    impl RefusalRig {
        fn new() -> Self {
            let state = Arc::new(Mutex::new(Answers {
                now: 1_795_280_400_000.0,
                candidates: vec![a_candidate("1", "aac-key:2e034ec2", "2")],
                replies: HashMap::new(),
            }));
            let coordinator = FailoverCoordinator::new(
                Arc::new(AnswerDeps(Arc::clone(&state))),
                collection_owners(),
            );
            Self {
                dir: tempfile::tempdir().expect("root"),
                state,
                coordinator,
            }
        }
        fn set(&self, change: impl FnOnce(&mut Answers)) {
            let mut held = self.state.lock().unwrap_or_else(|e| e.into_inner());
            held.now += 3_600_000.0;
            change(&mut held);
        }
        fn restart(&mut self) {
            self.coordinator = FailoverCoordinator::new(
                Arc::new(AnswerDeps(Arc::clone(&self.state))),
                collection_owners(),
            );
        }
        async fn refused(&self) -> Value {
            self.set(|held| {
                held.replies.insert(
                    "1".repeat(64),
                    refused_key_reply("a_settings_key_refused_with_401"),
                );
            });
            self.collect().await
        }
        async fn collect(&self) -> Value {
            let target = peek_target(self.dir.path().to_owned());
            self.coordinator
                .collect(&target, &refused_key_template())
                .await
        }
        fn peek(&self) -> Value {
            let target = peek_target(self.dir.path().to_owned());
            self.coordinator.peek(&target, &refused_key_template())
        }
        fn saved(&self) -> (PathBuf, Value) {
            let folder = self.dir.path().join("account-usage-failover");
            let path = std::fs::read_dir(folder)
                .expect("state folder")
                .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                .find(|path| path.extension().is_some_and(|ext| ext == "json"))
                .expect("a state file");
            let value = serde_json::from_slice(&std::fs::read(&path).expect("read")).expect("json");
            (path, value)
        }
    }

    const REFUSED_KEY_WORDS: &str =
        "The provider no longer accepts this key; replace it on this account.";
    const SIGN_IN_WORDS: &str = "Sign in again on the configured source to refresh usage.";

    fn badge_of(row: &Value) -> Value {
        row.get("badge").cloned().unwrap_or(Value::Null)
    }

    #[tokio::test]
    async fn the_refusal_goes_with_the_key_that_left_the_store() {
        let mut rig = RefusalRig::new();
        let refused = rig.refused().await;
        assert_eq!(badge_of(&refused), json!("New key needed"), "{refused}");
        rig.set(|held| held.candidates = Vec::new());
        let gone = rig.collect().await;
        assert_eq!(badge_of(&gone), Value::Null, "{gone}");
        assert_ne!(gone["message"], json!(REFUSED_KEY_WORDS), "{gone}");
        rig.restart();
        rig.set(|_| {});
        let restarted = rig.collect().await;
        assert_eq!(badge_of(&restarted), Value::Null, "{restarted}");

        let neighbour = RefusalRig::new();
        neighbour.set(|held| held.candidates = Vec::new());
        let never = neighbour.collect().await;
        assert_eq!(badge_of(&never), Value::Null, "{never}");
    }

    #[tokio::test]
    async fn the_refusal_goes_with_the_identity_it_belongs_to() {
        let rig = RefusalRig::new();
        let refused = rig.refused().await;
        assert_eq!(badge_of(&refused), json!("New key needed"), "{refused}");
        rig.set(|held| {
            held.candidates = vec![a_candidate("3", "discover", "7")];
            let now = held.now;
            held.replies.insert("3".repeat(64), a_reading(now));
        });
        let other = rig.collect().await;
        assert_eq!(badge_of(&other), Value::Null, "{other}");
        assert_ne!(other["message"], json!(REFUSED_KEY_WORDS), "{other}");

        let neighbour = RefusalRig::new();
        neighbour.set(|held| {
            held.candidates = vec![a_candidate("3", "discover", "7")];
            let now = held.now;
            held.replies.insert("3".repeat(64), a_reading(now));
        });
        let never = neighbour.collect().await;
        assert_eq!(badge_of(&never), Value::Null, "{never}");
    }

    #[tokio::test]
    async fn a_new_revision_with_no_answer_drops_the_refusal() {
        let rig = RefusalRig::new();
        let refused = rig.refused().await;
        assert_eq!(badge_of(&refused), json!("New key needed"), "{refused}");
        rig.set(|held| {
            held.candidates = vec![a_candidate("1", "aac-key:2e034ec2", "5")];
            held.replies.clear();
        });
        let silent = rig.collect().await;
        assert_eq!(badge_of(&silent), Value::Null, "{silent}");
        assert_ne!(silent["message"], json!(REFUSED_KEY_WORDS), "{silent}");

        let neighbour = RefusalRig::new();
        let refused = neighbour.refused().await;
        assert_eq!(badge_of(&refused), json!("New key needed"), "{refused}");
        neighbour.set(|held| {
            held.candidates = vec![a_candidate("1", "aac-key:2e034ec2", "5")];
            held.replies
                .insert("1".repeat(64), answer_with_code("provider_error"));
        });
        let answered = neighbour.collect().await;
        assert_eq!(badge_of(&answered), Value::Null, "{answered}");
    }

    #[tokio::test]
    async fn the_same_key_keeps_the_refusal_until_it_is_answered_or_named() {
        let rig = RefusalRig::new();
        let refused = rig.refused().await;
        assert_eq!(badge_of(&refused), json!("New key needed"), "{refused}");
        rig.set(|held| {
            held.replies
                .insert("1".repeat(64), answer_with_code("provider_error"));
        });
        let timed_out = rig.collect().await;
        assert_eq!(badge_of(&timed_out), json!("New key needed"), "{timed_out}");
        assert_eq!(
            timed_out["message"],
            json!(REFUSED_KEY_WORDS),
            "{timed_out}"
        );
        rig.set(|held| {
            held.replies
                .insert("1".repeat(64), answer_with_code("rate_limited"));
        });
        let limited = rig.collect().await;
        assert_eq!(
            badge_of(&limited),
            Value::Null,
            "a rate limit names its own cause: {limited}"
        );
        rig.set(|held| {
            held.replies
                .insert("1".repeat(64), answer_with_code("provider_error"));
        });
        let back = rig.collect().await;
        assert_eq!(badge_of(&back), json!("New key needed"), "{back}");
        assert_eq!(back["message"], json!(REFUSED_KEY_WORDS), "{back}");

        let sign_in = RefusalRig::new();
        sign_in.set(|held| {
            held.replies
                .insert("1".repeat(64), answer_with_code("needs_sign_in"));
        });
        let asked = sign_in.collect().await;
        assert_eq!(badge_of(&asked), Value::Null, "{asked}");
        assert_eq!(asked["message"], json!(SIGN_IN_WORDS), "{asked}");
    }

    #[tokio::test]
    async fn a_refused_key_then_a_limit_says_the_limit_and_asks_for_no_sign_in() {
        for code in ["rate_limited", "inactive_subscription"] {
            let rig = RefusalRig::new();
            let refused = rig.refused().await;
            assert_eq!(badge_of(&refused), json!("New key needed"), "{refused}");
            rig.set(|held| {
                held.replies.insert("1".repeat(64), answer_with_code(code));
            });
            let answered = rig.collect().await;
            assert_eq!(
                answered["status"],
                json!("unavailable"),
                "{code} names its own cause: {answered}"
            );
            assert_eq!(badge_of(&answered), Value::Null, "{code}: {answered}");
            assert_eq!(
                answered["message"],
                json!(aac_core::usage_words::answer_sentence(code).expect("a sentence")),
                "{code}: {answered}"
            );
        }

        let rig = RefusalRig::new();
        let refused = rig.refused().await;
        assert_eq!(badge_of(&refused), json!("New key needed"), "{refused}");
        rig.set(|held| {
            held.replies
                .insert("1".repeat(64), answer_with_code("provider_error"));
        });
        let timed_out = rig.collect().await;
        assert_eq!(
            timed_out["status"],
            json!("needs_sign_in"),
            "the key is still refused: {timed_out}"
        );
        assert_eq!(badge_of(&timed_out), json!("New key needed"), "{timed_out}");

        let sign_in = RefusalRig::new();
        sign_in.set(|held| {
            held.replies
                .insert("1".repeat(64), answer_with_code("no_browser_cookie"));
        });
        let cookie = sign_in.collect().await;
        assert_eq!(cookie["status"], json!("needs_sign_in"), "{cookie}");
        assert_eq!(badge_of(&cookie), Value::Null, "{cookie}");
    }

    #[tokio::test]
    async fn an_older_saved_state_without_a_revision_loses_the_word_once() {
        let mut rig = RefusalRig::new();
        let refused = rig.refused().await;
        assert_eq!(badge_of(&refused), json!("New key needed"), "{refused}");
        let (path, mut value) = rig.saved();
        assert_eq!(
            value["refusedCredentialRevision"].as_str().map(str::len),
            Some(64),
            "the saved state carries the revision"
        );
        value
            .as_object_mut()
            .expect("object")
            .remove("refusedCredentialRevision");
        std::fs::write(&path, serde_json::to_vec(&value).expect("bytes")).expect("write");
        rig.restart();
        let old = rig.peek();
        assert_eq!(badge_of(&old), Value::Null, "{old}");
        assert_eq!(old["message"], json!(SIGN_IN_WORDS), "{old}");
        let again = rig.refused().await;
        assert_eq!(badge_of(&again), json!("New key needed"), "{again}");

        let mut kept = RefusalRig::new();
        let refused = kept.refused().await;
        assert_eq!(badge_of(&refused), json!("New key needed"), "{refused}");
        kept.restart();
        let after = kept.peek();
        assert_eq!(
            badge_of(&after),
            json!("New key needed"),
            "the revision is kept: {after}"
        );
    }
}
