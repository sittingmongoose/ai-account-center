//! G6: the Antigravity quota read path. The runtime composition's `collect` wrapper (identity
//! cooldown, request/response identity binding, throttle holds), `usage-service.ts`'s per-profile
//! cache and fallbacks, and the `cachedAccounts`/`invalidate` seam. The quota worker itself is an
//! input: the caller supplies `collectQuota(profileId)`. Antigravity limits come from agy
//! through the AAC agent; this path never reaches Google itself.

use crate::antigravity_runtime::{
    LiveIdentity, ProfileRecord, RegistryState, js_date, map_profiles, read_credential,
    read_inventory,
};
use aac_views::antigravity::{email_value, pool_window_value, public_profile, timestamp_word};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const TTL_MS: i64 = 120_000;
const FAILURE_BACKOFF_MS: i64 = 30_000;
const REFRESH_DEBOUNCE_MS: i64 = 5_000;
const DAY_MS: i64 = 86_400_000;
const MAX_WINDOWS: usize = 256;
const MAX_PROFILES: usize = 16;
const IDENTITY_UNBOUND_MESSAGE: &str =
    "Antigravity usage could not be matched to this saved account.";
const UNAVAILABLE_MESSAGE: &str = "Antigravity limits come from agy through the AAC agent.";
const SIGN_IN_MESSAGE: &str = "This Antigravity profile needs to sign in again.";
const CACHED_MESSAGE: &str = "Showing the last successful Antigravity usage reading.";
const RATE_LIMITED_MESSAGE: &str =
    "Antigravity rate limited this account; AAC waits before reading it again.";
const LAST_SAVED_MESSAGE: &str =
    "Live Antigravity usage is temporarily unavailable; showing the last saved sample.";
const OLDER_SAMPLE_MESSAGE: &str = "The latest read returned an older sample; showing the last successful Antigravity usage reading.";
const MAX_REASON_CHARS: usize = 200;

#[derive(Clone, Debug)]
struct Profile {
    row: Value,
    id: String,
    email: String,
    identity_key: String,
    credential_revision: String,
    identity_verified: bool,
    available: bool,
    selected: bool,
    label: Option<String>,
}

impl Profile {
    fn from_row(row: &Value) -> Option<Self> {
        Some(Self {
            row: row.clone(),
            id: row.get("id")?.as_str()?.to_owned(),
            email: row.get("email")?.as_str()?.to_owned(),
            identity_key: row.get("identityKey")?.as_str()?.to_owned(),
            credential_revision: row.get("credentialRevision")?.as_str()?.to_owned(),
            identity_verified: row.get("identityVerified")?.as_bool()?,
            available: row.get("available")?.as_bool()?,
            selected: row.get("selected")?.as_bool()?,
            label: None,
        })
    }

    fn shown(&self, row: &mut Value) {
        if let Some(label) = &self.label {
            row["label"] = json!(label);
        }
    }

    fn revision_key(&self) -> String {
        json!([self.identity_key, self.credential_revision]).to_string()
    }

    fn public_row(&self) -> Option<Value> {
        public_profile(&self.row)
    }
}

#[derive(Clone, Debug, Default)]
struct Snapshot {
    profile_id: String,
    identity_key: String,
    credential_revision: String,
    email: Option<String>,
    status: String,
    fetched_at: Option<String>,
    sampled_at: Option<String>,
    windows: Vec<Value>,
    retry_after_seconds: Option<f64>,
    identity_verified: bool,
    identity_validation: String,
    source: String,
    quota_method: Option<String>,
    message: Option<String>,
}

fn text(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).map(str::to_owned)
}

fn reason_word(value: Option<&Value>) -> Option<String> {
    aac_views::antigravity::display_text_value(value, MAX_REASON_CHARS)
}

impl Snapshot {
    pub fn from_value(value: &Value) -> Self {
        Self {
            profile_id: text(value.get("profileId")).unwrap_or_default(),
            identity_key: text(value.get("identityKey")).unwrap_or_default(),
            credential_revision: text(value.get("credentialRevision")).unwrap_or_default(),
            email: text(value.get("email")),
            status: text(value.get("status")).unwrap_or_default(),
            fetched_at: text(value.get("fetchedAt")),
            sampled_at: text(value.get("sampledAt")),
            windows: value
                .get("windows")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            retry_after_seconds: value
                .get("retryAfterSeconds")
                .and_then(Value::as_f64)
                .filter(|n| n.is_finite()),
            identity_verified: value.get("identityVerified").and_then(Value::as_bool) == Some(true),
            identity_validation: text(value.get("identityValidation")).unwrap_or_default(),
            source: text(value.get("source")).unwrap_or_default(),
            quota_method: text(value.get("quotaMethod"))
                .filter(|m| m.as_str() == aac_agent::agy_usage::METHOD_AGY_USAGE),
            message: reason_word(value.get("message")),
        }
    }

    fn integer_retry(&self) -> Option<i64> {
        self.retry_after_seconds
            .filter(|n| n.fract() == 0.0 && *n > 0.0)
            .map(|n| n as i64)
    }

    fn successful(&self) -> bool {
        matches!(self.status.as_str(), "ok" | "fresh" | "cached")
    }
}

fn unavailable(record: &ProfileRecord, status: &str, validation: &str) -> Value {
    json!({
        "profileId": record.id,
        "identityKey": record.identity_key,
        "credentialRevision": record.credential.fingerprint,
        "email": record.email,
        "status": status,
        "fetchedAt": Value::Null,
        "sampledAt": Value::Null,
        "windows": [],
        "source": "native-consumer",
        "identityVerified": false,
        "identityValidation": validation,
    })
}

#[derive(Default)]
pub(crate) struct Cooldowns {
    entries: HashMap<String, i64>,
}

fn cooldown_key(ccs: &Path, identity_key: &str) -> String {
    let absolute = std::path::absolute(ccs).unwrap_or_else(|_| ccs.to_path_buf());
    let text = json!([
        path_word(&absolute),
        "antigravity",
        { "kind": "antigravity-subject", "key": identity_key }
    ])
    .to_string();
    crate::antigravity_runtime::sha256_hex(text.as_bytes())
}

fn path_word(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn cooldown_file(ccs: &Path, key: &str) -> PathBuf {
    ccs.join("account-usage-failover")
        .join(format!("cooldown-{key}.json"))
}

fn key_word(key: &str) -> bool {
    key.len() == 64
        && key
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn read_persisted(ccs: &Path, key: &str, now: i64) -> Option<i64> {
    let path = cooldown_file(ccs, key);
    let policy = aac_files::read::ReadPolicy::capped(1024)
        .leaf(aac_files::read::Leaf::Refuse)
        .owner(aac_files::read::Owner::Mine)
        .mode(aac_files::read::Mode::Private);
    let bytes = match aac_files::read::read(&path, &policy) {
        aac_files::read::Read::Bytes(bytes, _) => bytes,
        _ => return None,
    };
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    let record = value.as_object()?;
    if record
        .keys()
        .any(|field| !["key", "until", "version", "claude429Streak"].contains(&field.as_str()))
        || record.get("version").and_then(Value::as_u64) != Some(1)
        || record.get("key").and_then(Value::as_str) != Some(key)
    {
        return None;
    }
    let until = record.get("until").and_then(Value::as_f64)?;
    if !until.is_finite() || until < 0.0 || until > (now + DAY_MS) as f64 {
        return None;
    }
    Some(until as i64)
}

impl Cooldowns {
    /// `readUsageCooldownState(...).until`, clamped to a live future.
    pub fn read(&mut self, ccs: &Path, identity_key: &str, now: i64) -> i64 {
        let key = cooldown_key(ccs, identity_key);
        if !key_word(&key) {
            return 0;
        }
        let memory = self.entries.get(&key).copied().unwrap_or(0);
        let saved = read_persisted(ccs, &key, now).unwrap_or(0);
        let until = memory.max(saved);
        if memory > 0 && memory <= now {
            self.entries.remove(&key);
        }
        if until > now { until } else { 0 }
    }

    /// `holdUsageCooldown`: keep the longer cooldown and persist it; a failed write keeps memory.
    pub fn hold(&mut self, ccs: &Path, identity_key: &str, requested_until: i64, now: i64) -> i64 {
        let key = cooldown_key(ccs, identity_key);
        if !key_word(&key) || requested_until <= 0 {
            return 0;
        }
        let previous = self.read(ccs, identity_key, now);
        let until = previous.max(now.max(requested_until.min(now + DAY_MS)));
        self.entries.insert(key.clone(), until);
        let path = cooldown_file(ccs, &key);
        let body = json!({ "version": 1, "key": key, "until": until }).to_string();
        if let Some(directory) = path.parent() {
            let _ = std::fs::create_dir_all(directory);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700));
            }
            let temporary = path.with_extension(format!(
                "{}.{}.tmp",
                path.extension().and_then(|e| e.to_str()).unwrap_or(""),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            ));
            let written = std::fs::write(&temporary, body.as_bytes());
            #[cfg(unix)]
            if written.is_ok() {
                use std::os::unix::fs::PermissionsExt;
                let _ =
                    std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600));
            }
            if written.is_ok() && std::fs::rename(&temporary, &path).is_ok() {
                self.entries.insert(key, until);
                return until;
            }
            let _ = std::fs::remove_file(&temporary);
        }
        until
    }
}

fn collect_quota(
    ccs: &Path,
    state: &RegistryState,
    profile_id: &str,
    cooldowns: &mut Cooldowns,
    worker: &mut dyn FnMut(&str) -> Option<Value>,
    now: i64,
) -> Option<Value> {
    let record = state.profile(profile_id)?;
    let saved: LiveIdentity = read_credential(ccs, record)?;
    if saved.identity_key() != record.identity_key {
        return None;
    }
    let until = cooldowns.read(ccs, &record.identity_key, now);
    if until > now {
        let mut limited = unavailable(record, "rate_limited", "unavailable");
        limited["retryAfterSeconds"] = json!(ceil_div(until - now, 1000));
        return Some(limited);
    }
    let Some(answer) = worker(profile_id) else {
        return Some(unavailable(record, "unavailable", "unavailable"));
    };
    let snapshot = Snapshot::from_value(&answer);
    let sample_email = snapshot
        .email
        .as_deref()
        .and_then(|value| email_value(Some(&json!(value))));
    let matches = snapshot.profile_id == record.id
        && snapshot.identity_key == record.identity_key
        && snapshot.credential_revision == record.credential.fingerprint
        && snapshot.source == "native-consumer"
        && snapshot.email.as_deref().is_none_or(|email| {
            sample_email.as_deref().map(str::to_lowercase) == Some(email.to_lowercase())
        });
    let fresh_throttled = snapshot.status == "fresh" && snapshot.integer_retry().is_some();
    if matches
        && (snapshot.status == "rate_limited" || fresh_throttled)
        && snapshot.identity_validation != "mismatch"
        && snapshot.identity_validation != "needs_sign_in"
    {
        let seconds = snapshot.integer_retry().unwrap_or(60).clamp(60, 86_400);
        cooldowns.hold(ccs, &record.identity_key, now + seconds * 1000, now);
    }
    let current = read_credential(ccs, record);
    let stale = current
        .as_ref()
        .is_none_or(|identity| identity.identity_key() != record.identity_key);
    if stale || !matches {
        let mut out = unavailable(record, "needs_sign_in", "mismatch");
        out["status"] = json!("needs_sign_in");
        return Some(out);
    }
    if snapshot.identity_validation == "mismatch" || snapshot.identity_validation == "needs_sign_in"
    {
        let mut out = unavailable(record, "needs_sign_in", &snapshot.identity_validation);
        out["status"] = json!("needs_sign_in");
        out["identityValidation"] = json!(snapshot.identity_validation);
        return Some(out);
    }
    if (snapshot.status == "fresh" || snapshot.status == "ok")
        && !(snapshot.identity_verified && snapshot.identity_validation == "verified")
    {
        return Some(unavailable(record, "unavailable", "unavailable"));
    }
    Some(worker_value(&snapshot))
}

fn ceil_div(value: i64, by: i64) -> i64 {
    (value + by - 1) / by
}

fn worker_value(snapshot: &Snapshot) -> Value {
    let mut out = json!({
        "profileId": snapshot.profile_id,
        "identityKey": snapshot.identity_key,
        "credentialRevision": snapshot.credential_revision,
        "email": snapshot.email,
        "status": snapshot.status,
        "fetchedAt": snapshot.fetched_at,
        "sampledAt": snapshot.sampled_at,
        "windows": snapshot.windows,
        "source": snapshot.source,
        "identityVerified": snapshot.identity_verified,
        "identityValidation": snapshot.identity_validation,
    });
    if let Some(retry) = snapshot.retry_after_seconds {
        out["retryAfterSeconds"] = json!(retry);
    }
    if let Some(method) = &snapshot.quota_method {
        out["quotaMethod"] = json!(method);
    }
    if let Some(message) = &snapshot.message {
        out["message"] = json!(message);
    }
    out
}

#[derive(Clone)]
struct Cache {
    revision: String,
    identity_key: String,
    result: Option<Value>,
    last_good: Option<Value>,
    checked_at: i64,
    refreshed_at: i64,
    retry_at: i64,
    failed: bool,
}

impl Cache {
    fn fresh(revision: String, identity_key: String, last_good: Option<Value>) -> Self {
        Self {
            revision,
            identity_key,
            result: None,
            last_good,
            checked_at: i64::MIN / 4,
            refreshed_at: i64::MIN / 4,
            retry_at: i64::MIN / 4,
            failed: false,
        }
    }
}

fn fallback(profile: &Profile) -> Value {
    let Some(public) = profile.public_row() else {
        return json!({});
    };
    let email = public["email"].clone();
    let available = public["available"] == json!(true);
    json!({
        "id": format!("antigravity:profile:{}", profile.id),
        "provider": "antigravity",
        "providerLabel": "Antigravity",
        "label": profile.label.as_ref().map_or(email, |label| json!(label)),
        "email": (profile.public_row().map(|row| row["email"].clone())).unwrap_or(Value::Null),
        "platform": "ubuntu",
        "source": "Antigravity saved login on Ubuntu",
        "status": if available { "unavailable" } else { "needs_sign_in" },
        "message": if available { UNAVAILABLE_MESSAGE } else { "This Antigravity profile needs a verified sign-in." },
        "fetchedAt": Value::Null,
        "sampledAt": Value::Null,
        "isActive": profile.selected,
        "windows": [],
        "capabilities": {
            "codexProfile": Value::Null,
            "claudeProfileId": Value::Null,
            "claudePlatforms": [],
            "antigravityProfileId": profile.id,
            "antigravityHostIds": if available { json!(["ubuntu"]) } else { json!([]) },
        },
    })
}

fn apply_sample(profile: &Profile, sample: Option<&Value>, cache: &mut Cache, now: i64) -> Value {
    let mut result = fallback(profile);
    let mut invalidate_last_good = false;
    let mut retry_after = FAILURE_BACKOFF_MS;
    let mut reported_backoff = false;
    let Some(sample) = sample else {
        result["status"] = json!("error");
        result["message"] = json!(UNAVAILABLE_MESSAGE);
        return settle_cache(
            profile,
            result,
            cache,
            now,
            retry_after,
            reported_backoff,
            invalidate_last_good,
        );
    };
    let snapshot = Snapshot::from_value(sample);
    let sample_email = snapshot
        .email
        .as_deref()
        .and_then(|value| email_value(Some(&json!(value))));
    let unbound = snapshot.profile_id != profile.id
        || snapshot.identity_key != profile.identity_key
        || snapshot.credential_revision != profile.credential_revision
        || (snapshot.email.is_some()
            && sample_email.as_deref().map(str::to_lowercase)
                != Some(profile.email.to_lowercase()))
        || (snapshot.successful() && sample_email.is_none());
    if unbound {
        invalidate_last_good = true;
        result["status"] = json!("error");
        result["statusReason"] = json!("identity_unbound");
        result["message"] = json!(IDENTITY_UNBOUND_MESSAGE);
    } else {
        if let Some(seconds) = snapshot.integer_retry() {
            retry_after = seconds.min(86_400) * 1000;
            reported_backoff = true;
        }
        let status = match snapshot.status.as_str() {
            "fresh" | "ok" => "ok",
            "cached" | "needs_sign_in" | "unavailable" | "no_quota" => snapshot.status.as_str(),
            _ => "error",
        };
        result["status"] = json!(status);
        result["fetchedAt"] = timestamp_value(snapshot.fetched_at.as_deref());
        result["sampledAt"] = timestamp_value(snapshot.sampled_at.as_deref());
        if let Some(method) = &snapshot.quota_method {
            result["quotaMethod"] = json!(method);
        }
        let sampled_ms = result["sampledAt"].as_str().and_then(js_date);
        let fresh_enough = sampled_ms.is_some_and(|at| at <= now + 30_000);
        if matches!(status, "ok" | "cached") && sampled_ms.is_some() {
            if fresh_enough {
                let windows: Vec<Value> = snapshot
                    .windows
                    .iter()
                    .take(MAX_WINDOWS)
                    .filter_map(pool_window_value)
                    .collect();
                if windows.is_empty() {
                    result["status"] = json!("error");
                }
                result["windows"] = Value::Array(windows);
            } else {
                result["status"] = json!("error");
            }
        } else if matches!(status, "ok" | "cached") {
            result["status"] = json!("error");
        }
        if matches!(
            result["status"].as_str(),
            Some("needs_sign_in" | "no_quota")
        ) {
            invalidate_last_good = true;
        }
        result["message"] = match result["status"].as_str().unwrap_or("error") {
            "ok" => Value::Null,
            "cached" => json!(CACHED_MESSAGE),
            "needs_sign_in" => json!(SIGN_IN_MESSAGE),
            "no_quota" => Value::Null,
            _ => match snapshot.status.as_str() {
                "rate_limited" => json!(RATE_LIMITED_MESSAGE),
                "unavailable" | "error" => snapshot
                    .message
                    .clone()
                    .map_or_else(|| json!(UNAVAILABLE_MESSAGE), Value::String),
                _ => json!(UNAVAILABLE_MESSAGE),
            },
        };
    }
    settle_cache(
        profile,
        result,
        cache,
        now,
        retry_after,
        reported_backoff,
        invalidate_last_good,
    )
}

pub(crate) fn rate_limited(row: &Value) -> bool {
    row["cacheReason"] == "rate_limited" || row["message"] == RATE_LIMITED_MESSAGE
}

fn settle_cache(
    profile: &Profile,
    result: Value,
    cache: &mut Cache,
    now: i64,
    retry_after: i64,
    reported_backoff: bool,
    invalidate_last_good: bool,
) -> Value {
    if invalidate_last_good {
        cache.last_good = None;
    }
    let valid = matches!(result["status"].as_str(), Some("ok" | "cached"));
    if valid {
        let older = match (
            cache
                .last_good
                .as_ref()
                .and_then(|good| good["sampledAt"].as_str())
                .and_then(js_date),
            result["sampledAt"].as_str().and_then(js_date),
        ) {
            (Some(good), Some(this)) => this < good,
            _ => false,
        };
        if older {
            let mut carried = cache.last_good.clone().unwrap_or(Value::Null);
            carried["isActive"] = json!(profile.selected);
            carried["status"] = json!("cached");
            carried["cacheReason"] = json!("read_failed");
            carried["message"] = json!(OLDER_SAMPLE_MESSAGE);
            cache.result = Some(carried);
        } else {
            cache.result = Some(result);
        }
        cache.last_good = cache.result.clone();
        cache.retry_at = if cache
            .result
            .as_ref()
            .is_some_and(|r| r["status"] == json!("cached"))
            && reported_backoff
        {
            now + retry_after
        } else {
            now
        };
    } else {
        cache.result = match cache.last_good.clone() {
            Some(mut good) => {
                good["isActive"] = json!(profile.selected);
                good["status"] = json!("cached");
                good["cacheReason"] = json!(if reported_backoff {
                    "rate_limited"
                } else {
                    "read_failed"
                });
                good["message"] = json!(LAST_SAVED_MESSAGE);
                Some(good)
            }
            None => Some(result),
        };
        cache.retry_at = now + retry_after;
    }
    cache.failed = !valid;
    cache.checked_at = now;
    cache.result.clone().unwrap_or(Value::Null)
}

fn timestamp_value(word: Option<&str>) -> Value {
    word.and_then(|text| timestamp_word(Some(&json!(text))))
        .map_or(Value::Null, Value::String)
}

#[derive(Default)]
pub(crate) struct QuotaService {
    caches: HashMap<String, Cache>,
}

pub(crate) struct Read<'a> {
    pub(crate) ccs: &'a Path,
    pub(crate) state: &'a RegistryState,
    pub(crate) live: Option<&'a LiveIdentity>,
    pub(crate) now: i64,
}

impl QuotaService {
    pub(crate) fn get_accounts(
        &mut self,
        read: &Read<'_>,
        worker: &mut dyn FnMut(&str) -> Option<Value>,
        cooldowns: &mut Cooldowns,
        refresh: bool,
    ) -> Vec<Value> {
        let first = self.profiles(read);
        let accounts: Vec<Value> = first
            .iter()
            .map(|profile| self.get_profile(read, profile, worker, cooldowns, refresh))
            .collect();
        let current = self.profiles(read);
        current
            .iter()
            .map(|profile| {
                let previous = first.iter().find(|row| row.id == profile.id);
                let sampled = accounts.iter().find(|account| {
                    account["capabilities"]["antigravityProfileId"].as_str()
                        == Some(profile.id.as_str())
                });
                if previous.is_none()
                    || sampled.is_none()
                    || previous.is_some_and(|row| {
                        row.identity_key != profile.identity_key
                            || row.credential_revision != profile.credential_revision
                    })
                    || !profile.identity_verified
                    || !profile.available
                {
                    self.caches.remove(&profile.id);
                    let mut row = fallback(profile);
                    row["isActive"] = json!(profile.selected);
                    profile.shown(&mut row);
                    return row;
                }
                let mut row = sampled.cloned().unwrap_or(Value::Null);
                row["isActive"] = json!(profile.selected);
                profile.shown(&mut row);
                row
            })
            .collect()
    }

    #[allow(
        dead_code,
        reason = "the synchronous tray seam; wired with the runtime cache"
    )]
    fn cached_accounts(&self, read: &Read<'_>) -> Vec<Value> {
        self.profiles(read)
            .iter()
            .map(|profile| {
                if !profile.identity_verified || !profile.available {
                    return fallback(profile);
                }
                let cache = self.caches.get(&profile.id);
                let revision = profile.revision_key();
                if let Some(cache) = cache {
                    if cache.revision == revision
                        && let Some(result) = &cache.result
                    {
                        let mut row = result.clone();
                        row["isActive"] = json!(profile.selected);
                        profile.shown(&mut row);
                        return row;
                    }
                    if cache.identity_key == profile.identity_key
                        && let Some(carried) =
                            cache.result.clone().or_else(|| cache.last_good.clone())
                    {
                        let mut row = carried;
                        row["isActive"] = json!(profile.selected);
                        profile.shown(&mut row);
                        row["status"] = json!("cached");
                        row["cacheReason"] = json!("source_changed");
                        row["message"] =
                            json!("Showing the last saved sample while the new sign-in is read.");
                        return row;
                    }
                }
                fallback(profile)
            })
            .collect()
    }

    #[allow(
        dead_code,
        reason = "the TS `invalidate()` seam; wired with the runtime cache"
    )]
    fn invalidate(&mut self) {
        self.caches.clear();
    }

    fn profiles(&self, read: &Read<'_>) -> Vec<Profile> {
        let overlay = read_inventory(read.state, read.live, read.now);
        let rows = map_profiles(read.ccs, read.state, &overlay);
        if rows.len() > MAX_PROFILES {
            return Vec::new();
        }
        let mut ids = std::collections::HashSet::new();
        let mut identities = std::collections::HashSet::new();
        let mut selected = 0;
        let mut profiles = Vec::new();
        for row in rows {
            let Some(mut profile) = Profile::from_row(&row) else {
                return Vec::new();
            };
            profile.label = read
                .state
                .profile(&profile.id)
                .and_then(|record| record.label.clone());
            if profile.id.len() > 64
                || !ids.insert(profile.id.clone())
                || (profile.identity_verified && !identities.insert(profile.identity_key.clone()))
            {
                return Vec::new();
            }
            if profile.identity_verified && profile.selected {
                selected += 1;
            }
            profiles.push(profile);
        }
        if selected > 1 {
            return Vec::new();
        }
        profiles
    }

    fn get_profile(
        &mut self,
        read: &Read<'_>,
        profile: &Profile,
        worker: &mut dyn FnMut(&str) -> Option<Value>,
        cooldowns: &mut Cooldowns,
        refresh: bool,
    ) -> Value {
        let now = read.now;
        if !profile.identity_verified || !profile.available {
            self.caches.remove(&profile.id);
            let mut row = fallback(profile);
            row["isActive"] = json!(profile.selected);
            profile.shown(&mut row);
            return row;
        }
        let revision = profile.revision_key();
        if self
            .caches
            .get(&profile.id)
            .is_none_or(|cache| cache.revision != revision)
        {
            let carried = self
                .caches
                .get(&profile.id)
                .filter(|cache| cache.identity_key == profile.identity_key)
                .and_then(|cache| cache.last_good.clone());
            self.caches.insert(
                profile.id.clone(),
                Cache::fresh(revision, profile.identity_key.clone(), carried),
            );
        }
        let cache = self
            .caches
            .get_mut(&profile.id)
            .expect("cache just ensured");
        let forced = refresh && now - cache.refreshed_at >= REFRESH_DEBOUNCE_MS;
        if forced {
            cache.refreshed_at = now;
        }
        let backoff = if cache.failed {
            FAILURE_BACKOFF_MS
        } else {
            TTL_MS
        };
        let expired = now - cache.checked_at >= backoff;
        let should_collect = now >= cache.retry_at && (forced || cache.result.is_none() || expired);
        let result = if should_collect {
            let collected =
                collect_quota(read.ccs, read.state, &profile.id, cooldowns, worker, now);
            apply_sample(profile, collected.as_ref(), cache, now)
        } else {
            cache.result.clone().unwrap_or_else(|| fallback(profile))
        };
        let mut row = result;
        row["isActive"] = json!(profile.selected);
        profile.shown(&mut row);
        row
    }
}

pub(crate) fn public_quotas(accounts: &[Value], now: i64, clock: i64) -> Option<Value> {
    aac_views::antigravity::quotas_words(accounts, now as f64, clock as f64)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::antigravity_runtime::read_state;
    use base64::Engine as _;
    use serde_json::Value;

    const CASES: &str = include_str!("../../../tests/parity/g6/quota-cases.json");

    fn private(path: &Path, directory: bool) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = if directory { 0o700 } else { 0o600 };
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        }
        let _ = (path, directory);
    }

    fn write(path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
            private(parent, true);
        }
        std::fs::write(path, bytes).unwrap();
        private(path, false);
    }

    fn materialize(registry: &Value) -> (tempfile::TempDir, std::path::PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let ccs = temp.path().to_path_buf();
        private(&ccs, true);
        let mut records = Vec::new();
        for profile in registry["profiles"].as_array().unwrap() {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(profile["credential"]["bytes"].as_str().unwrap())
                .unwrap();
            let fingerprint = crate::antigravity_runtime::sha256_hex(&bytes);
            write(
                &ccs.join("antigravity-instances")
                    .join(profile["id"].as_str().unwrap())
                    .join("ubuntu")
                    .join(format!("credential-{fingerprint}.bin")),
                &bytes,
            );
            let identity = profile["identity"].clone();
            records.push(json!({
                "id": profile["id"],
                "email": profile["email"],
                "identityKey": LiveIdentity::from_value(&identity).unwrap().identity_key(),
                "credential": {
                    "fingerprint": fingerprint,
                    "format": profile["credential"]["format"],
                    "identity": identity,
                    "savedAt": profile["identity"]["verifiedAt"],
                },
            }));
        }
        write(
            &ccs.join("antigravity-profiles")
                .join("registry-000000000001.json"),
            json!({
                "version": 1,
                "revision": 1,
                "profiles": records,
                "active": registry["active"],
                "transaction": null,
            })
            .to_string()
            .as_bytes(),
        );
        (temp, ccs)
    }

    #[test]
    fn a_renamed_profile_shows_its_label_on_every_row_and_follows_a_rename_at_once() {
        let cases: Value = serde_json::from_str(CASES).unwrap();
        let (_temp, ccs) = materialize(&cases["registry"]);
        let file = ccs
            .join("antigravity-profiles")
            .join("registry-000000000001.json");
        let mut document: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        let first = document["profiles"][0]["id"].as_str().unwrap().to_owned();
        let email = document["profiles"][0]["email"].clone();
        let id = format!("antigravity:profile:{first}");
        let mut service = QuotaService::default();
        let mut cooldowns = Cooldowns::default();
        let now = js_date("2026-10-01T17:00:00.000Z").unwrap();
        let mut none = |_: &str| -> Option<Value> { None };
        let mut shown = |state: &RegistryState, service: &mut QuotaService| {
            let read = Read {
                ccs: &ccs,
                state,
                live: None,
                now,
            };
            let rows = service.get_accounts(&read, &mut none, &mut cooldowns, false);
            rows.into_iter().find(|row| row["id"] == id).unwrap()
        };
        let row = shown(&read_state(&ccs).unwrap(), &mut service);
        assert_eq!(row["label"], email);
        document["profiles"][0]["label"] = json!("");
        write(&file, document.to_string().as_bytes());
        assert_eq!(
            shown(&read_state(&ccs).unwrap(), &mut service)["label"],
            email
        );
        document["profiles"][0]["label"] = json!("Work Gemini");
        write(&file, document.to_string().as_bytes());
        let row = shown(&read_state(&ccs).unwrap(), &mut service);
        assert_eq!(row["label"], "Work Gemini");
        assert_eq!(row["email"], email);
        assert_eq!(row["capabilities"]["antigravityProfileId"], json!(first));
    }

    #[test]
    fn a_held_account_says_it_is_rate_limited() {
        let cases: Value = serde_json::from_str(CASES).unwrap();
        let (_temp, ccs) = materialize(&cases["registry"]);
        let state = read_state(&ccs).unwrap();
        let now = js_date("2026-10-01T17:00:00.000Z").unwrap();
        let record = &state.profiles[0];
        let id = format!("antigravity:profile:{}", record.id);
        let read = Read {
            ccs: &ccs,
            state: &state,
            live: None,
            now,
        };
        let mut worker = |_: &str| -> Option<Value> { None };
        let mut cooldowns = Cooldowns::default();
        let shown = |cooldowns: &mut Cooldowns, worker: &mut dyn FnMut(&str) -> Option<Value>| {
            QuotaService::default()
                .get_accounts(&read, worker, cooldowns, false)
                .into_iter()
                .find(|row| row["id"] == id)
                .unwrap()
        };
        let open = shown(&mut cooldowns, &mut worker);
        assert!(!rate_limited(&open), "{open}");
        cooldowns.hold(&ccs, &record.identity_key, now + 600_000, now);
        let held = shown(&mut cooldowns, &mut worker);
        assert_eq!(held["message"], RATE_LIMITED_MESSAGE, "{held}");
        assert!(rate_limited(&held), "{held}");
    }

    #[test]
    fn agy_failure_messages_survive_the_snapshot_round_trip() {
        let cases: Value = serde_json::from_str(CASES).unwrap();
        let (_temp, ccs) = materialize(&cases["registry"]);
        let state = read_state(&ccs).unwrap();
        let now = js_date("2026-10-01T17:00:00.000Z").unwrap();
        let record = &state.profiles[0];
        let id = format!("antigravity:profile:{}", record.id);
        let ask = crate::antigravity_agy::ProfileAsk {
            profile_id: &record.id,
            email: &record.email,
            identity_key: &record.identity_key,
            credential_revision: &record.credential.fingerprint,
        };
        for (reply, expected) in [
            (
                json!({
                    "status": "update_antigravity",
                    "reason": "Update Antigravity to 1.5.22 or newer to see limits."
                }),
                "Update Antigravity to 1.5.22 or newer to see limits.",
            ),
            (
                json!({
                    "status": "unavailable",
                    "reason": "Antigravity limits could not be read in time."
                }),
                "Antigravity limits could not be read in time.",
            ),
        ] {
            let sample = crate::antigravity_agy::snapshot(&ask, Some(&reply), now);
            let mut service = QuotaService::default();
            let mut cooldowns = Cooldowns::default();
            let mut worker = |_: &str| -> Option<Value> { Some(sample.clone()) };
            let read = Read {
                ccs: &ccs,
                state: &state,
                live: None,
                now,
            };
            let rows = service.get_accounts(&read, &mut worker, &mut cooldowns, false);
            let row = rows.iter().find(|row| row["id"] == id).unwrap();
            assert_eq!(row["status"], "unavailable", "{row}");
            assert_eq!(row["message"], json!(expected), "{row}");
        }
    }

    #[test]
    fn a_worker_message_outside_the_display_gates_shows_the_generic_word() {
        let cases: Value = serde_json::from_str(CASES).unwrap();
        let (_temp, ccs) = materialize(&cases["registry"]);
        let state = read_state(&ccs).unwrap();
        let now = js_date("2026-10-01T17:00:00.000Z").unwrap();
        let record = &state.profiles[0];
        let id = format!("antigravity:profile:{}", record.id);
        let ask = crate::antigravity_agy::ProfileAsk {
            profile_id: &record.id,
            email: &record.email,
            identity_key: &record.identity_key,
            credential_revision: &record.credential.fingerprint,
        };
        let reply = json!({
            "status": "unavailable",
            "reason": "Antigravity limits could not be read in time."
        });
        for hostile in [
            Value::String("x".repeat(MAX_REASON_CHARS + 1)),
            json!("Antigravity limits\ncould not be read."),
            json!(""),
            json!("   "),
            json!("token sk-live-FAKE {x}"),
            json!("read https://example.test/limits"),
            json!("access_token expired"),
            json!("eyJhbGciOiJIUzI1NiJ9.payload.signature"),
        ] {
            let mut sample = crate::antigravity_agy::snapshot(&ask, Some(&reply), now);
            sample["message"] = hostile.clone();
            let mut service = QuotaService::default();
            let mut cooldowns = Cooldowns::default();
            let mut worker = |_: &str| -> Option<Value> { Some(sample.clone()) };
            let read = Read {
                ccs: &ccs,
                state: &state,
                live: None,
                now,
            };
            let rows = service.get_accounts(&read, &mut worker, &mut cooldowns, false);
            let row = rows.iter().find(|row| row["id"] == id).unwrap();
            assert_eq!(row["status"], "unavailable", "{row}");
            assert_eq!(
                row["message"],
                json!(UNAVAILABLE_MESSAGE),
                "{row} {hostile}"
            );
        }
    }

    #[test]
    fn a_fresh_sample_with_no_usable_window_shows_the_generic_word() {
        let cases: Value = serde_json::from_str(CASES).unwrap();
        let (_temp, ccs) = materialize(&cases["registry"]);
        let state = read_state(&ccs).unwrap();
        let now = js_date("2026-10-01T17:00:00.000Z").unwrap();
        let record = &state.profiles[0];
        let id = format!("antigravity:profile:{}", record.id);
        let ask = crate::antigravity_agy::ProfileAsk {
            profile_id: &record.id,
            email: &record.email,
            identity_key: &record.identity_key,
            credential_revision: &record.credential.fingerprint,
        };
        let reply = json!({
            "status": "ok",
            "windows": [{"windowStart": "2026-10-01T15:00:00.000Z", "windowEnd": "2026-10-01T16:00:00.000Z"}]
        });
        let mut sample = crate::antigravity_agy::snapshot(&ask, Some(&reply), now);
        assert_eq!(sample["status"], "fresh", "{sample}");
        sample["windows"] = json!([]);
        sample["message"] = json!("a fresh sample carries no reason");
        let mut service = QuotaService::default();
        let mut cooldowns = Cooldowns::default();
        let mut worker = |_: &str| -> Option<Value> { Some(sample.clone()) };
        let read = Read {
            ccs: &ccs,
            state: &state,
            live: None,
            now,
        };
        let rows = service.get_accounts(&read, &mut worker, &mut cooldowns, false);
        let row = rows.iter().find(|row| row["id"] == id).unwrap();
        assert_eq!(row["status"], "error", "{row}");
        assert_eq!(row["message"], json!(UNAVAILABLE_MESSAGE), "{row}");
    }

    #[test]
    fn agy_quota_method_reaches_the_rendered_desktop_dashboards_live_and_cached() {
        use crate::account_usage::{Desktop, dashboard};
        use aac_views::{home::fed, js_json};

        let cases: Value = serde_json::from_str(CASES).unwrap();
        let (_temp, ccs) = materialize(&cases["registry"]);
        let state = read_state(&ccs).unwrap();
        let record = &state.profiles[0];
        let id = format!("antigravity:profile:{}", record.id);
        let ask = crate::antigravity_agy::ProfileAsk {
            profile_id: &record.id,
            email: &record.email,
            identity_key: &record.identity_key,
            credential_revision: &record.credential.fingerprint,
        };
        let updated_at = "2026-10-01T17:00:00.000Z";
        let now = js_date(updated_at).unwrap();
        let quotas = [
            ("gemini-5h", 21, 300),
            ("gemini-weekly", 32, 10080),
            ("3p-5h", 43, 300),
            ("3p-weekly", 54, 10080),
        ];
        let windows: Vec<_> = quotas
            .into_iter()
            .map(|(key, used, minutes)| {
                json!({"key": key, "label": key, "usedPercent": used, "windowMinutes": minutes, "kind": "rate_limit"})
            })
            .collect();
        let live = crate::antigravity_agy::snapshot(
            &ask,
            Some(&json!({"status": "ok", "windows": windows})),
            now,
        );
        assert_eq!(live["quotaMethod"], "agy-usage", "agy snapshot");
        let later = now + TTL_MS + 1;
        let failed =
            crate::antigravity_agy::snapshot(&ask, Some(&json!({"status": "unavailable"})), later);
        let mut service = QuotaService::default();
        let mut cooldowns = Cooldowns::default();
        for (at, snapshot, status) in [(now, live, "ok"), (later, failed, "cached")] {
            let mut worker = |profile: &str| (profile == record.id).then(|| snapshot.clone());
            let read = Read {
                ccs: &ccs,
                state: &state,
                live: None,
                now: at,
            };
            let rows = service.get_accounts(&read, &mut worker, &mut cooldowns, false);
            let assert_row = |rows: &[Value], stage: &str| {
                let row = rows.iter().find(|row| row["id"] == id).unwrap();
                assert_eq!(row["status"], status, "{stage}");
                assert_eq!(row["quotaMethod"], "agy-usage", "{stage} ({status})");
                let windows = row["windows"].as_array().unwrap();
                assert_eq!(windows.len(), quotas.len(), "{stage} ({status})");
                for (window, (key, used, _)) in windows.iter().zip(quotas) {
                    assert_eq!(window["key"], key, "{stage} ({status})");
                    assert_eq!(window["usedPercent"].as_f64(), Some(f64::from(used)));
                }
            };
            assert_row(&rows, "get_accounts");
            for desktop in [Desktop::Mac, Desktop::Windows] {
                let sample = dashboard::build(
                    desktop,
                    true,
                    dashboard::Input {
                        rows: rows.clone(),
                        visibility: &json!({}),
                        visibility_available: true,
                        refresh_seconds: 60,
                        lifecycle: &dashboard::Lifecycle::default(),
                        signins: None,
                        server: None,
                        logins_step3: false,
                    },
                )
                .unwrap();
                assert_row(
                    sample.dashboard["accounts"].as_array().unwrap(),
                    "dashboard::build",
                );
                let prepared = fed::prepare_dashboard(
                    &js_json::write(&sample.dashboard),
                    &js_json::write(&sample.facts),
                )
                .unwrap();
                let rendered: Value =
                    serde_json::from_slice(&prepared.render(updated_at, at)).unwrap();
                assert_row(rendered["accounts"].as_array().unwrap(), "fed render");
            }
        }
    }

    #[test]
    fn a_no_quota_read_is_shown_as_no_quota_and_replaces_an_older_reading() {
        let cases: Value = serde_json::from_str(CASES).unwrap();
        let (_temp, ccs) = materialize(&cases["registry"]);
        let state = read_state(&ccs).unwrap();
        let now = js_date("2026-10-01T17:00:00.000Z").unwrap();
        let record = &state.profiles[0];
        let id = format!("antigravity:profile:{}", record.id);
        let read = |now| Read {
            ccs: &ccs,
            state: &state,
            live: None,
            now,
        };
        let sampled = "2026-10-01T17:00:00.000Z";
        let quota = json!({
            "profileId": record.id,
            "identityKey": record.identity_key,
            "credentialRevision": record.credential.fingerprint,
            "email": record.email,
            "status": "fresh",
            "fetchedAt": sampled,
            "sampledAt": sampled,
            "windows": [{
                "key": "cli-gemini-weekly",
                "label": "Gemini weekly",
                "usedPercent": 29.68,
                "remainingPercent": 70.32,
                "resetAt": "2026-10-05T04:00:00.000Z",
                "windowMinutes": 10080,
                "kind": "rate_limit"
            }],
            "source": "native-consumer",
            "identityVerified": true,
            "identityValidation": "verified",
            "quotaMethod": "agy-usage",
        });
        let no_quota = json!({
            "profileId": record.id,
            "identityKey": record.identity_key,
            "credentialRevision": record.credential.fingerprint,
            "email": record.email,
            "status": "no_quota",
            "fetchedAt": Value::Null,
            "sampledAt": Value::Null,
            "windows": [],
            "source": "native-consumer",
            "identityVerified": false,
            "identityValidation": "unavailable",
            "message": Value::Null,
        });
        let mut service = QuotaService::default();
        let mut cooldowns = Cooldowns::default();
        let mut with_quota = |_: &str| -> Option<Value> { Some(quota.clone()) };
        let rows = service.get_accounts(&read(now), &mut with_quota, &mut cooldowns, false);
        let row = rows.iter().find(|row| row["id"] == id).unwrap();
        assert_eq!(row["status"], "ok", "{row}");
        assert_eq!(row["windows"].as_array().unwrap().len(), 1);

        let mut without_quota = |_: &str| -> Option<Value> { Some(no_quota.clone()) };
        let later = now + REFRESH_DEBOUNCE_MS + 1;
        let rows = service.get_accounts(&read(later), &mut without_quota, &mut cooldowns, true);
        let row = rows.iter().find(|row| row["id"] == id).unwrap();
        assert_eq!(row["status"], "no_quota", "{row}");
        assert_eq!(row["message"], Value::Null, "{row}");
        assert_eq!(
            row["windows"],
            json!([]),
            "the plan reports no window: {row}"
        );
        assert_eq!(row["sampledAt"], Value::Null);

        let public = public_quotas(&rows, later, later).unwrap();
        let public = &public["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == id)
            .unwrap();
        assert_eq!(public["status"], "no_quota", "{public}");
        assert_eq!(public["message"], Value::Null, "{public}");
        assert_eq!(public["windows"], json!([]));
    }

    #[test]
    fn a_no_quota_row_never_fails_the_store_batch_and_is_kept_as_no_reading() {
        let cases: Value = serde_json::from_str(CASES).unwrap();
        let (_temp, ccs) = materialize(&cases["registry"]);
        let state = read_state(&ccs).unwrap();
        let now = js_date("2026-10-01T17:00:00.000Z").unwrap();
        let later = now + REFRESH_DEBOUNCE_MS + 1;
        let record = &state.profiles[0];
        let id = format!("antigravity:profile:{}", record.id);
        let read = |now| Read {
            ccs: &ccs,
            state: &state,
            live: None,
            now,
        };
        let ask = crate::antigravity_agy::ProfileAsk {
            profile_id: &record.id,
            email: &record.email,
            identity_key: &record.identity_key,
            credential_revision: &record.credential.fingerprint,
        };
        let quota_reply = json!({
            "status": "ok",
            "quotaMethod": "agy-usage",
            "windows": [{
                "key": "cli-gemini-weekly",
                "label": "Gemini weekly",
                "usedPercent": 29.68,
                "remainingPercent": 70.32,
                "resetAt": "2026-10-05T04:00:00.000Z",
                "windowMinutes": 10080,
                "kind": "rate_limit",
            }]
        });
        let no_quota_reply = json!({
            "status": "no_quota_plan",
            "reason": "This Antigravity plan does not include bundled coding quota."
        });
        let mut service = QuotaService::default();
        let mut cooldowns = Cooldowns::default();
        let mut with_quota = |_: &str| -> Option<Value> {
            Some(crate::antigravity_agy::snapshot(
                &ask,
                Some(&quota_reply),
                now,
            ))
        };
        let rows = service.get_accounts(&read(now), &mut with_quota, &mut cooldowns, false);
        let reading = rows.iter().find(|row| row["id"] == id).cloned().unwrap();
        assert_eq!(reading["status"], "ok", "{reading}");
        let mut without_quota = |_: &str| -> Option<Value> {
            Some(crate::antigravity_agy::snapshot(
                &ask,
                Some(&no_quota_reply),
                later,
            ))
        };
        let rows = service.get_accounts(&read(later), &mut without_quota, &mut cooldowns, true);
        let no_quota = rows.iter().find(|row| row["id"] == id).cloned().unwrap();
        assert_eq!(no_quota["status"], "no_quota", "{no_quota}");

        let at = |ms: i64| aac_num::ecma::to_iso_string(ms).unwrap();
        let codex = |sampled: i64, used: i64| {
            json!({
                "id": "codex:fixture", "provider": "codex", "email": null, "providerLabel": "Codex",
                "label": "Codex fixture", "platform": "windows", "source": "Fixture",
                "status": "ok", "fetchedAt": at(sampled), "sampledAt": at(sampled), "isActive": true,
                "windows": [{
                    "key": "five_hour", "label": "5 hour", "usedPercent": used, "remainingPercent": 100 - used,
                    "resetAt": at(sampled + 3_600_000), "windowMinutes": 300,
                }]
            })
        };
        let reading_tick = json!({ "now": now, "accounts": [codex(now, 10), reading] });
        let no_quota_tick =
            json!({ "now": later, "accounts": [codex(later, 12), no_quota.clone()] });

        let root = tempfile::tempdir().unwrap();
        let host = crate::store_host::StoreHost::new(crate::store_host::StoreBoot {
            binding_identity: aac_store::build_identity(),
            dir: root.path().join("store"),
            retention_days: 0,
            cache_bytes: None,
            activity_retention_days: None,
            snapshot_directory: None,
            share_backup_dir: None,
            share_backup_off: true,
        });
        host.open_at_boot();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let dashboard =
            |tick: &Value| runtime.block_on(host.call("recordDashboard".into(), tick.to_string()));
        dashboard(&reading_tick).expect("the reading tick");
        let kept = dashboard(&no_quota_tick)
            .expect("a no-quota account never fails the dashboard batch")
            .parse::<Value>()
            .unwrap();
        assert_eq!(kept["rejected"].as_u64(), Some(0), "{kept}");
        let mut no_reading = no_quota.clone();
        no_reading["status"] = json!("unavailable");
        no_reading.as_object_mut().unwrap().remove("message");
        let no_quota_row = std::slice::from_ref(&no_quota);
        assert_eq!(
            crate::dashboard_observations::observations(no_quota_row, later, i64::MIN)
                .expect("the no-quota row is an observation"),
            crate::dashboard_observations::observations(&[no_reading], later, i64::MIN)
                .expect("the same row without a reading"),
            "the Store keeps a no-quota account exactly as an account with no reading"
        );
        let history = runtime
            .block_on(host.call(
                "historyRecords".into(),
                json!({ "fromMs": now, "toMs": later, "nowMs": later, "thinning": { "kind": "none" } })
                    .to_string(),
            ))
            .unwrap()
            .parse::<Value>()
            .unwrap();
        let records = history.as_array().unwrap();
        let of = |id: &str| {
            records
                .iter()
                .filter(|record| record["accountId"] == id)
                .collect::<Vec<_>>()
        };
        let gone = of(&id)
            .into_iter()
            .filter(|record| record["status"] == "unavailable")
            .collect::<Vec<_>>();
        assert!(!gone.is_empty(), "{records:?}");
        assert!(
            gone.iter().all(|record| record["windows"] == json!([])),
            "a no-quota account shows no window: {gone:?}"
        );
        assert_eq!(
            of("codex:fixture")
                .last()
                .and_then(|record| record["windows"][0]["usedPercent"].as_f64()),
            Some(12.0),
            "the healthy account in the same batch is stored: {records:?}"
        );
        host.close_engine().unwrap();

        let sampler_root = tempfile::tempdir().unwrap();
        let sampler_dir = sampler_root.path().join("store");
        let engine =
            aac_store::ops::open_engine(sampler_dir.to_str().unwrap(), None, None).unwrap();
        let quota_pass = |tick: &Value| {
            let dashboards = vec![json!({ "accounts": tick["accounts"] })];
            aac_store::sampler::record_sample(
                &engine,
                &aac_store::sampler::merge_accounts(&dashboards),
                tick["now"].as_i64().unwrap(),
            )
        };
        quota_pass(&reading_tick).expect("the reading pass");
        let pass = quota_pass(&no_quota_tick).expect("the no-quota pass");
        assert_eq!(
            (pass.sampled, pass.rejected),
            (2, 0),
            "the live quota pass keeps both accounts and rejects none"
        );
        drop(engine);
    }
}
