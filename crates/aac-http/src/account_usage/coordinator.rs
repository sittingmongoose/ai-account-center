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
    /// The expected email, when bound.
    pub expected_email: Option<String>,
    /// The expected identity, when bound.
    pub expected_identity: Option<UsageIdentity>,
}

impl UsageFailoverTarget {
    /// Whether this target uses Claude's staggered cadence and 429 streak backoff.
    pub fn uses_claude_cadence(&self) -> bool {
        self.provider == "claude"
    }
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

#[derive(Clone, Debug)]
struct SavedReading {
    reading: UsageReading,
    host: String,
    source_host_key: Option<String>,
    candidate: UsageCandidate,
    fallback: bool,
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
    own_sign_in: Vec<String>,
    primary_failure: Option<String>,
    observed_plan: Option<String>,
    observed_plan_at: Option<String>,
    observed_plan_peer: Option<contract::MuseUsagePeer>,
    mismatch_answered: bool,
}

pub(crate) struct HostIdentityEvidence {
    pub readable: bool,
    pub identities: Vec<UsageIdentity>,
    pub signed_out_primary: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum IdentityDecision {
    Keep,
    Adopt(UsageIdentity),
    Wipe,
    Conflict,
}

pub(crate) fn decide_identity(
    current: Option<&UsageIdentity>,
    expected: Option<&UsageIdentity>,
    hosts: &[HostIdentityEvidence],
    answered: &[UsageIdentity],
    mismatch_answered: bool,
    stored_present: bool,
) -> IdentityDecision {
    if let Some(expected) = expected {
        return IdentityDecision::Adopt(expected.clone());
    }
    if mismatch_answered && current.is_some() {
        return IdentityDecision::Wipe;
    }
    let mut observed: Vec<UsageIdentity> = Vec::new();
    for identity in hosts
        .iter()
        .flat_map(|host| host.identities.iter())
        .chain(answered.iter())
    {
        if !observed
            .iter()
            .any(|seen| same_identity(Some(seen), Some(identity)))
        {
            observed.push(identity.clone());
        }
    }
    let Some(current) = current else {
        return match observed.len() {
            1 => IdentityDecision::Adopt(observed.into_iter().next().expect("one identity")),
            0 => IdentityDecision::Keep,
            _ => IdentityDecision::Conflict,
        };
    };
    if observed
        .iter()
        .any(|seen| same_identity(Some(seen), Some(current)))
    {
        return if observed.len() > 1 {
            IdentityDecision::Conflict
        } else {
            IdentityDecision::Keep
        };
    }
    if stored_present {
        return if observed.len() > 1 {
            IdentityDecision::Conflict
        } else {
            IdentityDecision::Keep
        };
    }
    let every_readable = !hosts.is_empty() && hosts.iter().all(|host| host.readable);
    let signed_out_any = hosts.iter().any(|host| host.signed_out_primary);
    if !every_readable || signed_out_any {
        return IdentityDecision::Keep;
    }
    match observed.len() {
        1 => IdentityDecision::Adopt(observed.into_iter().next().expect("one identity")),
        0 => IdentityDecision::Wipe,
        _ => IdentityDecision::Conflict,
    }
}

/// What a discover entry's stores hold (`discovered_identities`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Discovered {
    /// Each stored identity once, in store order, and whether another entry names it.
    pub found: Vec<(UsageIdentity, bool)>,
    /// The named entries' selectors whose stores could not be read this time.
    pub unread: Vec<String>,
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
    latest_inventories: Mutex<HashMap<String, Vec<UsageCandidate>>>,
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

fn usage_rank_in(values: &Value, host: &str) -> u64 {
    let Some(entries) = values.as_object() else {
        return u64::MAX;
    };
    entries
        .get(host)
        .and_then(|c| c.get("usageOrder"))
        .and_then(Value::as_u64)
        .or_else(|| {
            entries
                .keys()
                .position(|key| key == host)
                .map(|index| (1_u64 << 32) + index as u64)
        })
        .unwrap_or(u64::MAX)
}

pub(crate) fn usage_rank(host: &str) -> u64 {
    usage_rank_in(computers(), host)
}

fn claude_kind_rank(candidate: &UsageCandidate) -> u8 {
    if candidate
        .selectors
        .iter()
        .any(|selector| selector.starts_with("aac-own-login:"))
    {
        0
    } else if candidate
        .selectors
        .iter()
        .any(|selector| selector.starts_with("claude-desktop-profile:"))
    {
        2
    } else {
        1
    }
}

fn source_cooldown_key(
    ccs_dir: &Path,
    provider: &str,
    host: &UsageHost,
    candidate: &UsageCandidate,
) -> String {
    let ccs =
        aac_files::path::node::resolve(ccs_dir, ccs_dir).unwrap_or_else(|_| ccs_dir.to_path_buf());
    aac_core::sha256_hex(js_json::write(&json!([
        ccs.to_string_lossy(),
        provider,
        host.key(),
        candidate.locator,
    ])))
}

fn response_is_rate_limited(response: &Value) -> bool {
    response.get("action").and_then(Value::as_str) == Some("collect")
        && (response.get("failureCode").and_then(Value::as_str) == Some("rate_limited")
            || (response.get("failureCode").and_then(Value::as_str) == Some("source_changed")
                && response.get("rateLimited") == Some(&json!(true))))
}

const COORDINATOR_SLOTS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AttemptOutcome {
    Done,
    Next,
    SourceCooled(Option<u8>),
}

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
            latest_inventories: Mutex::new(HashMap::new()),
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
            if let Some(own) = obj.get("ownSignIn").and_then(Value::as_array)
                && own.len() <= 64
                && own
                    .iter()
                    .all(|s| s.as_str().is_some_and(|s| s.starts_with("aac-own-login:")))
            {
                state.own_sign_in = own
                    .iter()
                    .filter_map(|s| s.as_str().map(str::to_owned))
                    .collect();
            }
            if let Some(failure) = obj.get("primaryFailure").and_then(Value::as_str)
                && is_failure_code(failure)
            {
                state.primary_failure = Some(failure.to_owned());
            }
            let identity = parse_identity(obj.get("identity").unwrap_or(&Value::Null));
            let identity_matches_target = identity.as_ref().is_some_and(|id| {
                target
                    .expected_identity
                    .as_ref()
                    .is_none_or(|expected| same_identity(Some(expected), Some(id)))
            });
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
                || (target.uses_claude_cadence()
                    && state.primary_failure.as_deref() == Some("source_changed")))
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
            "primaryFailure": state.primary_failure.clone().map(Value::String).unwrap_or(Value::Null),
            "primarySignIn": state.primary_sign_in,
            "observedPlan": state.observed_plan.clone().map(Value::String).unwrap_or(Value::Null),
            "observedPlanAt": state.observed_plan_at.clone().map(Value::String).unwrap_or(Value::Null),
            "observedPlanPeer": state.observed_plan_peer.as_ref().map(|p| json!({"host": p.host, "identity": p.identity.value()})).unwrap_or(Value::Null),
        });
        if !state.own_sign_in.is_empty() {
            value["ownSignIn"] = json!(state.own_sign_in);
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
        state.primary_failure = Some("rate_limited".into());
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

fn selector_unread(selector: &str, gaps: &[String]) -> bool {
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
        if target.provider != "claude" || (host.host != "mac" && host.host != "windows") {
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
            && !state.primary_sign_in.contains(&host.host)
        {
            state.primary_sign_in.push(host.host.clone());
        }
    }

    fn evict_unread_windows_claude(
        &self,
        target: &UsageFailoverTarget,
        state: &mut State,
        host: &UsageHost,
        candidates: Option<&[UsageCandidate]>,
    ) {
        let (Some(candidates), Some(saved), Some(host_key)) = (
            candidates,
            state.saved.as_ref(),
            windows_claude_source_key(target, host),
        ) else {
            return;
        };
        let same_host = match &saved.source_host_key {
            Some(saved_key) => saved_key == &host_key,
            None => {
                !saved.fallback
                    && saved.host == host.host
                    && matches!(target.primary_sources.as_slice(), [source]
                        if source.host.key() == host.key()
                            && saved.candidate.selectors.contains(&source.selector))
                    && state
                        .primary
                        .as_ref()
                        .is_some_and(|primary| primary.locator == saved.candidate.locator)
            }
        };
        if !same_host
            || candidates.iter().any(|candidate| {
                candidate.locator == saved.candidate.locator
                    && same_identity(Some(&candidate.identity), Some(&saved.candidate.identity))
            })
        {
            return;
        }
        let selectors = &saved.candidate.selectors;
        let desktop = selectors
            .iter()
            .any(|s| s.starts_with("claude-desktop-profile:"));
        let gaps = self
            .unread_selectors
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(gaps) = gaps.get(&self.inventory_key(target, host))
            && selectors.iter().any(|s| {
                s != "discover"
                    && (!desktop || s.starts_with("claude-desktop-profile:"))
                    && selector_unread(s, gaps)
            })
        {
            state.saved = None;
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
                if let Some(ref list) = parsed {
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
                    {
                        let mut latest = self
                            .latest_inventories
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        if incomplete.is_empty() {
                            latest.insert(key.clone(), list.clone());
                        } else {
                            let mut merged = list.clone();
                            if let Some(previous) = latest.get(&key) {
                                for candidate in previous {
                                    let unread = candidate
                                        .selectors
                                        .iter()
                                        .any(|s| selector_unread(s, &incomplete));
                                    if unread
                                        && !merged.iter().any(|seen| {
                                            seen.locator == candidate.locator
                                                && same_identity(
                                                    Some(&seen.identity),
                                                    Some(&candidate.identity),
                                                )
                                        })
                                    {
                                        merged.push(candidate.clone());
                                    }
                                }
                            }
                            latest.insert(key.clone(), merged);
                        }
                    }
                    if !incomplete.is_empty() {
                        self.unread_selectors
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .insert(key.clone(), incomplete);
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
        hosts: &[UsageHost],
    ) -> (
        Option<(UsageHost, UsageCandidate)>,
        bool,
        bool,
        Vec<(UsageHost, Option<Vec<UsageCandidate>>)>,
    ) {
        let selector = target
            .primary_sources
            .first()
            .map(|s| s.selector.clone())
            .unwrap_or_else(|| "discover".into());
        let mut found: Vec<(UsageHost, UsageCandidate)> = Vec::new();
        let mut scanned: Vec<(UsageHost, Option<Vec<UsageCandidate>>)> = Vec::new();
        let mut configured_unreadable = false;
        for host in hosts {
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
            if let Some(ref candidates) = candidates {
                for candidate in candidates {
                    if candidate.selectors.contains(&selector)
                        && candidate_matches_target(target, candidate)
                    {
                        found.push((host.clone(), candidate.clone()));
                    }
                }
            }
            scanned.push((host.clone(), candidates));
        }
        let mut by_identity: Vec<(String, (UsageHost, UsageCandidate))> = Vec::new();
        for item in found {
            let id = json_text(&json!([item.1.identity.kind, item.1.identity.key]));
            if !by_identity.iter().any(|(k, _)| *k == id) {
                by_identity.push((id, item));
            }
        }
        if by_identity.len() > 1 {
            return (None, true, configured_unreadable, scanned);
        }
        if let [(_, chosen)] = by_identity.as_slice() {
            return (Some(chosen.clone()), false, configured_unreadable, scanned);
        }
        (None, false, configured_unreadable, scanned)
    }

    fn is_primary_host_for(source: &PrimarySource, host: &UsageHost) -> bool {
        source.host.key() == host.key()
            || (source.selector == "discover"
                && source.host.ssh_host.is_none()
                && source.host.host == host.host)
    }

    fn host_rank_key(
        target: &UsageFailoverTarget,
        host: &UsageHost,
    ) -> (bool, u64, bool, bool, String) {
        let is_primary_host = target
            .primary_sources
            .iter()
            .any(|source| Self::is_primary_host_for(source, host));
        let primary_leads = target.expected_email.as_deref().is_none_or(str::is_empty);
        (
            if primary_leads {
                !is_primary_host
            } else {
                false
            },
            usage_rank(&host.host),
            !is_primary_host,
            host.ssh_host.is_some(),
            host.key(),
        )
    }

    fn source_rank_key(
        target: &UsageFailoverTarget,
        host: &UsageHost,
        candidate: &UsageCandidate,
    ) -> (bool, u64, bool, u8, bool, String, String) {
        let (p0, p1, p2, p3, p4) = Self::host_rank_key(target, host);
        let kind = if target.provider == "claude" {
            claude_kind_rank(candidate)
        } else {
            u8::from(!Self::uses_primary_selector_on(target, host, candidate))
        };
        if target.provider == "claude" {
            (
                p0,
                p1,
                p2,
                u8::from(p3),
                false,
                p4,
                format!("{kind}:{}", candidate.locator),
            )
        } else {
            (p0, p1, p2, kind, p3, p4, candidate.locator.clone())
        }
    }

    async fn scan_hosts(&self, target: &UsageFailoverTarget) -> Vec<UsageHost> {
        let mut hosts: Vec<UsageHost> = Vec::new();
        for source in &target.primary_sources {
            for host in self.primary_hosts(source).await {
                if !hosts.iter().any(|seen| seen.key() == host.key()) {
                    hosts.push(host);
                }
            }
        }
        for host in self.deps.hosts().await {
            if !hosts.iter().any(|seen| seen.key() == host.key()) {
                hosts.push(host);
            }
        }
        hosts.sort_by_key(|host| Self::host_rank_key(target, host));
        hosts
    }

    fn uses_primary_selector_on(
        target: &UsageFailoverTarget,
        host: &UsageHost,
        candidate: &UsageCandidate,
    ) -> bool {
        target.primary_sources.iter().any(|source| {
            Self::is_primary_host_for(source, host)
                && candidate.selectors.contains(&source.selector)
        })
    }

    fn serving_fallback(
        &self,
        target: &UsageFailoverTarget,
        state: &State,
        scanned: &[(UsageHost, Option<Vec<UsageCandidate>>)],
        host: &UsageHost,
        candidate: &UsageCandidate,
    ) -> bool {
        let serving_rank = Self::source_rank_key(target, host, candidate);
        let serving_host_rank = Self::host_rank_key(target, host);
        let latest = self
            .latest_inventories
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let sign_ins = self
            .sign_in_selectors
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut seen_hosts: Vec<UsageHost> = scanned.iter().map(|(h, _)| h.clone()).collect();
        for source in &target.primary_sources {
            if !seen_hosts.iter().any(|h| h.key() == source.host.key()) {
                seen_hosts.push(source.host.clone());
            }
        }
        for seen_host in &seen_hosts {
            let inv_key = self.inventory_key(target, seen_host);
            let candidates = latest.get(&inv_key).or_else(|| {
                scanned
                    .iter()
                    .find(|(h, _)| h.key() == seen_host.key())
                    .and_then(|(_, list)| list.as_ref())
            });
            if let Some(candidates) = candidates {
                for other in candidates {
                    if other.locator == candidate.locator && seen_host.key() == host.key() {
                        continue;
                    }
                    let same_account =
                        same_identity(Some(&candidate.identity), Some(&other.identity))
                            || (target.provider == "muse"
                                && (self.matches_identity(
                                    target,
                                    Some(&other.identity),
                                    candidate,
                                    &host.host,
                                ) || self.matches_identity(
                                    target,
                                    state.identity.as_ref(),
                                    other,
                                    &seen_host.host,
                                )));
                    if !same_account {
                        continue;
                    }
                    if Self::source_rank_key(target, seen_host, other) < serving_rank {
                        return true;
                    }
                }
            }
            if target.provider == "claude"
                && (Self::host_rank_key(target, seen_host) < serving_host_rank
                    || (Self::host_rank_key(target, seen_host) == serving_host_rank
                        && !Self::uses_primary_selector_on(target, host, candidate)))
                && target.primary_sources.iter().any(|source| {
                    source.host.key() == seen_host.key()
                        && sign_ins
                            .get(&inv_key)
                            .is_some_and(|list| list.contains(&source.selector))
                })
            {
                return true;
            }
        }
        false
    }

    fn identity_evidence(
        &self,
        target: &UsageFailoverTarget,
        lists: &[(UsageHost, Option<Vec<UsageCandidate>>)],
    ) -> Vec<HostIdentityEvidence> {
        let unread_map = self
            .unread_selectors
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let sign_in_map = self
            .sign_in_selectors
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let has_expected_email = target
            .expected_email
            .as_deref()
            .is_some_and(|email| !email.is_empty());
        lists
            .iter()
            .map(|(host, candidates)| {
                let key = self.inventory_key(target, host);
                let gaps = unread_map.get(&key).map(Vec::as_slice).unwrap_or(&[]);
                let primary_unread = target.primary_sources.iter().any(|source| {
                    Self::is_primary_host_for(source, host)
                        && selector_unread(&source.selector, gaps)
                });
                let claude_family_unread = target.provider == "claude"
                    && gaps.iter().any(|g| {
                        g == "*"
                            || g == "claude-profile:*"
                            || g == "claude-desktop-profile:*"
                            || g == "aac-own-login:*"
                    });
                let readable = candidates.is_some()
                    && !gaps.iter().any(|g| g == "*")
                    && !primary_unread
                    && !claude_family_unread;
                let signed_out_primary = target.provider == "claude"
                    && target.primary_sources.iter().any(|source| {
                        source.host.key() == host.key()
                            && sign_in_map
                                .get(&key)
                                .is_some_and(|list| list.contains(&source.selector))
                    });
                let is_primary_host = target
                    .primary_sources
                    .iter()
                    .any(|source| Self::is_primary_host_for(source, host));
                let mut identities: Vec<UsageIdentity> = Vec::new();
                if let Some(list) = candidates {
                    for candidate in list {
                        let relevant = if has_expected_email {
                            candidate.email.as_deref().is_some_and(|actual| {
                                email_matches(target.expected_email.as_deref(), Some(actual))
                            }) && candidate_matches_target(target, candidate)
                        } else if is_primary_host {
                            Self::uses_primary_selector_on(target, host, candidate)
                                && candidate_matches_target(target, candidate)
                        } else {
                            false
                        };
                        if relevant
                            && !identities
                                .iter()
                                .any(|seen| same_identity(Some(seen), Some(&candidate.identity)))
                        {
                            identities.push(candidate.identity.clone());
                        }
                    }
                }
                HostIdentityEvidence {
                    readable,
                    identities,
                    signed_out_primary,
                }
            })
            .collect()
    }

    fn stored_present(
        &self,
        target: &UsageFailoverTarget,
        lists: &[(UsageHost, Option<Vec<UsageCandidate>>)],
        stored: &UsageIdentity,
    ) -> bool {
        lists.iter().any(|(host, candidates)| {
            candidates.as_ref().is_some_and(|list| {
                list.iter().any(|candidate| {
                    let other_named_key = !candidate.selectors.is_empty()
                        && candidate
                            .selectors
                            .iter()
                            .all(|s| s.starts_with("aac-key:"))
                        && !Self::uses_primary_selector_on(target, host, candidate);
                    !other_named_key
                        && self.matches_identity(target, Some(stored), candidate, &host.host)
                })
            })
        })
    }

    fn clear_identity_state(state: &mut State, clear_identity: bool) {
        if clear_identity {
            state.identity = None;
        }
        state.primary = None;
        state.saved = None;
        state.observed_plan = None;
        state.observed_plan_at = None;
        state.observed_plan_peer = None;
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

    fn saved_uses_primary_selector(target: &UsageFailoverTarget, saved: &SavedReading) -> bool {
        target.primary_sources.iter().any(|source| {
            source.host.host == saved.host && saved.candidate.selectors.contains(&source.selector)
        })
    }

    fn other_claude_login_works(target: &UsageFailoverTarget, state: &State) -> bool {
        target.provider == "claude"
            && state.saved.as_ref().is_some_and(|saved| {
                same_identity(state.identity.as_ref(), Some(&saved.candidate.identity))
                    && email_matches(
                        target.expected_email.as_deref(),
                        saved.reading.email.as_deref(),
                    )
                    && !Self::saved_uses_primary_selector(target, saved)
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
    /// read this time: their keys are unknown, so they are never treated as free. An inventory of
    /// local stores only: no provider is asked and no secret leaves the helper. None when the
    /// computer's stores could not be read at all.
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
        let mut unread: Vec<String> = Vec::new();
        let mut taken: Vec<UsageIdentity> = Vec::new();
        let mut raw_found: Vec<(UsageIdentity, UsageHost)> = Vec::new();
        let collect_unread = |gaps: &[String], unread: &mut Vec<String>| {
            for selector in bound {
                if selector_unread(selector, gaps) && !unread.contains(selector) {
                    unread.push(selector.clone());
                }
            }
        };
        for host in &discover_hosts {
            let candidates = self.inventory(target, host).await?;
            let gaps = self
                .unread_selectors
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&self.inventory_key(target, host))
                .cloned()
                .unwrap_or_default();
            if gaps.iter().any(|gap| gap == "*" || *gap == source.selector) {
                return None;
            }
            collect_unread(&gaps, &mut unread);
            for candidate in &candidates {
                if candidate.selectors.iter().any(|s| bound.contains(s))
                    && !taken.contains(&candidate.identity)
                {
                    taken.push(candidate.identity.clone());
                }
                if candidate.selectors.contains(&source.selector) {
                    raw_found.push((candidate.identity.clone(), host.clone()));
                }
            }
        }
        for host in &extra_bound_hosts {
            let Some(candidates) = self.inventory(target, host).await else {
                for selector in bound {
                    if !unread.contains(selector) {
                        unread.push(selector.clone());
                    }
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
            if gaps.iter().any(|gap| gap == "*") {
                for selector in bound {
                    if !unread.contains(selector) {
                        unread.push(selector.clone());
                    }
                }
            } else {
                collect_unread(&gaps, &mut unread);
            }
            for candidate in &candidates {
                if candidate.selectors.iter().any(|s| bound.contains(s))
                    && !taken.contains(&candidate.identity)
                {
                    taken.push(candidate.identity.clone());
                }
            }
        }
        let mut found: Vec<(UsageIdentity, bool)> = Vec::new();
        let mut hosts: Vec<UsageHost> = Vec::new();
        for (identity, host) in raw_found {
            if found.iter().any(|(seen, _)| *seen == identity) {
                continue;
            }
            let is_bound = taken.contains(&identity);
            found.push((identity, is_bound));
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
                state.next_attempt = state.next_attempt.max(self.now() + 30_000.0);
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
        state.next_attempt = state.next_attempt.max(self.now() + 15_000.0);
        state.fresh = Some(false);
        state.mismatch_answered = false;
        state.primary_failure =
            if template.get("status").and_then(Value::as_str) == Some("needs_sign_in") {
                Some("needs_sign_in".into())
            } else {
                None
            };
        let identity_key = target
            .expected_identity
            .as_ref()
            .or(state.identity.as_ref())
            .map(|held| identity_cooldown_key(&target.ccs_dir, &target.provider, held));
        let identity_held = identity_key
            .as_deref()
            .is_some_and(|key| self.apply_cooldown(target, state, key));
        if identity_held {
            state.primary_failure = Some("rate_limited".into());
        }
        self.persist(target, state);
        if identity_held {
            return Ok(());
        }
        let hosts = self.scan_hosts(target).await;
        let stored_at_start = state.identity.clone();
        let mut prefetched: Vec<(UsageHost, Option<Vec<UsageCandidate>>)> = Vec::new();
        let mut primaries: Vec<(UsageHost, UsageCandidate)> = Vec::new();
        let fetch_cached = |host: &UsageHost,
                            prefetched: &[(UsageHost, Option<Vec<UsageCandidate>>)]|
         -> Option<Option<Vec<UsageCandidate>>> {
            prefetched
                .iter()
                .find(|(seen, _)| seen.key() == host.key())
                .map(|(_, list)| list.clone())
        };
        let multi_host_email = target.provider == "claude"
            && target
                .expected_email
                .as_deref()
                .is_some_and(|email| !email.is_empty());
        if let Some(expected) = target.expected_identity.as_ref()
            && let IdentityDecision::Adopt(id) = decide_identity(
                state.identity.as_ref(),
                Some(expected),
                &[],
                &[],
                false,
                false,
            )
        {
            state.identity = Some(id);
        }
        if target.provider == "cursor" && target.expected_identity.is_none() {
            let mut primary_hit: Option<(UsageHost, UsageCandidate)> = None;
            for source in &target.primary_sources {
                let list = self.inventory(target, &source.host).await;
                self.apply_inventory_sign_in(target, state, &source.host);
                if let Some(ref candidates) = list
                    && let Some(candidate) = candidates.iter().find(|c| {
                        c.selectors.contains(&source.selector)
                            && candidate_matches_target(target, c)
                    })
                {
                    primary_hit = Some((source.host.clone(), candidate.clone()));
                }
                prefetched.push((source.host.clone(), list));
                if primary_hit.is_some() {
                    break;
                }
            }
            let (chosen, conflict, configured_unreadable) = match primary_hit {
                Some(hit) => (Some(hit), false, false),
                None => {
                    let (chosen, conflict, unreadable, scanned_cursor) =
                        self.cursor_session(target, state, &hosts).await;
                    prefetched = scanned_cursor;
                    (chosen, conflict, unreadable)
                }
            };
            let cached = state.identity.clone();
            let different = chosen.is_some()
                && cached.is_some()
                && !same_identity(cached.as_ref(), chosen.as_ref().map(|c| &c.1.identity));
            let answered: Vec<UsageIdentity> = match &chosen {
                Some((_, candidate)) if !(configured_unreadable && different) => {
                    vec![candidate.identity.clone()]
                }
                _ => vec![],
            };
            let mismatch = chosen.is_none()
                && (conflict || !configured_unreadable)
                && cached.is_some()
                && state.saved.is_some();
            let evidence = self.identity_evidence(target, &prefetched);
            let stored_present = cached
                .as_ref()
                .is_some_and(|stored| self.stored_present(target, &prefetched, stored));
            match decide_identity(
                cached.as_ref(),
                None,
                &evidence,
                &answered,
                mismatch,
                stored_present,
            ) {
                IdentityDecision::Adopt(identity) => {
                    if !same_identity(cached.as_ref(), Some(&identity)) {
                        Self::clear_identity_state(state, false);
                    }
                    state.identity = Some(identity);
                    if let Some((host, candidate)) = chosen {
                        state.primary = Some(candidate.clone());
                        primaries.push((host, candidate));
                    }
                }
                IdentityDecision::Wipe => {
                    Self::clear_identity_state(state, true);
                    return Ok(());
                }
                IdentityDecision::Conflict => {
                    if configured_unreadable && cached.is_some() {
                        return Ok(());
                    }
                    if let Some((host, candidate)) = chosen
                        && same_identity(cached.as_ref(), Some(&candidate.identity))
                    {
                        state.primary = Some(candidate.clone());
                        primaries.push((host, candidate));
                    } else if cached.is_none() {
                        return Ok(());
                    }
                }
                IdentityDecision::Keep => {
                    if chosen.is_none() && cached.is_none() {
                        return Ok(());
                    }
                    if let Some((host, candidate)) = chosen
                        && same_identity(cached.as_ref(), Some(&candidate.identity))
                    {
                        state.primary = Some(candidate.clone());
                        primaries.push((host, candidate));
                    }
                }
            }
        } else if multi_host_email {
            if state.identity.is_none() {
                let primary_keys: Vec<String> = target
                    .primary_sources
                    .iter()
                    .map(|s| s.host.key())
                    .collect();
                let mut deferred: Vec<UsageHost> = Vec::new();
                for host in &hosts {
                    if primary_keys.contains(&host.key()) {
                        deferred.push(host.clone());
                        continue;
                    }
                    let list = self.inventory(target, host).await;
                    self.evict_unread_windows_claude(target, state, host, list.as_deref());
                    self.apply_inventory_sign_in(target, state, host);
                    prefetched.push((host.clone(), list));
                }
                let evidence = self.identity_evidence(target, &prefetched);
                match decide_identity(None, None, &evidence, &[], false, false) {
                    IdentityDecision::Adopt(identity) => {
                        state.identity = Some(identity);
                    }
                    IdentityDecision::Conflict => return Ok(()),
                    IdentityDecision::Keep | IdentityDecision::Wipe => {
                        for host in deferred {
                            let list = self.inventory(target, &host).await;
                            self.evict_unread_windows_claude(target, state, &host, list.as_deref());
                            self.apply_inventory_sign_in(target, state, &host);
                            prefetched.push((host, list));
                        }
                        let all_evidence = self.identity_evidence(target, &prefetched);
                        match decide_identity(None, None, &all_evidence, &[], false, false) {
                            IdentityDecision::Adopt(identity) => {
                                state.identity = Some(identity);
                            }
                            _ => return Ok(()),
                        }
                    }
                }
            }
        } else {
            let mut primary_scanned: Vec<(UsageHost, Option<Vec<UsageCandidate>>)> = Vec::new();
            let mut saw_selected_mismatch = false;
            for source in &target.primary_sources {
                let source_hosts = self.primary_hosts(source).await;
                let mut matched: Option<(UsageHost, UsageCandidate)> = None;
                for host in source_hosts {
                    let list = match fetch_cached(&host, &prefetched) {
                        Some(existing) => existing,
                        None => {
                            let fetched = self.inventory(target, &host).await;
                            self.evict_unread_windows_claude(
                                target,
                                state,
                                &host,
                                fetched.as_deref(),
                            );
                            self.apply_inventory_sign_in(target, state, &host);
                            prefetched.push((host.clone(), fetched.clone()));
                            fetched
                        }
                    };
                    if !primary_scanned.iter().any(|(h, _)| h.key() == host.key()) {
                        primary_scanned.push((host.clone(), list.clone()));
                    }
                    let selected: Vec<UsageCandidate> = list
                        .as_ref()
                        .map(|c| {
                            c.iter()
                                .filter(|item| item.selectors.contains(&source.selector))
                                .cloned()
                                .collect()
                        })
                        .unwrap_or_default();
                    let eligible = selected
                        .iter()
                        .find(|item| candidate_matches_target(target, item))
                        .cloned();
                    if let Some(candidate) = eligible {
                        matched = Some((host, candidate));
                        break;
                    }
                    if !selected.is_empty() {
                        let gaps = self
                            .unread_selectors
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .get(&self.inventory_key(target, &host))
                            .cloned()
                            .unwrap_or_default();
                        if !selector_unread(&source.selector, &gaps) {
                            saw_selected_mismatch = true;
                        }
                    }
                }
                if let Some((host, candidate)) = matched {
                    if let IdentityDecision::Adopt(new_id) = decide_identity(
                        None,
                        target.expected_identity.as_ref(),
                        &[],
                        std::slice::from_ref(&candidate.identity),
                        false,
                        false,
                    ) {
                        if !same_identity(state.identity.as_ref(), Some(&new_id)) {
                            Self::clear_identity_state(state, false);
                            state.identity = Some(new_id);
                        } else if let Some(primary) = &state.primary
                            && primary.locator == candidate.locator
                            && primary.revision != candidate.revision
                            && target.provider == "claude"
                            && let Some(saved) = &mut state.saved
                        {
                            saved.reading = contract::strip_claude_extras(&saved.reading);
                        }
                    }
                    state.primary = Some(candidate.clone());
                    primaries.push((host, candidate));
                    break;
                }
            }
            if primaries.is_empty() {
                if saw_selected_mismatch {
                    Self::clear_identity_state(state, target.expected_identity.is_none());
                    return Ok(());
                }
                if state.identity.is_some() {
                    for host in &hosts {
                        if fetch_cached(host, &prefetched).is_none() {
                            let fetched = self.inventory(target, host).await;
                            self.evict_unread_windows_claude(
                                target,
                                state,
                                host,
                                fetched.as_deref(),
                            );
                            self.apply_inventory_sign_in(target, state, host);
                            prefetched.push((host.clone(), fetched));
                        }
                    }
                }
                let primary_evidence = self.identity_evidence(target, &primary_scanned);
                let stored_present = state
                    .identity
                    .as_ref()
                    .is_some_and(|stored| self.stored_present(target, &prefetched, stored));
                match decide_identity(
                    state.identity.as_ref(),
                    target.expected_identity.as_ref(),
                    &primary_evidence,
                    &[],
                    false,
                    stored_present,
                ) {
                    IdentityDecision::Wipe => {
                        Self::clear_identity_state(state, target.expected_identity.is_none());
                        return Ok(());
                    }
                    IdentityDecision::Adopt(id) => {
                        state.identity = Some(id);
                    }
                    IdentityDecision::Keep | IdentityDecision::Conflict => {}
                }
            }
            if state.identity.is_none() {
                return Ok(());
            }
        }

        if primary_already_read {
            if primaries.is_empty() {
                for source in &target.primary_sources {
                    let list = match fetch_cached(&source.host, &prefetched) {
                        Some(existing) => existing,
                        None => {
                            let fetched = self.inventory(target, &source.host).await;
                            self.evict_unread_windows_claude(
                                target,
                                state,
                                &source.host,
                                fetched.as_deref(),
                            );
                            self.apply_inventory_sign_in(target, state, &source.host);
                            prefetched.push((source.host.clone(), fetched.clone()));
                            fetched
                        }
                    };
                    if let Some(candidate) = list.as_ref().and_then(|c| {
                        c.iter()
                            .find(|item| {
                                item.selectors.contains(&source.selector)
                                    && candidate_matches_target(target, item)
                            })
                            .cloned()
                    }) {
                        if state.identity.is_none() {
                            state.identity = Some(candidate.identity.clone());
                        }
                        primaries.push((source.host.clone(), candidate));
                        break;
                    }
                }
            }
            if let Some(identity) = state.identity.as_ref() {
                let cooldown_key =
                    identity_cooldown_key(&target.ccs_dir, &target.provider, identity);
                if has_usage_value(template)
                    && !primaries.is_empty()
                    && let Some(reading) = parse_reading(template, self.now())
                    && reading.has_usage()
                    && email_matches(target.expected_email.as_deref(), reading.email.as_deref())
                {
                    let newer = state.saved.as_ref().is_none_or(|s| {
                        parse_opt(reading.sampled_at.as_deref())
                            >= parse_opt(s.reading.sampled_at.as_deref())
                    });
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
                        });
                        state.fresh =
                            Some(template.get("status").and_then(Value::as_str) == Some("ok"));
                        if state.fresh == Some(true) {
                            state.fresh_until = self.fresh_until(target, 0.0);
                        }
                    }
                    if template.get("status").and_then(Value::as_str) == Some("ok") {
                        state.primary_failure = None;
                        if primaries[0].0.host == "mac" || primaries[0].0.host == "windows" {
                            state.primary_sign_in.retain(|h| h != &primaries[0].0.host);
                        }
                        return Ok(());
                    }
                }
                if self.apply_cooldown(target, state, &cooldown_key) {
                    return Ok(());
                }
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
                    state.next_attempt = state.next_attempt.max(until);
                    self.set_cooldown(&target.ccs_dir, &cooldown_key, until, None);
                    return Ok(());
                }
            }
        }

        if let Some(identity) = state.identity.as_ref() {
            let cooldown_key = identity_cooldown_key(&target.ccs_dir, &target.provider, identity);
            if self.apply_cooldown(target, state, &cooldown_key) {
                return Ok(());
            }
        }

        let mut tried: Vec<String> = Vec::new();
        if primary_already_read {
            for (host, candidate) in &primaries {
                tried.push(json_text(&json!([host.key(), candidate.locator])));
            }
        }
        let mut cooled_sources: Vec<(UsageIdentity, Option<u8>)> = Vec::new();

        if !multi_host_email {
            for (host, candidate) in &primaries {
                match self
                    .attempt(
                        target,
                        state,
                        host,
                        candidate,
                        false,
                        &mut tried,
                        &primaries,
                        &cooled_sources,
                    )
                    .await
                {
                    AttemptOutcome::Done => return Ok(()),
                    AttemptOutcome::SourceCooled(streak) => {
                        cooled_sources.push((candidate.identity.clone(), streak));
                    }
                    AttemptOutcome::Next => {}
                }
            }
            for host in &hosts {
                let candidates = match fetch_cached(host, &prefetched) {
                    Some(existing) => existing,
                    None => {
                        let fetched = self.inventory(target, host).await;
                        self.evict_unread_windows_claude(target, state, host, fetched.as_deref());
                        self.apply_inventory_sign_in(target, state, host);
                        fetched
                    }
                };
                let Some(mut host_candidates) = candidates else {
                    continue;
                };
                host_candidates
                    .sort_by_key(|candidate| Self::source_rank_key(target, host, candidate));
                for candidate in &host_candidates {
                    match self
                        .attempt(
                            target,
                            state,
                            host,
                            candidate,
                            true,
                            &mut tried,
                            &primaries,
                            &cooled_sources,
                        )
                        .await
                    {
                        AttemptOutcome::Done => return Ok(()),
                        AttemptOutcome::SourceCooled(streak) => {
                            cooled_sources.push((candidate.identity.clone(), streak));
                        }
                        AttemptOutcome::Next => {}
                    }
                }
            }
            if state.mismatch_answered
                && matches!(
                    decide_identity(
                        stored_at_start.as_ref(),
                        target.expected_identity.as_ref(),
                        &[],
                        &[],
                        true,
                        false,
                    ),
                    IdentityDecision::Wipe
                )
            {
                Self::clear_identity_state(state, target.expected_identity.is_none());
                return Ok(());
            }
            state.next_attempt = state.next_attempt.max(self.now() + 30_000.0);
            return Ok(());
        }

        let mut scanned: Vec<(UsageHost, Option<Vec<UsageCandidate>>)> = Vec::new();
        for host in &hosts {
            let candidates = match fetch_cached(host, &prefetched) {
                Some(existing) => existing,
                None => {
                    let fetched = self.inventory(target, host).await;
                    self.evict_unread_windows_claude(target, state, host, fetched.as_deref());
                    self.apply_inventory_sign_in(target, state, host);
                    fetched
                }
            };
            if let Some(ref list) = candidates {
                for source in target
                    .primary_sources
                    .iter()
                    .filter(|s| Self::is_primary_host_for(s, host))
                {
                    let matched = list.iter().find(|item| {
                        item.selectors.contains(&source.selector)
                            && candidate_matches_target(target, item)
                    });
                    if let Some(candidate) = matched {
                        if let Some(primary) = &state.primary
                            && primary.locator == candidate.locator
                            && primary.revision != candidate.revision
                            && target.provider == "claude"
                            && let Some(saved) = &mut state.saved
                        {
                            saved.reading = contract::strip_claude_extras(&saved.reading);
                        }
                        if state
                            .identity
                            .as_ref()
                            .is_none_or(|id| same_identity(Some(id), Some(&candidate.identity)))
                        {
                            state.primary = Some(candidate.clone());
                            if !primaries.iter().any(|(h, c)| {
                                h.key() == host.key() && c.locator == candidate.locator
                            }) {
                                primaries.push((host.clone(), candidate.clone()));
                            }
                        }
                    }
                }
            }
            scanned.push((host.clone(), candidates.clone()));
            if state.identity.is_none() && candidates.is_some() {
                let single = [(host.clone(), candidates.clone())];
                let evidence = self.identity_evidence(target, &single);
                if let IdentityDecision::Adopt(identity) =
                    decide_identity(None, None, &evidence, &[], false, false)
                {
                    state.identity = Some(identity);
                }
            }
            let Some(mut host_candidates) = candidates else {
                continue;
            };
            host_candidates.sort_by_key(|candidate| Self::source_rank_key(target, host, candidate));
            for candidate in &host_candidates {
                let fallback = self.serving_fallback(target, state, &scanned, host, candidate);
                match self
                    .attempt(
                        target,
                        state,
                        host,
                        candidate,
                        fallback,
                        &mut tried,
                        &primaries,
                        &cooled_sources,
                    )
                    .await
                {
                    AttemptOutcome::Done => {
                        if !Self::uses_primary_selector_on(target, host, candidate)
                            && candidate
                                .selectors
                                .iter()
                                .any(|selector| selector.starts_with("claude-desktop-profile:"))
                        {
                            for source in &target.primary_sources {
                                if source.host.key() != host.key()
                                    && !scanned.iter().any(|(h, _)| h.key() == source.host.key())
                                {
                                    let list = self.inventory(target, &source.host).await;
                                    self.evict_unread_windows_claude(
                                        target,
                                        state,
                                        &source.host,
                                        list.as_deref(),
                                    );
                                    self.apply_inventory_sign_in(target, state, &source.host);
                                }
                            }
                        }
                        return Ok(());
                    }
                    AttemptOutcome::SourceCooled(streak) => {
                        cooled_sources.push((candidate.identity.clone(), streak));
                    }
                    AttemptOutcome::Next => {}
                }
            }
        }

        let evidence = self.identity_evidence(target, &scanned);
        let stored_present = stored_at_start
            .as_ref()
            .is_some_and(|stored| self.stored_present(target, &scanned, stored));
        match decide_identity(
            stored_at_start.as_ref(),
            target.expected_identity.as_ref(),
            &evidence,
            &[],
            state.mismatch_answered,
            stored_present,
        ) {
            IdentityDecision::Adopt(new_identity)
                if !same_identity(state.identity.as_ref(), Some(&new_identity)) =>
            {
                Self::clear_identity_state(state, false);
                state.identity = Some(new_identity);
                let mut retry_entries: Vec<(UsageHost, UsageCandidate)> = scanned
                    .iter()
                    .flat_map(|(host, list)| {
                        list.iter()
                            .flatten()
                            .map(move |candidate| (host.clone(), candidate.clone()))
                    })
                    .collect();
                retry_entries.sort_by_key(|(host, candidate)| {
                    Self::source_rank_key(target, host, candidate)
                });
                for (host, candidate) in &retry_entries {
                    let fallback = self.serving_fallback(target, state, &scanned, host, candidate);
                    match self
                        .attempt(
                            target,
                            state,
                            host,
                            candidate,
                            fallback,
                            &mut tried,
                            &primaries,
                            &cooled_sources,
                        )
                        .await
                    {
                        AttemptOutcome::Done => return Ok(()),
                        AttemptOutcome::SourceCooled(streak) => {
                            cooled_sources.push((candidate.identity.clone(), streak));
                        }
                        AttemptOutcome::Next => {}
                    }
                }
            }
            IdentityDecision::Wipe => {
                Self::clear_identity_state(state, target.expected_identity.is_none());
                return Ok(());
            }
            IdentityDecision::Keep | IdentityDecision::Conflict | IdentityDecision::Adopt(_) => {}
        }

        state.next_attempt = state.next_attempt.max(self.now() + 30_000.0);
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
        primaries: &[(UsageHost, UsageCandidate)],
        cooled_sources: &[(UsageIdentity, Option<u8>)],
    ) -> AttemptOutcome {
        if !self.matches_identity(target, state.identity.as_ref(), candidate, &host.host)
            || candidate
                .email
                .as_deref()
                .is_some_and(|email| !email_matches(target.expected_email.as_deref(), Some(email)))
        {
            return AttemptOutcome::Next;
        }
        let identity_key =
            identity_cooldown_key(&target.ccs_dir, &target.provider, &candidate.identity);
        let identity_cooled = self.cooldown_state(&target.ccs_dir, &identity_key);
        if identity_cooled.until > self.now() {
            state.next_attempt = state.next_attempt.max(identity_cooled.until);
            state.primary_failure = Some("rate_limited".into());
            return AttemptOutcome::Next;
        }
        let key = json_text(&json!([host.key(), candidate.locator]));
        if tried.contains(&key) {
            return AttemptOutcome::Next;
        }
        tried.push(key);
        let source_key = source_cooldown_key(&target.ccs_dir, &target.provider, host, candidate);
        let cooled = self.cooldown_state(&target.ccs_dir, &source_key);
        if cooled.until > self.now() {
            state.next_attempt = state.next_attempt.max(cooled.until);
            state.primary_failure = Some("rate_limited".into());
            return AttemptOutcome::SourceCooled(cooled.claude_429_streak);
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
            if target.uses_claude_cadence() {
                let previous = self.cooldown_state(&target.ccs_dir, &source_key);
                let s = (previous.claude_429_streak.unwrap_or(0) + 1).min(MAX_CLAUDE_429_STREAK);
                streak = Some(s);
                let floor = (provider_until - now) / 1000.0;
                if let Ok(delay) = failover::claude_delay_ms(&self.key(target), floor, s) {
                    until = now + delay;
                }
                state.primary_failure = Some("rate_limited".into());
            }
            let repeated_streak = cooled_sources
                .iter()
                .filter(|(identity, _)| same_identity(Some(identity), Some(&candidate.identity)))
                .filter_map(|(_, streak)| *streak)
                .max();
            let account_wide = cooled_sources
                .iter()
                .any(|(identity, _)| same_identity(Some(identity), Some(&candidate.identity)));
            if account_wide && target.uses_claude_cadence() {
                let s = repeated_streak
                    .unwrap_or(0)
                    .saturating_add(1)
                    .min(MAX_CLAUDE_429_STREAK)
                    .max(streak.unwrap_or(0));
                streak = Some(s);
                let floor = (provider_until - now) / 1000.0;
                if let Ok(delay) = failover::claude_delay_ms(&self.key(target), floor, s) {
                    until = now + delay;
                }
            }
            let held = self.hold_cooldown_inner(&target.ccs_dir, &source_key, until, streak);
            self.set_cooldown(&target.ccs_dir, &source_key, held, streak);
            state.next_attempt = state.next_attempt.max(provider_until);
            if account_wide {
                let identity_held =
                    self.hold_cooldown_inner(&target.ccs_dir, &identity_key, until, streak);
                self.set_cooldown(&target.ccs_dir, &identity_key, identity_held, streak);
                state.next_attempt = state.next_attempt.max(identity_held);
            }
        }
        let response = match response {
            Ok(value) => value,
            Err(_) => return AttemptOutcome::Next,
        };
        if response.get("action").and_then(Value::as_str) != Some("collect") {
            return AttemptOutcome::Next;
        }
        let matched_primary = primaries.iter().any(|(h, c)| {
            h.key() == host.key()
                && c.locator == candidate.locator
                && same_identity(Some(&c.identity), Some(&candidate.identity))
        });
        let primary_source =
            matched_primary || Self::uses_primary_selector_on(target, host, candidate);
        let failure_code = response
            .get("failureCode")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if primary_source {
            state.primary = Some(candidate.clone());
            state.primary_failure = failure_code.clone();
        }
        if failure_code.as_deref() == Some("needs_sign_in") {
            for selector in candidate
                .selectors
                .iter()
                .filter(|selector| selector.starts_with("aac-own-login:"))
            {
                if !state.own_sign_in.contains(selector) {
                    state.own_sign_in.push(selector.clone());
                }
            }
        }
        if target.provider == "claude"
            && primary_source
            && failure_code.as_deref() == Some("needs_sign_in")
            && (host.host == "mac" || host.host == "windows")
            && !state.primary_sign_in.contains(&host.host)
        {
            state.primary_sign_in.push(host.host.clone());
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
            let verified_elsewhere = state
                .saved
                .as_ref()
                .is_some_and(|saved| usage_rank(&saved.host) < usage_rank(&host.host));
            if !verified_elsewhere
                && same_identity(state.identity.as_ref(), Some(&candidate.identity))
            {
                state.mismatch_answered = true;
            }
            return AttemptOutcome::Next;
        }
        let resp_candidate = response.get("candidate").and_then(parse_candidate);
        let candidate_ok = resp_candidate.as_ref().is_some_and(|c| {
            c.locator == candidate.locator
                && c.revision == candidate.revision
                && same_identity(Some(&candidate.identity), Some(&c.identity))
        });
        if !candidate_ok {
            return if blocked {
                AttemptOutcome::Done
            } else {
                AttemptOutcome::Next
            };
        }
        if !self.matches_identity(target, state.identity.as_ref(), candidate, &host.host) {
            return AttemptOutcome::Next;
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
            return if blocked {
                AttemptOutcome::Done
            } else {
                AttemptOutcome::Next
            };
        };
        if !reading.has_usage()
            || !email_matches(target.expected_email.as_deref(), reading.email.as_deref())
        {
            return if blocked {
                AttemptOutcome::Done
            } else {
                AttemptOutcome::Next
            };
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
                return if blocked {
                    AttemptOutcome::Done
                } else {
                    AttemptOutcome::Next
                };
            }
        }
        if target.provider == "claude"
            && primary_source
            && reading.status == "ok"
            && (host.host == "mac" || host.host == "windows")
        {
            state.primary_sign_in.retain(|h| h != &host.host);
        }
        let newer = state.saved.as_ref().is_none_or(|s| {
            parse_opt(reading.sampled_at.as_deref()) >= parse_opt(s.reading.sampled_at.as_deref())
        });
        if newer {
            let retained =
                self.retain_extras(target, state, reading.clone(), candidate, &host.host);
            state.saved = Some(SavedReading {
                reading: retained,
                candidate: candidate.clone(),
                host: host.host.clone(),
                source_host_key: windows_claude_source_key(target, host),
                fallback,
            });
            if reading.status == "ok" {
                state
                    .own_sign_in
                    .retain(|selector| !candidate.selectors.contains(selector));
            }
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
            return AttemptOutcome::Done;
        }
        if target.uses_claude_cadence() && reading.status == "ok" && failure_code.is_none() {
            let now = self.now();
            let cooldown = self.cooldown_state(&target.ccs_dir, &source_key);
            let streak = cooldown.step_down_streak();
            let floor = read_refresh_seconds(&target.ccs_dir).max(
                response
                    .get("refreshAfterSeconds")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0),
            );
            if let Ok(delay) = failover::claude_delay_ms(&self.key(target), floor, streak) {
                state.next_attempt = state.next_attempt.max(now + delay);
            }
            if cooldown.claude_429_streak.is_some_and(|n| n > 0) {
                let requested = if streak > 0 { state.next_attempt } else { now };
                let until =
                    self.hold_cooldown_inner(&target.ccs_dir, &source_key, requested, Some(streak));
                self.set_cooldown(&target.ccs_dir, &source_key, until, Some(streak));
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
            return AttemptOutcome::Done;
        }
        if failure_code.is_none()
            && let Some(refresh_after) = response.get("refreshAfterSeconds").and_then(Value::as_f64)
            && refresh_after > 0.0
        {
            state.next_attempt = state
                .next_attempt
                .max(self.now() + refresh_after.min(86_400.0) * 1000.0);
            return AttemptOutcome::Done;
        }
        if reading.status == "ok" {
            AttemptOutcome::Done
        } else {
            AttemptOutcome::Next
        }
    }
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
            state.primary_failure.as_deref() == Some("rate_limited") && state.next_attempt > now;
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
            } else if state.primary_failure.as_deref() == Some("rate_limited") {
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
            } else if state.primary_failure.as_deref() == Some("rate_limited") {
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
        if target.provider == "claude"
            || saved.host != result.get("platform").and_then(Value::as_str).unwrap_or("")
        {
            result["host"] = json!(saved.host);
        } else {
            result.as_object_mut().map(|m| m.remove("host"));
        }
        self.with_sign_in(target, result, &state)
    }

    fn with_sign_in(&self, target: &UsageFailoverTarget, account: Value, state: &State) -> Value {
        let mut account = account;
        let message_for = |code: &str| -> Option<&'static str> {
            match code {
                "needs_sign_in" => Some("Sign in again on the configured source to refresh usage."),
                "no_browser_cookie" => {
                    Some("Connect a browser quota session for the configured account.")
                }
                "choose_team" => Some("Choose a team in the configured browser quota session."),
                "inactive_subscription" => Some("The configured account subscription is inactive."),
                "rate_limited" => {
                    Some("Usage refresh is rate limited. The provider cooldown is being respected.")
                }
                "identity_mismatch" | "account_mismatch" => {
                    Some("The configured source no longer matches this account.")
                }
                "source_changed" => {
                    Some("The configured sign-in changed; usage will refresh shortly.")
                }
                "identity_unavailable" => {
                    Some("The configured account identity could not be verified.")
                }
                "plan_mismatch" => {
                    Some("The configured quota session no longer matches this subscription.")
                }
                "team_mismatch" => {
                    Some("The configured quota session no longer matches this team.")
                }
                _ => None,
            }
        };
        let code = state.primary_failure.clone();
        let requires_sign_in = code
            .as_deref()
            .is_some_and(|c| ["needs_sign_in", "no_browser_cookie", "choose_team"].contains(&c));
        if let Some(code) = &code
            && let Some(message) = message_for(code)
        {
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
            if status != "needs_sign_in"
                && (!has_usage_value(&account) || (requires_sign_in && provider != "claude"))
            {
                account["status"] = json!(if requires_sign_in {
                    "needs_sign_in"
                } else {
                    "unavailable"
                });
                account["message"] = json!(message);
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
            fields.remove("aacOwnSignInNeeded");
            if !signed_out.is_empty() {
                let field = if Self::other_claude_login_works(target, state) {
                    "claudeDesktopSignedOut"
                } else {
                    "signInNeeded"
                };
                fields.insert(field.into(), json!(signed_out));
            }
            if !state.own_sign_in.is_empty() {
                fields.insert(
                    "aacOwnSignInNeeded".into(),
                    json!(state.own_sign_in.clone()),
                );
            }
        }
        account
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aac_files::registry;
    use std::collections::BTreeMap;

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
            w_failover["source"], "Verified quota on Mac",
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
    async fn partial_incomplete_selector_leaves_unread_windows_profiles_unavailable() {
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
        assert_eq!(c_row["status"], "unavailable", "{c_row}");
        assert_eq!(c_row["windows"], json!([]));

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
        let w_unavailable = coordinator.collect(&work_target, &work_tmpl).await;
        assert_eq!(w_unavailable["status"], "unavailable", "{w_unavailable}");
        assert_eq!(w_unavailable["windows"], json!([]));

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
        assert_eq!(w_peer["source"], "Verified quota on Mac", "{w_peer}");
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
        assert_eq!(swapped_row["status"], "unavailable", "{swapped_row}");
        assert_eq!(swapped_row["windows"], json!([]));
        assert!(swapped_row["sampledAt"].is_null());
        assert_eq!(coordinator.reading_identity(&desktop_target), None);
        let peeked = coordinator.peek(&desktop_target, &desktop_tmpl);
        assert_eq!(peeked["status"], "unavailable", "{peeked}");
        assert_eq!(peeked["windows"], json!([]));
        let healthy = coordinator.collect(&work_target, &work_tmpl).await;
        assert_eq!(healthy["status"], "ok", "{healthy}");
        assert_eq!(healthy["source"], "Verified quota on Mac", "{healthy}");
        assert_eq!(healthy["windows"][0]["usedPercent"], 52.0);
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
            let at = aac_num::ecma::to_iso_string(self.now() as i64).expect("iso");
            self.reply(alias, "collect", json!({
                "version":1,"action":"collect","failureCode":null,
                "sample":{"status":"ok","email":"owner@example.test","sampledAt":at,"fetchedAt":at,
                    "windows":[{"key":"five_hour","label":"5-hour limit","usedPercent":percent}]}
            }));
        }

        fn advance(&self) {
            *self.now.lock().expect("clock") += 600_000.0;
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
        json!({
            "locator":locator.repeat(64), "revision":"2".repeat(64), "selectors":selectors,
            "identity":{"kind":"claude-account-org-v1","key":"a".repeat(64)}, "email":"owner@example.test"
        })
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
    async fn unread_windows_claude_code_login_drops_its_cached_fallback_quota() {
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
        let unavailable = restarted.collect(&target, &template).await;
        assert_eq!(unavailable["status"], "unavailable", "{unavailable}");
        assert_eq!(unavailable["windows"], json!([]));
        assert_eq!(restarted.reading_identity(&target), None);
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
        let unavailable = restarted.collect(&target, &template).await;
        assert_eq!(unavailable["status"], "unavailable", "{unavailable}");
        assert_eq!(unavailable["windows"], json!([]));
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

    #[test]
    fn usage_rank_falls_back_to_computers_object_position() {
        let values = json!({
            "first": {"usageOrder": 20},
            "second": {},
            "third": {"usageOrder": 4},
            "fourth": {}
        });
        assert_eq!(usage_rank_in(&values, "first"), 20);
        assert_eq!(usage_rank_in(&values, "second"), (1_u64 << 32) + 1);
        assert_eq!(usage_rank_in(&values, "third"), 4);
        assert_eq!(usage_rank_in(&values, "fourth"), (1_u64 << 32) + 3);
        assert_eq!(usage_rank_in(&values, "missing"), u64::MAX);
        assert!(
            usage_rank_in(&values, "second") > usage_rank_in(&values, "third"),
            "a host without an explicit order never beats one with order 4"
        );
    }

    type FleetInventories = HashMap<(Option<String>, Option<String>), Result<Value, ()>>;
    type FleetCollects = HashMap<(String, String), Result<Value, ()>>;

    struct FleetFixture {
        now: Mutex<f64>,
        hosts: Vec<UsageHost>,
        inventories: Mutex<FleetInventories>,
        inventory_calls: Mutex<Vec<Option<String>>>,
        collects: Mutex<FleetCollects>,
        collect_calls: Mutex<Vec<(Option<String>, String)>>,
    }

    impl FailoverDeps for FleetFixture {
        fn transport<'a>(
            &'a self,
            host: &'a UsageHost,
            request: &'a Value,
        ) -> Pin<Box<dyn Future<Output = Result<Value, ()>> + Send + 'a>> {
            Box::pin(async move {
                let alias = host.ssh_host.clone();
                if request["action"] == "inventory" {
                    self.inventory_calls
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push(alias.clone());
                    let profile = request
                        .get("claudeProfile")
                        .and_then(|p| p.get("id"))
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    return self
                        .inventories
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .get(&(alias, profile))
                        .cloned()
                        .unwrap_or_else(|| {
                            Ok(json!({"version":1,"action":"inventory","candidates":[]}))
                        });
                }
                let locator = request["candidate"]["locator"]
                    .as_str()
                    .unwrap_or("")
                    .to_owned();
                self.collect_calls
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push((host.ssh_host.clone(), locator.clone()));
                match self
                    .collects
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&(host.host.clone(), locator))
                    .cloned()
                {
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
            Box::pin(async { self.hosts.clone() })
        }

        fn now(&self) -> f64 {
            *self.now.lock().unwrap_or_else(|e| e.into_inner())
        }
    }

    fn fleet_host(host: &str, alias: &str) -> UsageHost {
        UsageHost {
            host: host.into(),
            platform: host.into(),
            ssh_host: Some(alias.into()),
        }
    }

    fn fleet() -> Arc<FleetFixture> {
        Arc::new(FleetFixture {
            now: Mutex::new(1_796_220_000_000.0),
            hosts: vec![
                fleet_host("ubuntu", "fleet-ubuntu"),
                fleet_host("mac", "fleet-mac"),
                fleet_host("windows", "fleet-windows"),
            ],
            inventories: Mutex::new(HashMap::new()),
            inventory_calls: Mutex::new(Vec::new()),
            collects: Mutex::new(HashMap::new()),
            collect_calls: Mutex::new(Vec::new()),
        })
    }

    fn fleet_candidate(locator: &str, selectors: &[&str], key: &str, email: &str) -> Value {
        json!({
            "locator": locator.repeat(64), "selectors": selectors, "revision": "2".repeat(64),
            "identity": {"kind":"claude-account-org-v1","key":key.repeat(64)},
            "email": email, "plan": "Max"
        })
    }

    fn fleet_inventory(
        fixture: &FleetFixture,
        alias: &str,
        profile: Option<&str>,
        value: Result<Value, ()>,
    ) {
        fixture
            .inventories
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert((Some(alias.to_owned()), profile.map(str::to_owned)), value);
    }

    fn fleet_now_iso(fixture: &FleetFixture) -> String {
        let now = *fixture.now.lock().unwrap_or_else(|e| e.into_inner());
        aac_num::ecma::to_iso_string(now as i64).expect("iso")
    }

    fn fleet_ok_collect(
        fixture: &FleetFixture,
        host: &str,
        locator: &str,
        email: &str,
        percent: f64,
    ) {
        let at = fleet_now_iso(fixture);
        fleet_collect_reply(
            fixture,
            host,
            locator,
            json!({
                "version":1,"action":"collect","failureCode":null,
                "claudeHttp":[{"stage":"oauth_usage","status":200}],
                "sample":{"status":"ok","email":email,"plan":"Max","sampledAt":at,"fetchedAt":at,
                    "windows":[{"key":"five_hour","label":"5-hour limit","usedPercent":percent}]}
            }),
        );
    }

    fn fleet_collect_reply(fixture: &FleetFixture, host: &str, locator: &str, reply: Value) {
        fixture
            .collects
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert((host.to_owned(), locator.repeat(64)), Ok(reply));
    }

    fn fleet_target(ccs: &Path, email: &str) -> UsageFailoverTarget {
        UsageFailoverTarget {
            account_id: "claude:default".into(),
            provider: "claude".into(),
            ccs_dir: ccs.to_owned(),
            binding: r#"{"id":"default","email":"owner@example.test"}"#.into(),
            primary_sources: vec![PrimarySource {
                host: fleet_host("windows", "fleet-windows"),
                selector: "claude-desktop-profile:default".into(),
                claude_profile: Some(json!({"id":"default","email":email,"isDefault":true})),
            }],
            expected_email: Some(email.into()),
            expected_identity: None,
        }
    }

    fn fleet_template(email: &str) -> Value {
        json!({
            "id":"claude:default","provider":"claude","platform":"windows",
            "source":"Claude desktop on Windows","status":"unavailable",
            "email":email,"windows":[]
        })
    }

    fn fleet_advance(fixture: &FleetFixture, ms: f64) {
        *fixture.now.lock().unwrap_or_else(|e| e.into_inner()) += ms;
    }

    fn fleet_inventory_calls(fixture: &FleetFixture) -> Vec<Option<String>> {
        fixture
            .inventory_calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn fleet_calls(fixture: &FleetFixture) -> Vec<(Option<String>, String)> {
        fixture
            .collect_calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn fleet_cli_inventory(
        fixture: &FleetFixture,
        alias: &str,
        locator: &str,
        key: &str,
        email: &str,
    ) {
        let cli = fleet_candidate(locator, &["discover", "claude-profile:default"], key, email);
        fleet_inventory(
            fixture,
            alias,
            None,
            Ok(json!({"version":1,"action":"inventory","candidates":[cli]})),
        );
    }

    fn fleet_desktop_inventory(fixture: &FleetFixture, email: &str) {
        let desktop = fleet_candidate(
            "1",
            &["claude-desktop-profile:default", "claude-profile:default"],
            "a",
            email,
        );
        fleet_inventory(
            fixture,
            "fleet-windows",
            Some("default"),
            Ok(json!({"version":1,"action":"inventory","candidates":[desktop]})),
        );
    }

    #[test]
    fn decide_identity_decision_table() {
        fn id(key: &str) -> UsageIdentity {
            UsageIdentity {
                kind: "claude-account-org-v1".into(),
                key: key.into(),
            }
        }
        fn host(readable: bool, keys: &[&str]) -> HostIdentityEvidence {
            HostIdentityEvidence {
                readable,
                identities: keys.iter().map(|key| id(key)).collect(),
                signed_out_primary: false,
            }
        }
        let a = id("a");
        let b = id("b");
        type DecideCase = (
            Option<UsageIdentity>,
            Option<UsageIdentity>,
            Vec<HostIdentityEvidence>,
            Vec<UsageIdentity>,
            bool,
            IdentityDecision,
        );
        let cases: Vec<DecideCase> = vec![
            (
                None,
                None,
                vec![host(true, &["a"]), host(true, &["a"])],
                vec![],
                false,
                IdentityDecision::Adopt(a.clone()),
            ),
            (
                None,
                None,
                vec![host(true, &["a"]), host(true, &["b"])],
                vec![],
                false,
                IdentityDecision::Conflict,
            ),
            (
                None,
                None,
                vec![host(true, &[])],
                vec![],
                false,
                IdentityDecision::Keep,
            ),
            (
                Some(a.clone()),
                None,
                vec![host(true, &["a"]), host(true, &["b"])],
                vec![],
                false,
                IdentityDecision::Conflict,
            ),
            (
                Some(a.clone()),
                None,
                vec![host(true, &["a"])],
                vec![],
                false,
                IdentityDecision::Keep,
            ),
            (
                Some(a.clone()),
                None,
                vec![host(true, &["b"]), host(true, &["b"])],
                vec![],
                false,
                IdentityDecision::Adopt(b.clone()),
            ),
            (
                Some(a.clone()),
                None,
                vec![host(true, &["b"]), host(false, &[])],
                vec![],
                false,
                IdentityDecision::Keep,
            ),
            (
                Some(a.clone()),
                None,
                vec![host(true, &[]), host(true, &[])],
                vec![],
                false,
                IdentityDecision::Wipe,
            ),
            (
                Some(a.clone()),
                None,
                vec![host(true, &["b"]), host(true, &["c"])],
                vec![],
                false,
                IdentityDecision::Conflict,
            ),
            (
                Some(a.clone()),
                Some(b.clone()),
                vec![host(true, &["a"])],
                vec![],
                false,
                IdentityDecision::Adopt(b.clone()),
            ),
            (
                Some(a.clone()),
                None,
                vec![host(true, &["a"])],
                vec![],
                true,
                IdentityDecision::Wipe,
            ),
            (
                None,
                None,
                vec![host(true, &["a"])],
                vec![b.clone()],
                false,
                IdentityDecision::Conflict,
            ),
            (
                Some(a.clone()),
                None,
                vec![HostIdentityEvidence {
                    readable: true,
                    identities: vec![],
                    signed_out_primary: true,
                }],
                vec![],
                false,
                IdentityDecision::Keep,
            ),
        ];
        for (index, (current, expected, hosts, answered, mismatch, want)) in
            cases.into_iter().enumerate()
        {
            let got = decide_identity(
                current.as_ref(),
                expected.as_ref(),
                &hosts,
                &answered,
                mismatch,
                current.is_some()
                    && hosts.iter().any(|host| {
                        host.identities
                            .iter()
                            .any(|seen| same_identity(Some(seen), current.as_ref()))
                    }),
            );
            assert_eq!(got, want, "decision table row {index}");
        }
    }

    fn fleet_setup() -> (
        Arc<FleetFixture>,
        UsageFailoverTarget,
        Value,
        tempfile::TempDir,
    ) {
        let dir = tempfile::tempdir().expect("ccs");
        let fixture = fleet();
        let target = fleet_target(dir.path(), "owner@example.test");
        let template = fleet_template("owner@example.test");
        (fixture, target, template, dir)
    }

    #[tokio::test]
    async fn ubuntu_claude_code_leads_the_windows_desktop_when_both_answer() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        fleet_desktop_inventory(&fixture, email);
        fleet_cli_inventory(&fixture, "fleet-ubuntu", "7", "a", email);
        fleet_ok_collect(&fixture, "windows", "1", email, 30.0);
        fleet_ok_collect(&fixture, "ubuntu", "7", email, 33.0);
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(row["status"], "ok", "{row}");
        assert_eq!(row["windows"][0]["usedPercent"], 33.0, "{row}");
        assert_eq!(row["host"], "ubuntu", "{row}");
        assert_eq!(
            fleet_calls(&fixture),
            [(Some("fleet-ubuntu".to_owned()), "7".repeat(64))],
            "the windows desktop is never called when the ubuntu login answers: {row}"
        );
    }

    #[tokio::test]
    async fn cleanly_empty_windows_desktop_answer_falls_back_to_ubuntu_claude_code() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        fleet_inventory(
            &fixture,
            "fleet-windows",
            Some("default"),
            Ok(json!({"version":1,"action":"inventory","candidates":[]})),
        );
        fleet_cli_inventory(&fixture, "fleet-ubuntu", "7", "a", email);
        fleet_ok_collect(&fixture, "ubuntu", "7", email, 41.0);
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(row["status"], "ok", "{row}");
        assert_eq!(row["windows"][0]["usedPercent"], 41.0, "{row}");
        assert_eq!(row["host"], "ubuntu", "{row}");
    }

    #[tokio::test]
    async fn undecryptable_windows_desktop_cache_falls_back_to_ubuntu_claude_code() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        fleet_inventory(
            &fixture,
            "fleet-windows",
            Some("default"),
            Ok(json!({"version":1,"action":"inventory","candidates":[],
                "incompleteSelectors":["claude-desktop-profile:default","claude-profile:default"]})),
        );
        fleet_cli_inventory(&fixture, "fleet-ubuntu", "7", "a", email);
        fleet_ok_collect(&fixture, "ubuntu", "7", email, 42.0);
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(row["status"], "ok", "{row}");
        assert_eq!(row["windows"][0]["usedPercent"], 42.0, "{row}");
        assert_eq!(row["host"], "ubuntu", "{row}");
    }

    #[tokio::test]
    async fn signed_out_ubuntu_login_falls_back_to_the_windows_desktop() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        let expired = fleet_candidate(
            "1",
            &["claude-desktop-profile:default", "claude-profile:default"],
            "a",
            email,
        );
        fleet_inventory(
            &fixture,
            "fleet-windows",
            Some("default"),
            Ok(json!({"version":1,"action":"inventory","candidates":[expired]})),
        );
        fleet_cli_inventory(&fixture, "fleet-ubuntu", "7", "a", email);
        fleet_collect_reply(
            &fixture,
            "ubuntu",
            "7",
            json!({"version":1,"action":"collect","sample":null,"failureCode":"needs_sign_in"}),
        );
        fleet_ok_collect(&fixture, "windows", "1", email, 49.0);
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(row["status"], "ok", "{row}");
        assert_eq!(row["windows"][0]["usedPercent"], 49.0, "{row}");
        assert_eq!(row["host"], "windows", "{row}");
        assert_eq!(
            fleet_calls(&fixture),
            [
                (Some("fleet-ubuntu".to_owned()), "7".repeat(64)),
                (Some("fleet-windows".to_owned()), "1".repeat(64)),
            ],
            "the signed-out ubuntu login is tried first, then the windows desktop answers: {row}"
        );
    }

    #[tokio::test]
    async fn unreachable_windows_computer_falls_back_to_ubuntu_claude_code() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        fleet_inventory(&fixture, "fleet-windows", Some("default"), Err(()));
        fleet_cli_inventory(&fixture, "fleet-ubuntu", "7", "a", email);
        fleet_ok_collect(&fixture, "ubuntu", "7", email, 43.0);
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(row["status"], "ok", "{row}");
        assert_eq!(row["windows"][0]["usedPercent"], 43.0, "{row}");
        assert_eq!(row["host"], "ubuntu", "{row}");
    }

    #[tokio::test]
    async fn throttled_login_cools_alone_and_the_next_refresh_reads_the_next_source() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        fleet_desktop_inventory(&fixture, email);
        fleet_cli_inventory(&fixture, "fleet-ubuntu", "7", "a", email);
        fleet_collect_reply(
            &fixture,
            "ubuntu",
            "7",
            json!({"version":1,"action":"collect","sample":null,"failureCode":"rate_limited",
                "retryAfterSeconds":60,"claudeHttp":[{"stage":"oauth_usage","status":429,"retryAfterSeconds":60}]}),
        );
        fleet_ok_collect(&fixture, "windows", "1", email, 44.0);
        let first = coordinator.collect(&target, &template).await;
        assert_eq!(first["status"], "unavailable", "{first}");
        assert_eq!(
            fleet_calls(&fixture),
            [(Some("fleet-ubuntu".to_owned()), "7".repeat(64))],
            "one provider call per refresh: the throttled answer ends the chain"
        );

        fleet_advance(&fixture, 61_000.0);
        let second = coordinator.collect(&target, &template).await;
        assert_eq!(second["status"], "ok", "{second}");
        assert_eq!(second["windows"][0]["usedPercent"], 44.0, "{second}");
        assert_eq!(second["host"], "windows", "{second}");
        assert_eq!(
            fleet_calls(&fixture),
            [
                (Some("fleet-ubuntu".to_owned()), "7".repeat(64)),
                (Some("fleet-windows".to_owned()), "1".repeat(64)),
            ],
            "the cooled ubuntu login is skipped and the windows desktop answers: {second}"
        );
    }

    #[tokio::test]
    async fn two_throttled_logins_hold_the_identity_before_a_third_call() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        fleet_cli_inventory(&fixture, "fleet-ubuntu", "7", "a", email);
        fleet_cli_inventory(&fixture, "fleet-mac", "8", "a", email);
        let throttled = json!({"version":1,"action":"collect","sample":null,"failureCode":"rate_limited",
            "retryAfterSeconds":60,"claudeHttp":[{"stage":"oauth_usage","status":429,"retryAfterSeconds":60}]});
        fleet_collect_reply(&fixture, "ubuntu", "7", throttled.clone());
        fleet_collect_reply(&fixture, "mac", "8", throttled);
        let first = coordinator.collect(&target, &template).await;
        assert_eq!(first["status"], "unavailable", "{first}");
        assert_eq!(
            fleet_calls(&fixture),
            [(Some("fleet-ubuntu".to_owned()), "7".repeat(64))],
            "the first 429 ends that refresh: {first}"
        );

        fleet_advance(&fixture, 61_000.0);
        let second = coordinator.collect(&target, &template).await;
        assert_eq!(second["status"], "unavailable", "{second}");
        assert_eq!(
            fleet_calls(&fixture),
            [
                (Some("fleet-ubuntu".to_owned()), "7".repeat(64)),
                (Some("fleet-mac".to_owned()), "8".repeat(64)),
            ],
            "the cooled first login is skipped and the second login is the one new call: {second}"
        );
        let held_until = coordinator.cooldown_until(&target);
        let now = *fixture.now.lock().unwrap_or_else(|e| e.into_inner());
        assert!(
            held_until > now + 60_000.0,
            "the second 429 holds the identity with backoff, until={held_until} now={now}"
        );

        fleet_advance(&fixture, 61_000.0);
        let held = coordinator.collect(&target, &template).await;
        assert_eq!(held["status"], "unavailable", "{held}");
        assert_eq!(
            fleet_calls(&fixture).len(),
            2,
            "no third provider call while the identity hold lasts: {held}"
        );

        let now = *fixture.now.lock().unwrap_or_else(|e| e.into_inner());
        fleet_advance(&fixture, held_until - now + 1_000.0);
        fleet_ok_collect(&fixture, "ubuntu", "7", email, 51.0);
        let recovered = coordinator.collect(&target, &template).await;
        assert_eq!(recovered["status"], "ok", "{recovered}");
        assert_eq!(recovered["windows"][0]["usedPercent"], 51.0, "{recovered}");
        assert_eq!(fleet_calls(&fixture).len(), 3, "{recovered}");
    }

    #[tokio::test]
    async fn http_401_with_claude_http_evidence_falls_back_in_the_same_refresh() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        fleet_desktop_inventory(&fixture, email);
        fleet_cli_inventory(&fixture, "fleet-ubuntu", "7", "a", email);
        fleet_collect_reply(
            &fixture,
            "ubuntu",
            "7",
            json!({"version":1,"action":"collect","sample":null,"failureCode":"needs_sign_in",
                "candidate":fleet_candidate("7", &["discover", "claude-profile:default"], "a", email),
                "claudeHttp":[{"stage":"oauth_profile","status":401,"retryAfterSeconds":null}]}),
        );
        fleet_ok_collect(&fixture, "windows", "1", email, 49.0);
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(row["status"], "ok", "401 falls back in same refresh: {row}");
        assert_eq!(row["host"], "windows", "{row}");
        assert_eq!(
            fleet_calls(&fixture),
            [
                (Some("fleet-ubuntu".to_owned()), "7".repeat(64)),
                (Some("fleet-windows".to_owned()), "1".repeat(64)),
            ],
            "{row}"
        );
    }

    #[tokio::test]
    async fn identity_hold_blocks_reinventory_and_keeps_rate_limited_reason() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        fleet_cli_inventory(&fixture, "fleet-ubuntu", "7", "a", email);
        fleet_cli_inventory(&fixture, "fleet-mac", "8", "a", email);
        fleet_ok_collect(&fixture, "ubuntu", "7", email, 40.0);
        let first = coordinator.collect(&target, &template).await;
        assert_eq!(first["status"], "ok", "{first}");
        let throttled = json!({"version":1,"action":"collect","sample":null,"failureCode":"rate_limited",
            "retryAfterSeconds":60,"claudeHttp":[{"stage":"oauth_usage","status":429,"retryAfterSeconds":60}]});
        fleet_collect_reply(&fixture, "ubuntu", "7", throttled.clone());
        fleet_collect_reply(&fixture, "mac", "8", throttled);
        fleet_advance(&fixture, 500_000.0);
        let _ = coordinator.collect(&target, &template).await;
        fleet_advance(&fixture, 61_000.0);
        let _ = coordinator.collect(&target, &template).await;
        let held_until = coordinator.cooldown_until(&target);
        let inv_before = fleet_inventory_calls(&fixture).len();
        fleet_advance(&fixture, 1_000.0);
        let held = coordinator.collect(&target, &template).await;
        assert_eq!(
            fleet_inventory_calls(&fixture).len(),
            inv_before,
            "no fleet inventory while the identity hold blocks: {held}"
        );
        assert_eq!(held["cacheReason"], "rate_limited", "{held}");
        let _ = held_until;
    }

    #[tokio::test]
    async fn single_persist_under_identity_hold_writes_identical_state_across_restart() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        fleet_cli_inventory(&fixture, "fleet-ubuntu", "7", "a", email);
        fleet_cli_inventory(&fixture, "fleet-mac", "8", "a", email);
        fleet_ok_collect(&fixture, "ubuntu", "7", email, 40.0);
        let first = coordinator.collect(&target, &template).await;
        assert_eq!(first["status"], "ok", "{first}");

        let throttled = json!({
            "version": 1,
            "action": "collect",
            "sample": null,
            "failureCode": "rate_limited",
            "retryAfterSeconds": 60,
            "claudeHttp": [{"stage": "oauth_usage", "status": 429, "retryAfterSeconds": 60}]
        });
        fleet_collect_reply(&fixture, "ubuntu", "7", throttled.clone());
        fleet_collect_reply(&fixture, "mac", "8", throttled);
        fleet_advance(&fixture, 500_000.0);
        let _ = coordinator.collect(&target, &template).await;
        fleet_advance(&fixture, 61_000.0);
        let _ = coordinator.collect(&target, &template).await;

        let identity = UsageIdentity {
            kind: "claude-account-org-v1".into(),
            key: "a".repeat(64),
        };
        let identity_key = identity_cooldown_key(&target.ccs_dir, &target.provider, &identity);
        let now = fixture.now();
        let long_until = now + 300_000.0;
        let key = coordinator.key(&target);
        let mut reset_state = coordinator.load(&target, &key);
        reset_state.next_attempt = 0.0;
        reset_state.fresh = Some(true);
        reset_state.primary_failure = None;
        coordinator.persist(&target, &mut reset_state);

        let restarted = FailoverCoordinator::new(fixture.clone(), collection_owners());
        let _ = restarted.cooldowns.lock().expect("cooldown lock").insert(
            identity_key.clone(),
            Cooldown {
                until: long_until,
                claude_429_streak: Some(2),
            },
        );

        fixture.inventory_calls.lock().expect("inv lock").clear();
        let held = restarted.collect(&target, &template).await;
        assert_eq!(held["status"], "cached", "{held}");
        assert_eq!(held["cacheReason"], "rate_limited", "{held}");
        assert!(
            fleet_inventory_calls(&fixture).is_empty(),
            "identity hold must return before scanning hosts"
        );
        let on_disk = contract::read_private_cache(&restarted.file(&target));
        assert_eq!(on_disk["fresh"], json!(false), "{on_disk}");
        assert_eq!(
            on_disk["primaryFailure"],
            json!("rate_limited"),
            "{on_disk}"
        );
        assert!(
            on_disk["nextAttempt"].as_f64().unwrap_or(0.0) >= long_until,
            "persisted nextAttempt must reflect the cooldown floor: {on_disk}"
        );
        assert_eq!(
            on_disk["identity"]["key"],
            json!("a".repeat(64)),
            "{on_disk}"
        );
        assert!(
            on_disk["saved"].is_object(),
            "saved reading stays intact: {on_disk}"
        );

        fleet_advance(&fixture, 301_000.0);
        fleet_ok_collect(&fixture, "ubuntu", "7", email, 45.0);
        let recovered = restarted.collect(&target, &template).await;
        assert_eq!(recovered["status"], "ok", "{recovered}");
        assert_eq!(recovered["windows"][0]["usedPercent"], 45.0, "{recovered}");
        let after_disk = contract::read_private_cache(&restarted.file(&target));
        assert_eq!(after_disk["fresh"], json!(true), "{after_disk}");
        assert!(after_disk["primaryFailure"].is_null(), "{after_disk}");
    }

    #[tokio::test]
    async fn source_cooldown_keeps_rate_limited_reason_after_provider_until() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        fleet_cli_inventory(&fixture, "fleet-ubuntu", "7", "a", email);
        fleet_inventory(
            &fixture,
            "fleet-mac",
            None,
            Ok(json!({"version":1,"action":"inventory","candidates":[]})),
        );
        fleet_inventory(
            &fixture,
            "fleet-windows",
            Some("default"),
            Ok(json!({"version":1,"action":"inventory","candidates":[]})),
        );
        fleet_ok_collect(&fixture, "ubuntu", "7", email, 40.0);
        assert_eq!(
            coordinator.collect(&target, &template).await["status"],
            "ok"
        );
        fleet_collect_reply(
            &fixture,
            "ubuntu",
            "7",
            json!({"version":1,"action":"collect","sample":null,"failureCode":"rate_limited",
                "retryAfterSeconds":60,"claudeHttp":[{"stage":"oauth_usage","status":429,"retryAfterSeconds":60}]}),
        );
        fleet_advance(&fixture, 500_000.0);
        let throttled_row = coordinator.collect(&target, &template).await;
        assert_eq!(
            throttled_row["cacheReason"], "rate_limited",
            "{throttled_row}"
        );
        fleet_advance(&fixture, 61_000.0);
        let later = coordinator.collect(&target, &template).await;
        assert_eq!(
            later["cacheReason"], "rate_limited",
            "source cooldown must not be clobbered after provider_until: {later}"
        );
    }

    #[tokio::test]
    async fn orphan_own_folder_is_never_read() {
        let (fixture, target, template, _dir) = fleet_setup();
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        let orphan = fleet_candidate("9", &["aac-own-login:orphan"], "a", "removed@example.test");
        fleet_inventory(
            &fixture,
            "fleet-ubuntu",
            None,
            Ok(json!({"version":1,"action":"inventory","candidates":[orphan]})),
        );
        fleet_ok_collect(&fixture, "ubuntu", "9", "removed@example.test", 10.0);
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(row["status"], "unavailable", "{row}");
        assert!(
            fleet_calls(&fixture).is_empty(),
            "an orphan own folder is never read: {:?}",
            fleet_calls(&fixture)
        );
    }

    #[tokio::test]
    async fn conflicting_mac_desktop_peer_blocks_identity_adoption() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        fleet_inventory(
            &fixture,
            "fleet-windows",
            Some("default"),
            Ok(json!({"version":1,"action":"inventory","candidates":[]})),
        );
        fleet_cli_inventory(&fixture, "fleet-ubuntu", "7", "a", email);
        let mac_desktop = fleet_candidate(
            "8",
            &["claude-desktop-profile:default", "claude-profile:default"],
            "b",
            email,
        );
        fleet_inventory(
            &fixture,
            "fleet-mac",
            None,
            Ok(json!({"version":1,"action":"inventory","candidates":[mac_desktop]})),
        );
        fleet_ok_collect(&fixture, "ubuntu", "7", email, 33.0);
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(
            row["status"], "unavailable",
            "conflict adopts no identity: {row}"
        );
        assert!(
            fleet_calls(&fixture).is_empty(),
            "no collect without identity: {row}"
        );
        assert_eq!(coordinator.reading_identity(&target), None, "{row}");
    }

    #[tokio::test]
    async fn mac_desktop_bootstraps_and_covers_signed_out_windows() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        fleet_inventory(
            &fixture,
            "fleet-windows",
            Some("default"),
            Ok(json!({"version":1,"action":"inventory","candidates":[],
                "signInNeededSelectors":["claude-desktop-profile:default"]})),
        );
        let mac_desktop = fleet_candidate(
            "8",
            &["claude-desktop-profile:default", "claude-profile:default"],
            "a",
            email,
        );
        fleet_inventory(
            &fixture,
            "fleet-mac",
            None,
            Ok(json!({"version":1,"action":"inventory","candidates":[mac_desktop]})),
        );
        fleet_ok_collect(&fixture, "mac", "8", email, 29.0);
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(row["status"], "ok", "mac desktop bootstraps: {row}");
        assert_eq!(row["host"], "mac", "{row}");
        assert_eq!(row["claudeDesktopSignedOut"], json!(["windows"]), "{row}");
    }

    #[tokio::test]
    async fn wrong_account_windows_desktop_never_hijacks_healthy_ubuntu() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        let wrong = fleet_candidate(
            "1",
            &["claude-desktop-profile:default", "claude-profile:default"],
            "b",
            email,
        );
        fleet_inventory(
            &fixture,
            "fleet-windows",
            Some("default"),
            Ok(json!({"version":1,"action":"inventory","candidates":[wrong]})),
        );
        fleet_cli_inventory(&fixture, "fleet-ubuntu", "7", "a", email);
        fleet_ok_collect(&fixture, "ubuntu", "7", email, 37.0);
        fleet_collect_reply(
            &fixture,
            "windows",
            "1",
            json!({"version":1,"action":"collect","sample":null,"failureCode":"identity_mismatch"}),
        );
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(row["status"], "ok", "{row}");
        assert_eq!(row["host"], "ubuntu", "{row}");
        assert_eq!(row["windows"][0]["usedPercent"], 37.0, "{row}");
        assert_eq!(
            fleet_inventory_calls(&fixture),
            [
                Some("fleet-ubuntu".to_owned()),
                Some("fleet-mac".to_owned())
            ],
            "lazy adoption inventories in rank order and never reaches windows: {row}"
        );
        assert_eq!(
            fleet_calls(&fixture),
            [(Some("fleet-ubuntu".to_owned()), "7".repeat(64))],
            "{row}"
        );
    }

    #[tokio::test]
    async fn r2wonder_transient_ubuntu_failure_keeps_cached_reading_with_wrong_account_windows() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        let wrong = fleet_candidate(
            "1",
            &["claude-desktop-profile:default", "claude-profile:default"],
            "b",
            email,
        );
        fleet_inventory(
            &fixture,
            "fleet-windows",
            Some("default"),
            Ok(json!({"version":1,"action":"inventory","candidates":[wrong]})),
        );
        fleet_cli_inventory(&fixture, "fleet-ubuntu", "7", "a", email);
        fleet_ok_collect(&fixture, "ubuntu", "7", email, 37.0);
        fleet_collect_reply(
            &fixture,
            "windows",
            "1",
            json!({"version":1,"action":"collect","sample":null,"failureCode":"identity_mismatch"}),
        );
        let first = coordinator.collect(&target, &template).await;
        assert_eq!(first["status"], "ok", "phase1 ubuntu reads: {first}");
        assert_eq!(first["windows"][0]["usedPercent"], 37.0, "{first}");

        fleet_collect_reply(
            &fixture,
            "ubuntu",
            "7",
            json!({"version":1,"action":"collect","sample":{"status":"unavailable","email":email,"windows":[]},"failureCode":null,"claudeHttp":[{"stage":"oauth_usage","status":503}]}),
        );
        fleet_advance(&fixture, 900_000.0);
        let second = coordinator.collect(&target, &template).await;
        assert_eq!(
            second["status"], "cached",
            "phase2 one transient 503 keeps the cached ubuntu reading: {second}"
        );
        assert_eq!(second["windows"][0]["usedPercent"], 37.0, "{second}");
        assert_eq!(
            fleet_calls(&fixture),
            [
                (Some("fleet-ubuntu".to_owned()), "7".repeat(64)),
                (Some("fleet-ubuntu".to_owned()), "7".repeat(64)),
            ],
            "windows is never collected: {second}"
        );
    }

    #[tokio::test]
    async fn r2wonder_transient_ubuntu_failure_falls_back_to_same_identity_windows() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        fleet_desktop_inventory(&fixture, email);
        fleet_cli_inventory(&fixture, "fleet-ubuntu", "7", "a", email);
        fleet_ok_collect(&fixture, "ubuntu", "7", email, 37.0);
        fleet_ok_collect(&fixture, "windows", "1", email, 44.0);
        let first = coordinator.collect(&target, &template).await;
        assert_eq!(first["status"], "ok", "phase1 ubuntu reads: {first}");

        fleet_collect_reply(
            &fixture,
            "ubuntu",
            "7",
            json!({"version":1,"action":"collect","sample":{"status":"unavailable","email":email,"windows":[]},"failureCode":null,"claudeHttp":[{"stage":"oauth_usage","status":503}]}),
        );
        fleet_advance(&fixture, 900_000.0);
        let second = coordinator.collect(&target, &template).await;
        assert_eq!(second["status"], "ok", "phase2 windows answers: {second}");
        assert_eq!(second["windows"][0]["usedPercent"], 44.0, "{second}");
        assert_eq!(second["host"], "windows", "{second}");
    }

    #[tokio::test]
    async fn r2wonder_unread_ubuntu_peer_keeps_cached_reading_when_windows_empties() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        fleet_desktop_inventory(&fixture, email);
        fleet_ok_collect(&fixture, "windows", "1", email, 20.0);
        let first = coordinator.collect(&target, &template).await;
        assert_eq!(first["status"], "ok", "phase1 windows reads: {first}");
        assert_eq!(first["windows"][0]["usedPercent"], 20.0, "{first}");

        fleet_inventory(
            &fixture,
            "fleet-windows",
            Some("default"),
            Ok(json!({"version":1,"action":"inventory","candidates":[]})),
        );
        fleet_inventory(&fixture, "fleet-ubuntu", None, Err(()));
        fleet_advance(&fixture, 900_000.0);
        let second = coordinator.collect(&target, &template).await;
        assert_eq!(
            second["status"], "cached",
            "an unread peer blocks the fleet wipe: {second}"
        );
        assert_eq!(second["windows"][0]["usedPercent"], 20.0, "{second}");
    }

    #[tokio::test]
    async fn r2wonder_readable_empty_fleet_wipes_the_saved_reading() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        fleet_desktop_inventory(&fixture, email);
        fleet_ok_collect(&fixture, "windows", "1", email, 20.0);
        let first = coordinator.collect(&target, &template).await;
        assert_eq!(first["status"], "ok", "phase1 windows reads: {first}");

        fleet_inventory(
            &fixture,
            "fleet-windows",
            Some("default"),
            Ok(json!({"version":1,"action":"inventory","candidates":[]})),
        );
        fleet_inventory(
            &fixture,
            "fleet-ubuntu",
            None,
            Ok(json!({"version":1,"action":"inventory","candidates":[]})),
        );
        fleet_advance(&fixture, 900_000.0);
        let second = coordinator.collect(&target, &template).await;
        assert_eq!(
            second["status"], "unavailable",
            "a readable empty fleet wipes: {second}"
        );
        assert_eq!(second["windows"], json!([]), "{second}");
        assert_eq!(coordinator.reading_identity(&target), None, "{second}");
    }

    #[tokio::test]
    async fn stale_identity_is_replaced_by_unanimous_same_email_identity() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        fleet_desktop_inventory(&fixture, email);
        fleet_ok_collect(&fixture, "windows", "1", email, 20.0);
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(row["windows"][0]["usedPercent"], 20.0, "{row}");
        fleet_inventory(
            &fixture,
            "fleet-windows",
            Some("default"),
            Ok(json!({"version":1,"action":"inventory","candidates":[]})),
        );
        fleet_cli_inventory(&fixture, "fleet-ubuntu", "7", "b", email);
        fleet_ok_collect(&fixture, "ubuntu", "7", email, 55.0);
        fleet_advance(&fixture, 500_000.0);
        let _ = coordinator.collect(&target, &template).await;
        fleet_advance(&fixture, 500_000.0);
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(
            row["status"],
            "ok",
            "new identity same email is adopted: {row} calls={:?} inv={:?}",
            fleet_calls(&fixture),
            fleet_inventory_calls(&fixture)
        );
        assert_eq!(row["windows"][0]["usedPercent"], 55.0, "{row}");
        assert_eq!(row["host"], "ubuntu", "{row}");
    }

    #[tokio::test]
    async fn unrelated_signin_selectors_do_not_block_fleet_wide_wipe() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        fleet_desktop_inventory(&fixture, email);
        fleet_ok_collect(&fixture, "windows", "1", email, 20.0);
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(row["status"], "ok", "{row}");
        fleet_inventory(
            &fixture,
            "fleet-windows",
            Some("default"),
            Ok(json!({"version":1,"action":"inventory","candidates":[],
                "signInNeededSelectors":["claude-desktop-profile:gmail","claude-profile:gmail"]})),
        );
        fleet_advance(&fixture, 500_000.0);
        let _ = coordinator.collect(&target, &template).await;
        assert_eq!(
            coordinator.reading_identity(&target),
            None,
            "unrelated sign-in selectors are not evidence against the wipe"
        );
    }

    #[tokio::test]
    async fn rank_one_reading_has_no_fallback_label() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        fleet_cli_inventory(&fixture, "fleet-ubuntu", "7", "a", email);
        fleet_ok_collect(&fixture, "ubuntu", "7", email, 33.0);
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(row["status"], "ok", "{row}");
        assert_eq!(row["source"], "Verified quota on Ubuntu", "{row}");
    }

    #[tokio::test]
    async fn failed_own_login_refresh_is_recorded_even_when_fallback_reads() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        fleet_desktop_inventory(&fixture, email);
        let own = fleet_candidate("9", &["aac-own-login:gmail"], "a", email);
        fleet_inventory(
            &fixture,
            "fleet-ubuntu",
            None,
            Ok(json!({"version":1,"action":"inventory","candidates":[own]})),
        );
        fleet_collect_reply(
            &fixture,
            "ubuntu",
            "9",
            json!({"version":1,"action":"collect","sample":null,"failureCode":"needs_sign_in",
                "claudeHttp":[{"stage":"oauth_profile","status":401,"retryAfterSeconds":null}]}),
        );
        fleet_ok_collect(&fixture, "windows", "1", email, 44.0);
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(row["status"], "ok", "fallback reads: {row}");
        assert_eq!(row["host"], "windows", "{row}");
        assert_eq!(
            row["aacOwnSignInNeeded"],
            json!(["aac-own-login:gmail"]),
            "failed own refresh is recorded for that own login: {row}"
        );
    }

    #[tokio::test]
    async fn closed_windows_desktop_app_is_not_called_when_ubuntu_claude_code_answers() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        fleet_desktop_inventory(&fixture, email);
        fleet_collect_reply(
            &fixture,
            "windows",
            "1",
            json!({"version":1,"action":"collect","sample":null,"failureCode":"needs_sign_in"}),
        );
        fleet_cli_inventory(&fixture, "fleet-ubuntu", "7", "a", email);
        fleet_ok_collect(&fixture, "ubuntu", "7", email, 45.0);
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(row["status"], "ok", "{row}");
        assert_eq!(row["windows"][0]["usedPercent"], 45.0, "{row}");
        assert_eq!(
            fleet_calls(&fixture),
            [(Some("fleet-ubuntu".to_owned()), "7".repeat(64))],
            "the closed desktop app is never called when ubuntu answers first: {row}"
        );
    }

    #[tokio::test]
    async fn conflicting_identities_with_one_email_establish_no_identity() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        fleet_cli_inventory(&fixture, "fleet-ubuntu", "7", "a", email);
        fleet_cli_inventory(&fixture, "fleet-mac", "8", "b", email);
        fleet_ok_collect(&fixture, "ubuntu", "7", email, 46.0);
        fleet_ok_collect(&fixture, "mac", "8", email, 47.0);
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(row["status"], "unavailable", "{row}");
        assert!(
            fleet_calls(&fixture).is_empty(),
            "no computer is read while the email maps to two identities"
        );
    }

    fn fixture_rss_bytes() -> u64 {
        std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|status| {
                status
                    .lines()
                    .find(|line| line.starts_with("VmHWM"))
                    .and_then(|line| {
                        line.split_whitespace()
                            .nth(1)
                            .and_then(|kb| kb.parse::<u64>().ok())
                    })
            })
            .unwrap_or(0)
            * 1024
    }

    #[tokio::test]
    async fn measure_full_claude_refresh_fixture_cost() {
        let dir = tempfile::tempdir().expect("ccs");
        let fixture = fleet();
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        let accounts = [
            "alpha@example.test",
            "beta@example.test",
            "gamma@example.test",
            "delta@example.test",
        ];
        let mut targets = Vec::new();
        let mut templates = Vec::new();
        let desktops: Vec<Value> = accounts
            .iter()
            .enumerate()
            .map(|(index, email)| {
                fleet_candidate(
                    &format!("{:x}", index + 1),
                    &["claude-desktop-profile:default", "claude-profile:default"],
                    &format!("{:x}", index + 1),
                    email,
                )
            })
            .collect();
        fleet_inventory(
            &fixture,
            "fleet-windows",
            Some("default"),
            Ok(json!({"version":1,"action":"inventory","candidates":desktops})),
        );
        for alias in ["fleet-ubuntu", "fleet-mac"] {
            let cli: Vec<Value> = accounts
                .iter()
                .enumerate()
                .map(|(index, email)| {
                    fleet_candidate(
                        &format!("{:x}", index + 1),
                        &["discover", "claude-profile:default"],
                        &format!("{:x}", index + 1),
                        email,
                    )
                })
                .collect();
            fleet_inventory(
                &fixture,
                alias,
                None,
                Ok(json!({"version":1,"action":"inventory","candidates":cli})),
            );
        }
        let seed = |fixture: &Arc<FleetFixture>| {
            for (index, email) in accounts.iter().enumerate() {
                let key = format!("{:x}", index + 1);
                fleet_ok_collect(fixture, "ubuntu", &key, email, 30.0 + index as f64);
                fleet_ok_collect(fixture, "mac", &key, email, 40.0 + index as f64);
                fleet_ok_collect(fixture, "windows", &key, email, 50.0 + index as f64);
            }
        };
        for (index, email) in accounts.iter().enumerate() {
            let key = format!("{:x}", index + 1);
            targets.push(UsageFailoverTarget {
                account_id: format!("claude:acct{key}"),
                provider: "claude".into(),
                ccs_dir: dir.path().to_owned(),
                binding: format!(r#"{{"id":"acct{key}","email":"{email}"}}"#),
                primary_sources: vec![PrimarySource {
                    host: fleet_host("windows", "fleet-windows"),
                    selector: "claude-desktop-profile:default".into(),
                    claude_profile: Some(json!({"id":"default","email":email,"isDefault":true})),
                }],
                expected_email: Some((*email).into()),
                expected_identity: None,
            });
            templates.push(fleet_template(email));
        }
        seed(&fixture);
        let rss_before = fixture_rss_bytes();
        let started = std::time::Instant::now();
        let mut first_rows = Vec::new();
        for (target, template) in targets.iter().zip(templates.iter()) {
            first_rows.push(coordinator.collect(target, template).await);
        }
        let elapsed = started.elapsed();
        let rss_after = fixture_rss_bytes();
        let collect_calls = fleet_calls(&fixture).len();
        for row in &first_rows {
            assert_eq!(
                row["status"],
                "ok",
                "{row} calls={:?}",
                fleet_calls(&fixture)
            );
        }
        fleet_advance(&fixture, 900_000.0);
        seed(&fixture);
        let second = std::time::Instant::now();
        for (target, template) in targets.iter().zip(templates.iter()) {
            let row = coordinator.collect(target, template).await;
            assert!(
                ["ok", "cached"].contains(&row["status"].as_str().unwrap_or("")),
                "{row} calls={:?}",
                fleet_calls(&fixture)
            );
        }
        let elapsed_second = second.elapsed();
        let collect_calls_second = fleet_calls(&fixture).len() - collect_calls;
        println!(
            "MEASURE claude-refresh accounts={} first_ms={} second_ms={} first_collects={} second_collects={} rss_before={} rss_after={} rss_delta={}",
            accounts.len(),
            elapsed.as_millis(),
            elapsed_second.as_millis(),
            collect_calls,
            collect_calls_second,
            rss_before,
            rss_after,
            rss_after as i64 - rss_before as i64,
        );
    }

    fn single_source_target(ccs: &Path, provider: &str) -> (UsageFailoverTarget, Value) {
        let account = format!("{provider}:fixture");
        let target = UsageFailoverTarget {
            account_id: account.clone(),
            provider: provider.into(),
            ccs_dir: ccs.to_owned(),
            binding: format!(r#"["{account}","{provider}","ubuntu",null,{{"kind":"discover"}}]"#),
            primary_sources: vec![PrimarySource {
                host: fleet_host("ubuntu", "fleet-ubuntu"),
                selector: "discover".into(),
                claude_profile: None,
            }],
            expected_email: None,
            expected_identity: None,
        };
        let template = json!({
            "id": account, "provider": provider, "platform": "ubuntu",
            "status": "unavailable", "email": null, "windows": []
        });
        (target, template)
    }

    fn single_source_inventory(fixture: &FleetFixture, kind: &str, key: &str, locator: &str) {
        let candidate = json!({
            "locator": locator.repeat(64), "selectors": ["discover"], "revision": "2".repeat(64),
            "identity": {"kind": kind, "key": key.repeat(64)},
            "email": null, "plan": null
        });
        fleet_inventory(
            fixture,
            "fleet-ubuntu",
            None,
            Ok(json!({"version":1,"action":"inventory","candidates":[candidate]})),
        );
    }

    fn single_source_ok_collect(fixture: &FleetFixture, locator: &str, percent: f64) {
        let at = fleet_now_iso(fixture);
        fleet_collect_reply(
            fixture,
            "ubuntu",
            locator,
            json!({
                "version":1,"action":"collect","failureCode":null,
                "sample":{"status":"ok","sampledAt":at,"fetchedAt":at,
                    "windows":[{"key":"five_hour","label":"5-hour","usedPercent":percent}]}
            }),
        );
    }

    #[tokio::test]
    async fn cursor_single_source_scan_reads_the_one_login_and_rows_carry_the_sample() {
        let dir = tempfile::tempdir().expect("ccs");
        let fixture = fleet();
        let (target, template) = single_source_target(dir.path(), "cursor");
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        single_source_inventory(&fixture, "cursor-subject", "c", "5");
        single_source_ok_collect(&fixture, "5", 24.0);
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(row["status"], "ok", "{row}");
        assert_eq!(row["windows"][0]["usedPercent"], 24.0, "{row}");
        assert_eq!(
            fleet_inventory_calls(&fixture),
            [Some("fleet-ubuntu".to_owned())],
            "one source, one inventory: {row}"
        );
        assert_eq!(
            fleet_calls(&fixture),
            [(Some("fleet-ubuntu".to_owned()), "5".repeat(64))],
            "one source, one call: {row}"
        );
    }

    #[tokio::test]
    async fn discover_single_source_scan_reads_the_one_login_and_rows_carry_the_sample() {
        let dir = tempfile::tempdir().expect("ccs");
        let fixture = fleet();
        let (target, template) = single_source_target(dir.path(), "zai");
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        single_source_inventory(&fixture, "zai-credential", "d", "9");
        single_source_ok_collect(&fixture, "9", 31.0);
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(row["status"], "ok", "{row}");
        assert_eq!(row["windows"][0]["usedPercent"], 31.0, "{row}");
        assert_eq!(
            fleet_inventory_calls(&fixture),
            [Some("fleet-ubuntu".to_owned())],
            "one source, one inventory: {row}"
        );
        assert_eq!(
            fleet_calls(&fixture),
            [(Some("fleet-ubuntu".to_owned()), "9".repeat(64))],
            "one source, one call: {row}"
        );
    }

    #[tokio::test]
    async fn older_agent_ok_reply_without_http_evidence_still_reads() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        fleet_inventory(
            &fixture,
            "fleet-windows",
            Some("default"),
            Ok(json!({"version":1,"action":"inventory","candidates":[]})),
        );
        fleet_cli_inventory(&fixture, "fleet-ubuntu", "7", "a", email);
        let at = fleet_now_iso(&fixture);
        fleet_collect_reply(
            &fixture,
            "ubuntu",
            "7",
            json!({
                "version":1,"action":"collect","failureCode":null,
                "sample":{"status":"ok","email":email,"plan":"Max","sampledAt":at,"fetchedAt":at,
                    "windows":[{"key":"five_hour","label":"5-hour limit","usedPercent":48.0}]}
            }),
        );
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(row["status"], "ok", "{row}");
        assert_eq!(row["windows"][0]["usedPercent"], 48.0, "{row}");
    }

    #[tokio::test]
    async fn r3neon_h3a_fault_non_email_peer_reading_survives_cleanly_empty_primary() {
        let dir = tempfile::tempdir().expect("ccs");
        let fixture = fleet();
        let target = UsageFailoverTarget {
            account_id: "muse:usage".into(),
            provider: "muse".into(),
            ccs_dir: dir.path().to_owned(),
            binding: "fixture".into(),
            primary_sources: vec![PrimarySource {
                host: fleet_host("mac", "fleet-mac"),
                selector: "discover".into(),
                claude_profile: None,
            }],
            expected_email: None,
            expected_identity: None,
        };
        let template = json!({
            "id":"muse:usage","provider":"muse","platform":"mac",
            "source":"Account on Mac","status":"unavailable","email":null,"windows":[]
        });
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        let mac_cand = json!({"locator":"1".repeat(64),"revision":"2".repeat(64),"selectors":["discover"],"identity":{"kind":"muse-user-v1","key":"a".repeat(64)}});
        let ub_cand = json!({"locator":"7".repeat(64),"revision":"2".repeat(64),"selectors":["discover"],"identity":{"kind":"muse-user-v1","key":"a".repeat(64)}});
        fleet_inventory(
            &fixture,
            "fleet-mac",
            None,
            Ok(json!({"version":1,"action":"inventory","candidates":[mac_cand]})),
        );
        fleet_inventory(
            &fixture,
            "fleet-ubuntu",
            None,
            Ok(json!({"version":1,"action":"inventory","candidates":[ub_cand]})),
        );
        let at1 = fleet_now_iso(&fixture);
        fleet_collect_reply(
            &fixture,
            "mac",
            "1",
            json!({"version":1,"action":"collect","failureCode":null,"sample":{"status":"ok","sampledAt":at1,"fetchedAt":at1,"windows":[{"key":"five_hour","label":"5-hour","usedPercent":20.0}]}}),
        );
        let r1 = coordinator.collect(&target, &template).await;
        assert_eq!(r1["status"], "ok", "{r1}");
        fleet_advance(&fixture, 120_000.0);
        fleet_inventory(
            &fixture,
            "fleet-mac",
            None,
            Ok(json!({"version":1,"action":"inventory","candidates":[]})),
        );
        let at2 = fleet_now_iso(&fixture);
        fleet_collect_reply(
            &fixture,
            "ubuntu",
            "7",
            json!({"version":1,"action":"collect","failureCode":null,"sample":{"status":"ok","sampledAt":at2,"fetchedAt":at2,"windows":[{"key":"five_hour","label":"5-hour","usedPercent":33.0}]}}),
        );
        let r2 = coordinator.collect(&target, &template).await;
        assert_eq!(
            r2["status"], "ok",
            "R3-H3a: live non-email peer reading must NOT be wiped by post-scan decide_identity: {r2}"
        );
        assert_eq!(r2["windows"][0]["usedPercent"], 33.0, "{r2}");
    }

    #[tokio::test]
    async fn r3neon_h3a_neighbor_non_email_peer_reading_with_unread_primary() {
        let dir = tempfile::tempdir().expect("ccs");
        let fixture = fleet();
        let target = UsageFailoverTarget {
            account_id: "muse:usage".into(),
            provider: "muse".into(),
            ccs_dir: dir.path().to_owned(),
            binding: "fixture".into(),
            primary_sources: vec![PrimarySource {
                host: fleet_host("mac", "fleet-mac"),
                selector: "discover".into(),
                claude_profile: None,
            }],
            expected_email: None,
            expected_identity: None,
        };
        let template = json!({
            "id":"muse:usage","provider":"muse","platform":"mac",
            "source":"Account on Mac","status":"unavailable","email":null,"windows":[]
        });
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        let mac_cand = json!({"locator":"1".repeat(64),"revision":"2".repeat(64),"selectors":["discover"],"identity":{"kind":"muse-user-v1","key":"a".repeat(64)}});
        let ub_cand = json!({"locator":"7".repeat(64),"revision":"2".repeat(64),"selectors":["discover"],"identity":{"kind":"muse-user-v1","key":"a".repeat(64)}});
        fleet_inventory(
            &fixture,
            "fleet-mac",
            None,
            Ok(json!({"version":1,"action":"inventory","candidates":[mac_cand]})),
        );
        fleet_inventory(
            &fixture,
            "fleet-ubuntu",
            None,
            Ok(json!({"version":1,"action":"inventory","candidates":[ub_cand]})),
        );
        let at1 = fleet_now_iso(&fixture);
        fleet_collect_reply(
            &fixture,
            "mac",
            "1",
            json!({"version":1,"action":"collect","failureCode":null,"sample":{"status":"ok","sampledAt":at1,"fetchedAt":at1,"windows":[{"key":"five_hour","label":"5-hour","usedPercent":20.0}]}}),
        );
        let _ = coordinator.collect(&target, &template).await;
        fleet_advance(&fixture, 120_000.0);
        fleet_inventory(&fixture, "fleet-mac", None, Err(()));
        let at2 = fleet_now_iso(&fixture);
        fleet_collect_reply(
            &fixture,
            "ubuntu",
            "7",
            json!({"version":1,"action":"collect","failureCode":null,"sample":{"status":"ok","sampledAt":at2,"fetchedAt":at2,"windows":[{"key":"five_hour","label":"5-hour","usedPercent":33.0}]}}),
        );
        let r2 = coordinator.collect(&target, &template).await;
        assert_eq!(r2["status"], "ok", "{r2}");
        assert_eq!(r2["windows"][0]["usedPercent"], 33.0, "{r2}");
    }

    #[tokio::test]
    async fn r3neon_h3b_fault_steady_state_ubuntu_makes_no_windows_inventory() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        fleet_cli_inventory(&fixture, "fleet-ubuntu", "7", "a", email);
        let wrong_win = fleet_candidate(
            "1",
            &["claude-desktop-profile:default", "claude-profile:default"],
            "b",
            email,
        );
        fleet_inventory(
            &fixture,
            "fleet-windows",
            Some("default"),
            Ok(json!({"version":1,"action":"inventory","candidates":[wrong_win]})),
        );
        fleet_ok_collect(&fixture, "ubuntu", "7", email, 31.0);
        let r1 = coordinator.collect(&target, &template).await;
        assert_eq!(r1["status"], "ok", "{r1}");
        fixture.inventory_calls.lock().expect("lock").clear();
        fleet_advance(&fixture, 600_000.0);
        fleet_ok_collect(&fixture, "ubuntu", "7", email, 35.0);
        let r2 = coordinator.collect(&target, &template).await;
        assert_eq!(r2["status"], "ok", "{r2}");
        let invs = fleet_inventory_calls(&fixture);
        assert_eq!(
            invs,
            vec![Some("fleet-ubuntu".to_owned())],
            "R3-H3b: healthy steady-state Ubuntu refresh must not inventory Windows! invs={invs:?}"
        );
    }

    #[tokio::test]
    async fn r3neon_h3b_neighbor_refresh1_ubuntu_makes_no_windows_inventory() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        fleet_cli_inventory(&fixture, "fleet-ubuntu", "7", "a", email);
        fleet_ok_collect(&fixture, "ubuntu", "7", email, 31.0);
        let r1 = coordinator.collect(&target, &template).await;
        assert_eq!(r1["status"], "ok", "{r1}");
        let invs = fleet_inventory_calls(&fixture);
        assert!(
            !invs.contains(&Some("fleet-windows".to_owned())),
            "{invs:?}"
        );
    }

    #[tokio::test]
    async fn r3neon_m1a_fault_windows_primary_after_ubuntu_503_says_fallback() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        fleet_cli_inventory(&fixture, "fleet-ubuntu", "7", "a", email);
        fleet_desktop_inventory(&fixture, email);
        fleet_collect_reply(
            &fixture,
            "ubuntu",
            "7",
            json!({"version":1,"action":"collect","sample":null,"failureCode":"unavailable","claudeHttp":[{"stage":"oauth_usage","status":503}]}),
        );
        fleet_ok_collect(&fixture, "windows", "1", email, 44.0);
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(row["status"], "ok", "{row}");
        assert_eq!(
            row["source"], "Verified quota on Windows (fallback)",
            "R3-M1a / P1-L1: rank-3 Windows serving after rank-1 Ubuntu failed must show (fallback): {row}"
        );
    }

    #[tokio::test]
    async fn r3neon_m1b_fault_rank1_ubuntu_post_scan_adopt_not_fallback() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        fleet_desktop_inventory(&fixture, email);
        fleet_ok_collect(&fixture, "windows", "1", email, 20.0);
        let r1 = coordinator.collect(&target, &template).await;
        assert_eq!(r1["status"], "ok", "{r1}");
        fleet_advance(&fixture, 900_000.0);
        fleet_cli_inventory(&fixture, "fleet-ubuntu", "7", "b", email);
        fleet_ok_collect(&fixture, "ubuntu", "7", email, 51.0);
        let win_b = fleet_candidate(
            "1",
            &["claude-desktop-profile:default", "claude-profile:default"],
            "b",
            email,
        );
        fleet_inventory(
            &fixture,
            "fleet-windows",
            Some("default"),
            Ok(json!({"version":1,"action":"inventory","candidates":[win_b]})),
        );
        let r2 = coordinator.collect(&target, &template).await;
        assert_eq!(r2["status"], "ok", "{r2}");
        assert_eq!(r2["host"], "ubuntu", "{r2}");
        assert_eq!(
            r2["source"], "Verified quota on Ubuntu",
            "R3-M1b / P1-L1: rank-1 Ubuntu must NEVER be labeled (fallback): {r2}"
        );
    }

    #[tokio::test]
    async fn r3neon_m1_neighbor_rank1_ubuntu_initial_not_fallback() {
        let (fixture, target, template, _dir) = fleet_setup();
        let email = "owner@example.test";
        let coordinator = FailoverCoordinator::new(fixture.clone(), collection_owners());
        fleet_cli_inventory(&fixture, "fleet-ubuntu", "7", "a", email);
        fleet_ok_collect(&fixture, "ubuntu", "7", email, 19.0);
        let row = coordinator.collect(&target, &template).await;
        assert_eq!(row["source"], "Verified quota on Ubuntu", "{row}");
    }
}
