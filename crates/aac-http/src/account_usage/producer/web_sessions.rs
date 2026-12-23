use super::{Asking, Producer, reading};
use crate::account_usage::{rows, sources::Source};
use aac_agent::web_session::{
    ReqwestTransport, host_platform, iso_seconds,
    muse::{self, MuseBinding, MuseError},
    opencode::{self, OpenCodeError},
    qwen::{self, QwenError},
};
use aac_files::web_session::{self, Surface};
use serde_json::{Value, json};
use std::{collections::HashMap, path::Path, sync::Mutex, time::Duration};

#[derive(Clone, Default)]
struct SurfaceCache {
    fingerprint: String,
    checked_at_ms: i64,
    cooldown_until_ms: i64,
    last_good: Option<Value>,
    unsaved: Option<Unsaved>,
}

#[derive(Clone, Copy)]
enum Unsaved {
    Reading,
    Refusal,
}

const READING_KIND: &str = "web-session";

fn reading_key(surface: Surface, account: Option<&str>) -> String {
    aac_core::sha256_hex(aac_views::js_json::write(&json!([
        "web-session-reading",
        surface.as_str(),
        account
    ])))
}

fn session_binding(session: &web_session::StoredSession) -> String {
    let meta = &session.meta;
    aac_core::sha256_hex(aac_views::js_json::write(&json!([
        meta.fingerprint,
        meta.region,
        meta.workspace_id,
        meta.team_id,
        meta.email,
        meta.plan,
        meta.user_hash
    ])))
}

fn saved_reading(last_good: &Value) -> Value {
    let windows = match last_good.get("windows") {
        Some(windows) => windows.clone(),
        None => json!([last_good]),
    };
    json!({
        "status": "ok",
        "sampledAt": last_good["sampledAt"],
        "fetchedAt": last_good["fetchedAt"],
        "windows": windows
    })
}

impl Producer {
    pub(super) async fn qwen_session(
        &self,
        source: &Source,
        now: i64,
        force: bool,
    ) -> Option<Value> {
        self.recall_session(Surface::Qwen, None, now).await;
        let asking = self.asking(force);
        let row = collect_qwen(&self.root, &self.web_sessions, source, now, asking).await;
        self.keep_session(Surface::Qwen, None, now).await;
        row
    }

    pub(super) async fn muse_session(
        &self,
        source: &Source,
        now: i64,
        force: bool,
    ) -> Option<Value> {
        self.recall_session(Surface::Muse, None, now).await;
        let (home, asking) = (self.home.as_deref(), self.asking(force));
        let row = collect_muse(&self.root, home, &self.web_sessions, source, now, asking).await;
        self.keep_session(Surface::Muse, None, now).await;
        row
    }

    pub(super) async fn wallet_session(
        &self,
        source: &Source,
        now: i64,
        force: bool,
    ) -> Option<Option<Value>> {
        let account = Some(source.id.as_str());
        self.recall_session(Surface::OpencodeWallet, account, now)
            .await;
        let asking = self.asking(force);
        let wallet = collect_wallet(&self.root, &self.web_sessions, source, now, asking).await;
        self.keep_session(Surface::OpencodeWallet, account, now)
            .await;
        wallet
    }

    async fn recall_session(&self, surface: Surface, account: Option<&str>, now: i64) {
        if self.web_sessions.holds(surface, account) {
            return;
        }
        let key = reading_key(surface, account);
        let record = self.saved_observation(&key).await;
        let Some(binding) = record
            .as_ref()
            .and_then(|record| record["identity"]["key"].as_str())
            .map(str::to_owned)
        else {
            return;
        };
        let identity = json!({"kind": READING_KIND, "key": binding});
        if let Some(saved) = reading::saved(record, &key, &identity, now) {
            self.web_sessions
                .recall(surface, account, binding, saved.shown);
        }
    }

    async fn keep_session(&self, surface: Surface, account: Option<&str>, now: i64) {
        let Some((binding, last_good)) = self.web_sessions.take_unsaved(surface, account) else {
            return;
        };
        let key = reading_key(surface, account);
        let identity = json!({"kind": READING_KIND, "key": binding});
        match last_good {
            Some(last_good) => {
                let reading = saved_reading(&last_good);
                let record = reading::saved_record(&key, &identity, &reading, last_good, None);
                self.keep_observation(key, record).await;
            }
            None => {
                self.forget_observation(key, &identity, now, Value::is_null)
                    .await;
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct WebSessionState {
    entries: Mutex<HashMap<(Surface, Option<String>), SurfaceCache>>,
    endpoint: Mutex<Option<String>>,
}

type CacheKey = (Surface, Option<String>);

impl WebSessionState {
    pub(crate) fn clear(&self, surface: Surface, account: Option<&str>) {
        let mut guard = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.remove(&(surface, account.map(str::to_owned)));
    }

    fn holds(&self, surface: Surface, account: Option<&str>) -> bool {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains_key(&(surface, account.map(str::to_owned)))
    }

    fn recall(
        &self,
        surface: Surface,
        account: Option<&str>,
        fingerprint: String,
        last_good: Value,
    ) {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry((surface, account.map(str::to_owned)))
            .or_insert(SurfaceCache {
                fingerprint,
                last_good: Some(last_good),
                ..Default::default()
            });
    }

    fn take_unsaved(
        &self,
        surface: Surface,
        account: Option<&str>,
    ) -> Option<(String, Option<Value>)> {
        let mut guard = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let entry = guard.get_mut(&(surface, account.map(str::to_owned)))?;
        let reading = match entry.unsaved.take()? {
            Unsaved::Reading => Some(entry.last_good.clone()?),
            Unsaved::Refusal => None,
        };
        Some((entry.fingerprint.clone(), reading))
    }

    fn record_refusal(&self, surface: Surface, account: Option<&str>, fingerprint: &str) {
        let mut guard = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(entry) = guard
            .get_mut(&(surface, account.map(str::to_owned)))
            .filter(|entry| entry.fingerprint == fingerprint)
        {
            entry.unsaved = Some(Unsaved::Refusal);
        }
    }

    #[cfg(test)]
    pub(crate) fn set_endpoint(&self, endpoint: Option<String>) {
        let mut guard = self
            .endpoint
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = endpoint;
    }

    fn endpoint(&self) -> Option<String> {
        self.endpoint
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn snapshot(&self, surface: Surface, account: Option<&str>, fingerprint: &str) -> SurfaceCache {
        let guard = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let key: CacheKey = (surface, account.map(str::to_owned));
        match guard.get(&key) {
            Some(entry) if entry.fingerprint == fingerprint => entry.clone(),
            _ => SurfaceCache {
                fingerprint: fingerprint.to_owned(),
                ..Default::default()
            },
        }
    }

    fn record_ok(
        &self,
        surface: Surface,
        account: Option<&str>,
        fingerprint: &str,
        now_ms: i64,
        row: Value,
    ) {
        let mut guard = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let key: CacheKey = (surface, account.map(str::to_owned));
        guard.insert(
            key,
            SurfaceCache {
                fingerprint: fingerprint.to_owned(),
                checked_at_ms: now_ms,
                cooldown_until_ms: 0,
                last_good: Some(row),
                unsaved: Some(Unsaved::Reading),
            },
        );
    }

    fn record_cooldown(
        &self,
        surface: Surface,
        account: Option<&str>,
        fingerprint: &str,
        until_ms: i64,
    ) {
        let mut guard = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let key: CacheKey = (surface, account.map(str::to_owned));
        let entry = guard.entry(key).or_default();
        if entry.fingerprint != fingerprint {
            *entry = SurfaceCache {
                fingerprint: fingerprint.to_owned(),
                ..Default::default()
            };
        }
        entry.cooldown_until_ms = entry.cooldown_until_ms.max(until_ms);
    }
}

fn build_transport(state: &WebSessionState) -> Option<ReqwestTransport> {
    ReqwestTransport::with_endpoint(Duration::from_secs(12), state.endpoint()).ok()
}

fn with_cached_status(mut cached: Value, status: &str, fetched_at: &str, message: &str) -> Value {
    cached["status"] = json!(status);
    cached["fetchedAt"] = json!(fetched_at);
    cached["message"] = json!(aac_core::scrub(message));
    cached
}

fn apply_source_identity(mut row: Value, source: &Source) -> Value {
    row["id"] = json!(source.id);
    if let Some(label) = &source.label {
        row["label"] = json!(label);
    }
    row
}

async fn collect_qwen(
    root: &Path,
    state: &WebSessionState,
    source: &Source,
    now_ms: i64,
    asking: Asking,
) -> Option<Value> {
    let now_iso = iso_seconds(now_ms);
    let platform = host_platform();
    let root_buf = root.to_path_buf();
    let stored = match tokio::task::spawn_blocking(move || {
        web_session::load(&root_buf, Surface::Qwen)
    })
    .await
    {
        Ok(Ok(Some(stored))) => stored,
        _ => {
            return Some(qwen_error_row(
                source,
                platform,
                "needs_sign_in",
                "Paste a Qwen console session to refresh usage.",
                &now_iso,
            ));
        }
    };
    let fp = session_binding(&stored);
    let cached = state.snapshot(Surface::Qwen, None, &fp);

    if asking == Asking::Nobody {
        return Some(match cached.last_good {
            Some(prev) => apply_source_identity(
                with_cached_status(prev, "cached", &now_iso, reading::STILL_READING),
                source,
            ),
            None => qwen_error_row(
                source,
                platform,
                "unavailable",
                "Qwen usage has not been read yet.",
                &now_iso,
            ),
        });
    }

    if asking != Asking::Forced && now_ms < cached.cooldown_until_ms {
        if let Some(prev) = cached.last_good {
            return Some(apply_source_identity(
                with_cached_status(
                    prev,
                    "cached",
                    &now_iso,
                    "Qwen rate limited the usage check; showing the last cached reading.",
                ),
                source,
            ));
        }
        return Some(qwen_error_row(
            source,
            platform,
            "error",
            "Qwen rate limited the usage check; try again later.",
            &now_iso,
        ));
    }

    let Some(transport) = build_transport(state) else {
        return Some(match cached.last_good {
            Some(prev) => apply_source_identity(
                with_cached_status(
                    prev,
                    "cached",
                    &now_iso,
                    "HTTP client unavailable; showing the last cached Qwen reading.",
                ),
                source,
            ),
            None => qwen_error_row(
                source,
                platform,
                "error",
                "HTTP client unavailable for Qwen usage check.",
                &now_iso,
            ),
        });
    };

    match qwen::collect_stored(&transport, &stored, now_ms).await {
        Ok(reading) => {
            let mut row = qwen::to_account_row(&reading, platform, "Pasted Qwen console session");
            row = apply_source_identity(row, source);
            state.record_ok(Surface::Qwen, None, &fp, now_ms, row.clone());
            Some(row)
        }
        Err(QwenError::NeedsSignIn(message)) => {
            state.record_refusal(Surface::Qwen, None, &fp);
            Some(match cached.last_good {
                Some(prev) => apply_source_identity(
                    with_cached_status(prev, "needs_sign_in", &now_iso, &message),
                    source,
                ),
                None => qwen_error_row(source, platform, "needs_sign_in", &message, &now_iso),
            })
        }
        Err(QwenError::RateLimited {
            retry_after_seconds,
            message,
        }) => {
            let until = now_ms.saturating_add((retry_after_seconds * 1000.0) as i64);
            state.record_cooldown(Surface::Qwen, None, &fp, until);
            Some(match cached.last_good {
                Some(prev) => apply_source_identity(
                    with_cached_status(prev, "cached", &now_iso, &message),
                    source,
                ),
                None => qwen_error_row(source, platform, "error", &message, &now_iso),
            })
        }
        Err(QwenError::Unavailable(message)) => Some(match cached.last_good {
            Some(prev) => apply_source_identity(
                with_cached_status(prev, "cached", &now_iso, &message),
                source,
            ),
            None => qwen_error_row(source, platform, "unavailable", &message, &now_iso),
        }),
        Err(QwenError::ProviderError(message)) => Some(match cached.last_good {
            Some(prev) => apply_source_identity(
                with_cached_status(
                    prev,
                    "cached",
                    &now_iso,
                    "Showing the last cached Qwen reading; live check failed.",
                ),
                source,
            ),
            None => qwen_error_row(source, platform, "error", &message, &now_iso),
        }),
    }
}

fn qwen_error_row(
    source: &Source,
    platform: &str,
    status: &str,
    message: &str,
    fetched_at: &str,
) -> Value {
    json!({
        "id": source.id,
        "provider": "qwen",
        "providerLabel": "Qwen Token Plan",
        "label": source.label.as_deref().unwrap_or("Qwen Token Plan"),
        "email": null,
        "plan": null,
        "platform": platform,
        "source": "Pasted Qwen console session",
        "status": status,
        "message": aac_core::scrub(message),
        "fetchedAt": fetched_at,
        "sampledAt": null,
        "isActive": false,
        "windows": [],
        "capabilities": rows::capabilities(),
    })
}

#[cfg(test)]
async fn collect_wallet_window(
    root: &Path,
    state: &WebSessionState,
    source: &Source,
    now_ms: i64,
    asking: Asking,
) -> Option<Value> {
    collect_wallet(root, state, source, now_ms, asking)
        .await
        .flatten()
}

async fn collect_wallet(
    root: &Path,
    state: &WebSessionState,
    source: &Source,
    now_ms: i64,
    asking: Asking,
) -> Option<Option<Value>> {
    let account = source.id.as_str();
    let root_buf = root.to_path_buf();
    let account_buf = account.to_owned();
    let stored = match tokio::task::spawn_blocking(move || {
        web_session::load_for_account(&root_buf, Surface::OpencodeWallet, &account_buf)
    })
    .await
    {
        Ok(Ok(Some(stored))) => stored,
        _ => return None,
    };
    Some(read_wallet(stored, state, account, now_ms, asking).await)
}

pub(super) fn attach_wallet(row: &mut Value, wallet: Option<Option<Value>>) {
    let Some(window) = wallet else {
        return;
    };
    if row["capabilities"].is_null() {
        row["capabilities"] = json!({});
    }
    if let Some(capabilities) = row["capabilities"].as_object_mut() {
        capabilities.insert("openCodeWalletSession".into(), json!(true));
    }
    let Some(window) = window else {
        return;
    };
    let credit = window["remaining"].as_f64();
    if !credit.is_some_and(|credit| credit > 0.0) {
        return;
    }
    if let Some(windows) = row["windows"].as_array_mut() {
        windows.push(window);
    }
}

async fn read_wallet(
    stored: web_session::StoredSession,
    state: &WebSessionState,
    account: &str,
    now_ms: i64,
    asking: Asking,
) -> Option<Value> {
    let workspace = stored.meta.workspace_id.clone();
    let Some(workspace) = workspace else {
        tracing::warn!(
            account,
            "OpenCode wallet session names no workspace; showing no wallet line",
        );
        return None;
    };
    let cookies = stored.secret.cookies()?.to_vec();
    let fp = session_binding(&stored);
    let cached = state.snapshot(Surface::OpencodeWallet, Some(account), &fp);

    if asking == Asking::Nobody {
        return cached
            .last_good
            .and_then(|window| wallet_window(window, true));
    }

    let missing = |reason: &str| -> Option<Value> {
        state.record_refusal(Surface::OpencodeWallet, Some(account), &fp);
        tracing::warn!(account, reason);
        None
    };
    let failed = |reason: &str| -> Option<Value> {
        cached
            .last_good
            .as_ref()
            .and_then(|window| wallet_window(window.clone(), true))
            .or_else(|| {
                tracing::warn!(account, reason);
                Some(unavailable_wallet_window())
            })
    };

    if asking != Asking::Forced && now_ms < cached.cooldown_until_ms {
        return failed("OpenCode console rate limited the wallet check");
    }

    let Some(transport) = build_transport(state) else {
        return failed("OpenCode console wallet check has no HTTP client");
    };

    match opencode::collect(&transport, &cookies, Some(&workspace), now_ms).await {
        Ok(reading) => {
            let Some(window) = reading
                .windows
                .iter()
                .find(|w| w["key"] == "zen-balance")
                .cloned()
            else {
                return missing("OpenCode console reading carries no wallet balance");
            };
            let mut stored_window = window;
            stored_window["label"] = json!("Wallet");
            stored_window["sampledAt"] = json!(reading.sampled_at);
            state.record_ok(
                Surface::OpencodeWallet,
                Some(account),
                &fp,
                now_ms,
                stored_window.clone(),
            );
            wallet_window(stored_window, false)
        }
        Err(OpenCodeError::NeedsSignIn) => {
            state.record_refusal(Surface::OpencodeWallet, Some(account), &fp);
            failed("The pasted OpenCode console session has expired; paste a fresh one")
        }
        Err(OpenCodeError::RateLimited {
            retry_after_seconds,
        }) => {
            let secs = retry_after_seconds.unwrap_or(60.0).clamp(30.0, 86_400.0);
            state.record_cooldown(
                Surface::OpencodeWallet,
                Some(account),
                &fp,
                now_ms.saturating_add((secs * 1000.0) as i64),
            );
            failed("OpenCode console rate limited the wallet check")
        }
        Err(OpenCodeError::WorkspaceMismatch | OpenCodeError::ChooseWorkspace(_)) => missing(
            "The saved OpenCode workspace no longer matches this account; showing no wallet line",
        ),
        Err(OpenCodeError::WalletNotPrepaid) => {
            missing("The saved OpenCode workspace is not a prepaid Zen wallet")
        }
        Err(
            OpenCodeError::InvalidResponse
            | OpenCodeError::ProviderError
            | OpenCodeError::NetworkError,
        ) => failed("The OpenCode console wallet could not be read"),
    }
}

fn unavailable_wallet_window() -> Value {
    json!({
        "key": "zen-balance",
        "label": "Wallet",
        "kind": "balance",
        "unit": "USD",
        "usedPercent": null,
        "remainingPercent": null,
        "resetAt": null,
        "windowMinutes": null,
        "used": null,
        "limit": null,
        "remaining": null,
        "status": "unavailable",
    })
}

fn wallet_window(window: Value, stale: bool) -> Option<Value> {
    let mut window = window;
    if stale {
        window["status"] = json!("cached");
    }
    rows::windows(&json!([window]), 1).pop()
}

async fn collect_muse(
    root: &Path,
    home: Option<&Path>,
    state: &WebSessionState,
    source: &Source,
    now_ms: i64,
    asking: Asking,
) -> Option<Value> {
    let now_iso = iso_seconds(now_ms);
    let platform = host_platform();
    let root_buf = root.to_path_buf();
    let stored = match tokio::task::spawn_blocking(move || {
        web_session::load(&root_buf, Surface::Muse)
    })
    .await
    {
        Ok(Ok(Some(stored))) => stored,
        _ => {
            return Some(muse_error_row(
                source,
                None,
                None,
                platform,
                "needs_sign_in",
                "Paste a Muse Code portal session to refresh usage.",
                &now_iso,
            ));
        }
    };
    let cookies = stored.secret.cookies()?.to_vec();
    let fp = session_binding(&stored);
    let cached = state.snapshot(Surface::Muse, None, &fp);

    if asking == Asking::Nobody {
        return Some(match cached.last_good {
            Some(prev) => apply_source_identity(
                with_cached_status(prev, "cached", &now_iso, reading::STILL_READING),
                source,
            ),
            None => muse_error_row(
                source,
                stored.meta.email.as_deref(),
                stored.meta.plan.as_deref(),
                platform,
                "unavailable",
                "Muse Code usage has not been read yet.",
                &now_iso,
            ),
        });
    }

    if asking != Asking::Forced && now_ms < cached.cooldown_until_ms {
        return Some(match cached.last_good {
            Some(prev) => apply_source_identity(
                with_cached_status(
                    prev,
                    "cached",
                    &now_iso,
                    "Muse Code rate limited the check; showing the last cached reading.",
                ),
                source,
            ),
            None => muse_error_row(
                source,
                stored.meta.email.as_deref(),
                stored.meta.plan.as_deref(),
                platform,
                "error",
                "Muse Code rate limited the check; try again later.",
                &now_iso,
            ),
        });
    }

    let refresh_budget_ms = (muse::REFRESH_SECONDS as i64).saturating_mul(1000);
    if asking != Asking::Forced
        && let Some(prev) = cached.last_good.as_ref()
        && now_ms.saturating_sub(cached.checked_at_ms) < refresh_budget_ms
    {
        return Some(apply_source_identity(prev.clone(), source));
    }

    let Some(transport) = build_transport(state) else {
        return Some(match cached.last_good {
            Some(prev) => apply_source_identity(
                with_cached_status(
                    prev,
                    "cached",
                    &now_iso,
                    "HTTP client unavailable; showing the last cached Muse reading.",
                ),
                source,
            ),
            None => muse_error_row(
                source,
                stored.meta.email.as_deref(),
                stored.meta.plan.as_deref(),
                platform,
                "error",
                "HTTP client unavailable for Muse Code check.",
                &now_iso,
            ),
        });
    };

    let local_email = if stored.meta.email.is_none() {
        home.and_then(muse::read_local_cli_email)
    } else {
        None
    };
    let expected_email = stored.meta.email.as_deref().or(local_email.as_deref());
    let binding = MuseBinding {
        expected_email,
        expected_plan: stored.meta.plan.as_deref(),
        requested_team: stored.meta.team_id.as_deref(),
        bound_team: stored.meta.team_id.as_deref(),
        bound_user_hash: stored.meta.user_hash.as_deref(),
    };

    match muse::collect(&transport, &cookies, &binding, now_ms).await {
        Ok(reading) => {
            let mut row = muse::to_account_row(&reading, platform);
            row = apply_source_identity(row, source);
            state.record_ok(Surface::Muse, None, &fp, now_ms, row.clone());
            Some(row)
        }
        Err(MuseError::NeedsSignIn) => {
            state.record_refusal(Surface::Muse, None, &fp);
            let msg = "The pasted Muse Code portal session has expired. Paste a fresh session.";
            Some(match cached.last_good {
                Some(prev) => apply_source_identity(
                    with_cached_status(prev, "needs_sign_in", &now_iso, msg),
                    source,
                ),
                None => muse_error_row(
                    source,
                    expected_email,
                    stored.meta.plan.as_deref(),
                    platform,
                    "needs_sign_in",
                    msg,
                    &now_iso,
                ),
            })
        }
        Err(
            MuseError::AccountMismatch
            | MuseError::PlanMismatch
            | MuseError::TeamMismatch
            | MuseError::ChooseTeam(_)
            | MuseError::IdentityUnavailable,
        ) => {
            state.record_refusal(Surface::Muse, None, &fp);
            let msg = "The pasted Muse Code session no longer matches the bound account or team. Paste a fresh session.";
            Some(match cached.last_good {
                Some(prev) => apply_source_identity(
                    with_cached_status(prev, "needs_sign_in", &now_iso, msg),
                    source,
                ),
                None => muse_error_row(
                    source,
                    expected_email,
                    stored.meta.plan.as_deref(),
                    platform,
                    "needs_sign_in",
                    msg,
                    &now_iso,
                ),
            })
        }
        Err(MuseError::RateLimited {
            retry_after_seconds,
        }) => {
            state.record_cooldown(
                Surface::Muse,
                None,
                &fp,
                now_ms.saturating_add((retry_after_seconds * 1000.0) as i64),
            );
            let msg = "Muse Code rate limited the check; showing the last cached reading.";
            Some(match cached.last_good {
                Some(prev) => {
                    apply_source_identity(with_cached_status(prev, "cached", &now_iso, msg), source)
                }
                None => muse_error_row(
                    source,
                    expected_email,
                    stored.meta.plan.as_deref(),
                    platform,
                    "error",
                    "Muse Code rate limited the check; try again later.",
                    &now_iso,
                ),
            })
        }
        Err(MuseError::InvalidResponse | MuseError::ProviderError | MuseError::NetworkError) => {
            Some(match cached.last_good {
                Some(prev) => apply_source_identity(
                    with_cached_status(
                        prev,
                        "cached",
                        &now_iso,
                        "Showing the last cached Muse Code reading; live check failed.",
                    ),
                    source,
                ),
                None => muse_error_row(
                    source,
                    expected_email,
                    stored.meta.plan.as_deref(),
                    platform,
                    "error",
                    "Muse Code portal quota could not be read.",
                    &now_iso,
                ),
            })
        }
    }
}

fn muse_error_row(
    source: &Source,
    email: Option<&str>,
    plan: Option<&str>,
    platform: &str,
    status: &str,
    message: &str,
    fetched_at: &str,
) -> Value {
    json!({
        "id": source.id,
        "provider": "muse",
        "providerLabel": "Muse Code",
        "label": source.label.as_deref().unwrap_or("Muse Code"),
        "email": email,
        "plan": plan,
        "platform": platform,
        "source": "Pasted Muse Code portal session",
        "status": status,
        "message": aac_core::scrub(message),
        "fetchedAt": fetched_at,
        "sampledAt": null,
        "isActive": false,
        "windows": [],
        "capabilities": rows::capabilities(),
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::account_usage::sources::Credential;
    use aac_files::web_session::{PasteOptions, parse_pasted, save_as_agent};
    use axum::{Router, extract::Request, routing::any};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    fn dummy_source(provider: &str) -> Source {
        Source {
            id: format!("{provider}:usage"),
            provider: provider.to_owned(),
            platform: "ubuntu".to_owned(),
            ssh_host: None,
            label: None,
            email: None,
            credential: Credential::Discover,
            created_at: None,
            created_by: None,
            discovered_key: None,
        }
    }

    async fn spawn_fixture(
        handler: impl Fn(String, usize) -> (u16, Vec<(&'static str, &'static str)>, String)
        + Send
        + Sync
        + 'static,
    ) -> (String, tokio::task::JoinHandle<()>) {
        let count = Arc::new(AtomicUsize::new(0));
        let handler = Arc::new(handler);
        let app = Router::new().fallback(any(move |req: Request| {
            let count = count.clone();
            let handler = handler.clone();
            async move {
                let url = req
                    .headers()
                    .get("x-aac-fixture-url")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_owned();
                let n = count.fetch_add(1, Ordering::SeqCst);
                let (status, hdrs, body) = handler(url, n);
                let mut builder = axum::http::Response::builder().status(status);
                for (k, v) in hdrs {
                    builder = builder.header(k, v);
                }
                builder.body(axum::body::Body::from(body)).unwrap()
            }
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{addr}"), task)
    }

    #[tokio::test]
    async fn qwen_pasted_session_collects_caches_on_429_and_retains_windows_on_expiry() {
        let dir = tempfile::tempdir().unwrap();
        let parsed = parse_pasted(
            Surface::Qwen,
            "login_aliyunid_ticket=fixture-ok; login_aliyunid_csrf=csrf%2B1",
            &PasteOptions {
                region: Some("intl".into()),
                ..Default::default()
            },
            "2026-11-26T12:00:00Z",
        )
        .unwrap();
        save_as_agent(dir.path(), Surface::Qwen, &parsed).unwrap();

        let mode = Arc::new(AtomicUsize::new(0));
        let mode_clone = mode.clone();
        let (endpoint, server) = spawn_fixture(move |url, _| {
            let m = mode_clone.load(Ordering::SeqCst);
            if m == 1 {
                return (429, vec![("retry-after", "120")], String::new());
            }
            if m == 2 {
                return (401, vec![], String::new());
            }
            if url.contains("info.json") {
                return (
                    200,
                    vec![("content-type", "application/json")],
                    r#"{"data":{"secToken":"sec-tok"}}"#.into(),
                );
            }
            if url.contains("usage") {
                return (
                    200,
                    vec![("content-type", "application/json")],
                    r#"{"Data":{"per5HourPercentage":0.42,"per5HourResetTime":1795651200}}"#.into(),
                );
            }
            (200, vec![("content-type", "application/json")], "{}".into())
        })
        .await;

        let state = WebSessionState::default();
        state.set_endpoint(Some(endpoint));
        let source = dummy_source("qwen");
        let t0 = 1_795_608_000_000_i64;

        let ok = collect_qwen(dir.path(), &state, &source, t0, Asking::Due)
            .await
            .unwrap();
        assert_eq!(ok["status"], "ok");
        assert_eq!(ok["windows"][0]["usedPercent"], 42.0);
        assert_eq!(ok["source"], "Pasted Qwen console session");

        mode.store(1, Ordering::SeqCst);
        let limited = collect_qwen(dir.path(), &state, &source, t0 + 10_000, Asking::Forced)
            .await
            .unwrap();
        assert_eq!(limited["status"], "cached");
        assert_eq!(limited["windows"][0]["usedPercent"], 42.0);

        mode.store(2, Ordering::SeqCst);
        let expired = collect_qwen(dir.path(), &state, &source, t0 + 200_000, Asking::Forced)
            .await
            .unwrap();
        assert_eq!(expired["status"], "needs_sign_in");
        assert_eq!(expired["windows"][0]["usedPercent"], 42.0);
        assert!(expired["sampledAt"].is_string());

        server.abort();
    }

    #[tokio::test]
    async fn opencode_wallet_window_is_per_account_and_retains_balance_on_expiry() {
        let dir = tempfile::tempdir().unwrap();
        let save_session = |dir: &Path, cookie: &str, account: &str| -> String {
            let mut parsed = parse_pasted(
                Surface::OpencodeWallet,
                cookie,
                &PasteOptions {
                    workspace_id: Some("wrk_fixture123".into()),
                    ..Default::default()
                },
                "2026-11-26T12:00:00Z",
            )
            .unwrap();
            parsed.meta.workspace_id = Some("wrk_fixture123".into());
            parsed.meta.account_id = Some(account.to_owned());
            save_as_agent(dir, Surface::OpencodeWallet, &parsed).unwrap();
            account.to_owned()
        };
        let account_a = save_session(dir.path(), "auth=fixture-auth-a", "opencode-go:usage");
        let source_a = |id: &str| Source {
            id: id.to_owned(),
            provider: "opencode-go".to_owned(),
            platform: "ubuntu".to_owned(),
            ssh_host: None,
            label: None,
            email: None,
            credential: Credential::Discover,
            created_at: None,
            created_by: None,
            discovered_key: None,
        };

        let mode = Arc::new(AtomicUsize::new(0));
        let mode_clone = mode.clone();
        let (endpoint, server) = spawn_fixture(move |url, _| {
            let m = mode_clone.load(Ordering::SeqCst);
            if m == 4 {
                return (401, vec![], String::new());
            }
            if url.ends_with("/orgs") {
                let orgs = if m == 3 {
                    r#"[{"id":"wrk_zzzz999","name":"Other"}]"#
                } else {
                    r#"[{"id":"wrk_fixture123","name":"Main"}]"#
                };
                return (200, vec![("content-type", "application/json")], orgs.into());
            }
            if url.ends_with("/billing/status") {
                let balance = match m {
                    1 => "325000000",
                    2 => "0",
                    _ => "1250000000",
                };
                let body = format!(
                    r#"{{"mode":"pay-as-you-go","billingMode":"prepaid","balanceMicroCents":"{balance}"}}"#
                );
                return (200, vec![("content-type", "application/json")], body);
            }
            (200, vec![("content-type", "application/json")], "{}".into())
        })
        .await;

        let state = WebSessionState::default();
        state.set_endpoint(Some(endpoint));
        let t0 = 1_795_608_000_000_i64;

        assert!(
            collect_wallet_window(
                dir.path(),
                &state,
                &source_a("opencode-go:acct:52f3251b"),
                t0,
                Asking::Due
            )
            .await
            .is_none()
        );

        let window =
            collect_wallet_window(dir.path(), &state, &source_a(&account_a), t0, Asking::Due)
                .await
                .unwrap();
        assert_eq!(window["key"], "zen-balance");
        assert_eq!(window["label"], "Wallet");
        assert_eq!(window["kind"], "balance");
        assert_eq!(window["remaining"], 12.5);
        assert_eq!(window["unit"], "USD");

        let account_b = save_session(
            dir.path(),
            "auth=fixture-auth-b",
            "opencode-go:acct:52f3251b",
        );
        mode.store(1, Ordering::SeqCst);
        let window_b =
            collect_wallet_window(dir.path(), &state, &source_a(&account_b), t0, Asking::Due)
                .await
                .unwrap();
        assert_eq!(window_b["remaining"], 3.25);

        mode.store(2, Ordering::SeqCst);
        let zero = collect_wallet_window(
            dir.path(),
            &state,
            &source_a(&account_a),
            t0 + 30_000,
            Asking::Forced,
        )
        .await
        .unwrap();
        assert_eq!(zero["remaining"], 0.0);
        let mut zero_row = json!({"windows":[],"capabilities":{}});
        attach_wallet(&mut zero_row, Some(Some(zero.clone())));
        assert_eq!(
            zero_row["windows"],
            json!([]),
            "an empty wallet draws no line"
        );
        assert_eq!(zero_row["capabilities"]["openCodeWalletSession"], true);
        let mut paid_row = json!({"windows":[],"capabilities":{}});
        attach_wallet(&mut paid_row, Some(Some(window.clone())));
        assert_eq!(paid_row["windows"].as_array().unwrap().len(), 1);
        assert_eq!(paid_row["windows"][0]["remaining"], 12.5);

        mode.store(3, Ordering::SeqCst);
        assert!(
            collect_wallet_window(
                dir.path(),
                &state,
                &source_a(&account_a),
                t0 + 60_000,
                Asking::Forced
            )
            .await
            .is_none()
        );
        let wallet = collect_wallet(
            dir.path(),
            &state,
            &source_a(&account_a),
            t0 + 60_000,
            Asking::Forced,
        )
        .await;
        assert_eq!(wallet, Some(None));
        let mut row = json!({"windows":[],"capabilities":{"codexProfile":null}});
        attach_wallet(&mut row, wallet);
        assert_eq!(row["capabilities"]["openCodeWalletSession"], true);
        assert_eq!(row["windows"], json!([]));
        let none = collect_wallet(
            dir.path(),
            &state,
            &source_a("opencode-go:acct:0000aaaa"),
            t0 + 60_000,
            Asking::Forced,
        )
        .await;
        assert_eq!(none, None);
        let mut bare = json!({"windows":[],"capabilities":{"codexProfile":null}});
        attach_wallet(&mut bare, none);
        assert_eq!(
            bare,
            json!({"windows":[],"capabilities":{"codexProfile":null}})
        );

        mode.store(0, Ordering::SeqCst);
        let fresh = collect_wallet_window(
            dir.path(),
            &state,
            &source_a(&account_a),
            t0 + 120_000,
            Asking::Forced,
        )
        .await
        .unwrap();
        assert_eq!(fresh["remaining"], 12.5);
        mode.store(4, Ordering::SeqCst);
        let stale = collect_wallet_window(
            dir.path(),
            &state,
            &source_a(&account_a),
            t0 + 180_000,
            Asking::Forced,
        )
        .await
        .unwrap();
        assert_eq!(stale["status"], "cached");
        assert_eq!(stale["remaining"], 12.5);
        assert!(stale["sampledAt"].is_string());

        server.abort();
    }

    #[tokio::test]
    async fn opencode_wallet_failed_read_without_cache_draws_no_line_but_keeps_the_session() {
        let dir = tempfile::tempdir().unwrap();
        let mut parsed = parse_pasted(
            Surface::OpencodeWallet,
            "auth=fixture-auth-fail",
            &PasteOptions {
                workspace_id: Some("wrk_fixture123".into()),
                ..Default::default()
            },
            "2026-11-26T12:00:00Z",
        )
        .unwrap();
        parsed.meta.workspace_id = Some("wrk_fixture123".into());
        parsed.meta.account_id = Some("opencode-go:usage:cdae4b3e".to_owned());
        save_as_agent(dir.path(), Surface::OpencodeWallet, &parsed).unwrap();
        let source = Source {
            id: "opencode-go:usage:cdae4b3e".to_owned(),
            provider: "opencode-go".to_owned(),
            platform: "ubuntu".to_owned(),
            ssh_host: None,
            label: None,
            email: None,
            credential: Credential::Discover,
            created_at: None,
            created_by: None,
            discovered_key: None,
        };

        let mode = Arc::new(AtomicUsize::new(0));
        let mode_clone = mode.clone();
        let (endpoint, server) =
            spawn_fixture(move |url, _| match mode_clone.load(Ordering::SeqCst) {
                0 => (500, vec![], String::new()),
                1 => (401, vec![], String::new()),
                2 => (429, vec![("retry-after", "120")], String::new()),
                _ if url.ends_with("/orgs") => (
                    200,
                    vec![("content-type", "application/json")],
                    r#"[{"id":"wrk_zzzz999","name":"Other"}]"#.into(),
                ),
                _ => (200, vec![("content-type", "application/json")], "{}".into()),
            })
            .await;
        let t0 = 1_795_608_000_000_i64;
        for (m, label) in [(0, "provider error"), (1, "expired"), (2, "rate limited")] {
            let state = WebSessionState::default();
            state.set_endpoint(Some(endpoint.clone()));
            mode.store(m, Ordering::SeqCst);
            let window = collect_wallet_window(dir.path(), &state, &source, t0, Asking::Forced)
                .await
                .unwrap_or_else(|| panic!("{label}: the card keeps a Wallet line"));
            assert_eq!(window["key"], "zen-balance", "{label}");
            assert_eq!(window["label"], "Wallet", "{label}");
            assert_eq!(window["kind"], "balance", "{label}");
            assert_eq!(window["status"], "unavailable", "{label}");
            assert!(
                window["remaining"].is_null(),
                "{label}: never an invented $0"
            );
            assert!(
                crate::account_usage::contract::analytics_window(&window).is_some(),
                "{label}: the window passes the reading contract"
            );
            let mut row = json!({"windows":[],"capabilities":{}});
            attach_wallet(&mut row, Some(Some(window.clone())));
            assert_eq!(
                row["windows"],
                json!([]),
                "{label}: an unavailable wallet draws no line"
            );
            assert_eq!(row["capabilities"]["openCodeWalletSession"], true);
        }

        let state = WebSessionState::default();
        state.set_endpoint(Some(endpoint));
        mode.store(3, Ordering::SeqCst);
        assert!(
            collect_wallet_window(dir.path(), &state, &source, t0, Asking::Forced)
                .await
                .is_none()
        );
        server.abort();
    }

    #[tokio::test]
    async fn muse_pasted_session_respects_300s_budget_and_retains_windows_on_expiry() {
        let dir = tempfile::tempdir().unwrap();
        let mut parsed = parse_pasted(
            Surface::Muse,
            "llama_dev_sess=fixture-sess-val",
            &PasteOptions::default(),
            "2026-11-26T12:00:00Z",
        )
        .unwrap();
        parsed.meta.email = Some("dev@example.test".into());
        parsed.meta.plan = Some("Pro".into());
        parsed.meta.team_id = Some("42".into());
        parsed.meta.user_hash = Some(aac_core::sha256_hex("muse-user:1001"));
        save_as_agent(dir.path(), Surface::Muse, &parsed).unwrap();

        let hits = Arc::new(AtomicUsize::new(0));
        let hits_clone = hits.clone();
        let mode = Arc::new(AtomicUsize::new(0));
        let mode_clone = mode.clone();
        let (endpoint, server) = spawn_fixture(move |url, _| {
            hits_clone.fetch_add(1, Ordering::SeqCst);
            if mode_clone.load(Ordering::SeqCst) == 1 {
                return (401, vec![], String::new());
            }
            if url.ends_with("/auth/me") {
                return (
                    200,
                    vec![("content-type", "application/json")],
                    r#"{"email":"dev@example.test","userId":"1001"}"#.into(),
                );
            }
            if url.ends_with("/portal/teams") {
                return (
                    200,
                    vec![("content-type", "application/json")],
                    r#"{"teams":[{"team_id":"42","team_name":"Main"}]}"#.into(),
                );
            }
            (
                200,
                vec![("content-type", "application/json")],
                r#"{"subscription_quota":{"tier":"Pro","as_of":1795607990,"window_weighted_used":25,"window_weighted_limit":100,"window_duration_secs":18000,"weekly_weighted_used":10,"weekly_weighted_limit":200}}"#.into(),
            )
        })
        .await;

        let state = WebSessionState::default();
        state.set_endpoint(Some(endpoint));
        let source = dummy_source("muse");
        let t0 = 1_795_608_000_000_i64;

        let ok = collect_muse(dir.path(), None, &state, &source, t0, Asking::Due)
            .await
            .unwrap();
        assert_eq!(ok["status"], "ok");
        assert_eq!(ok["windows"][0]["usedPercent"], 25.0);
        assert_eq!(hits.load(Ordering::SeqCst), 3);

        let budgeted = collect_muse(dir.path(), None, &state, &source, t0 + 120_000, Asking::Due)
            .await
            .unwrap();
        assert_eq!(budgeted["status"], "ok");
        assert_eq!(hits.load(Ordering::SeqCst), 3);

        mode.store(1, Ordering::SeqCst);
        let expired = collect_muse(
            dir.path(),
            None,
            &state,
            &source,
            t0 + 130_000,
            Asking::Forced,
        )
        .await
        .unwrap();
        assert_eq!(expired["status"], "needs_sign_in");
        assert_eq!(expired["windows"][0]["usedPercent"], 25.0);

        server.abort();
    }

    #[tokio::test]
    async fn retired_bridge_surfaces_require_pasted_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let state = WebSessionState::default();
        let now = 1_795_608_000_000_i64;

        let qwen = collect_qwen(dir.path(), &state, &dummy_source("qwen"), now, Asking::Due)
            .await
            .expect("Qwen must not fall back to the retired bridge");
        assert_eq!(qwen["status"], "needs_sign_in");
        assert_eq!(qwen["windows"], json!([]));

        assert!(
            collect_wallet_window(
                dir.path(),
                &state,
                &dummy_source("opencode-go"),
                now,
                Asking::Due
            )
            .await
            .is_none()
        );

        let muse = collect_muse(
            dir.path(),
            None,
            &state,
            &dummy_source("muse"),
            now,
            Asking::Due,
        )
        .await
        .expect("Muse must not fall back to the retired bridge");
        assert_eq!(muse["status"], "needs_sign_in");
        assert_eq!(muse["windows"], json!([]));
    }

    const START: i64 = 1_795_608_000_000;

    fn started(root: &Path, endpoint: &str) -> Producer {
        let producer = Producer::new(root.to_path_buf(), super::super::tests::collection_owners())
            .with_home(None);
        producer
            .web_sessions
            .set_endpoint(Some(endpoint.to_owned()));
        producer
    }

    async fn read(producer: &Producer, surface: Surface, now: i64) -> Option<Value> {
        match surface {
            Surface::Qwen => {
                producer
                    .qwen_session(&dummy_source("qwen"), now, true)
                    .await
            }
            Surface::Muse => {
                producer
                    .muse_session(&dummy_source("muse"), now, true)
                    .await
            }
            Surface::OpencodeWallet => producer
                .wallet_session(&dummy_source("opencode-go"), now, true)
                .await
                .flatten(),
        }
    }

    fn paste(root: &Path, surface: Surface, person: &str) {
        let (cookie, region, workspace_id) = match surface {
            Surface::Qwen => (
                format!("login_aliyunid_ticket={person}; login_aliyunid_csrf=csrf%2B1"),
                Some("intl".to_owned()),
                None,
            ),
            Surface::Muse => (format!("llama_dev_sess={person}"), None, None),
            Surface::OpencodeWallet => (
                format!("auth={person}"),
                None,
                Some("wrk_fixture123".to_owned()),
            ),
        };
        let mut parsed = parse_pasted(
            surface,
            &cookie,
            &PasteOptions {
                region,
                workspace_id: workspace_id.clone(),
                ..Default::default()
            },
            "2026-11-26T12:00:00Z",
        )
        .unwrap();
        match surface {
            Surface::Qwen => {}
            Surface::Muse => {
                parsed.meta.email = Some("dev@example.test".into());
                parsed.meta.plan = Some("Pro".into());
                parsed.meta.team_id = Some("42".into());
                parsed.meta.user_hash = Some(aac_core::sha256_hex("muse-user:1001"));
            }
            Surface::OpencodeWallet => {
                parsed.meta.workspace_id = workspace_id;
                parsed.meta.account_id = Some("opencode-go:usage".to_owned());
            }
        }
        save_as_agent(root, surface, &parsed).unwrap();
    }

    fn measured(surface: Surface, shown: &Value) -> Option<f64> {
        match surface {
            Surface::OpencodeWallet => shown["remaining"].as_f64(),
            Surface::Qwen | Surface::Muse => shown["windows"][0]["usedPercent"].as_f64(),
        }
    }

    #[tokio::test]
    async fn a_pasted_sessions_last_reading_survives_a_dashboard_restart() {
        const WORKING: usize = 200;
        let provider = Arc::new(AtomicUsize::new(WORKING));
        let hits = Arc::new(AtomicUsize::new(0));
        let (answer, counted) = (provider.clone(), hits.clone());
        let (endpoint, server) = spawn_fixture(move |url, _| {
            counted.fetch_add(1, Ordering::SeqCst);
            let status = answer.load(Ordering::SeqCst);
            if status != WORKING {
                return (status as u16, vec![], String::new());
            }
            let body = if url.contains("info.json") {
                r#"{"data":{"secToken":"sec-tok"}}"#
            } else if url.ends_with("/auth/me") {
                r#"{"email":"dev@example.test","userId":"1001"}"#
            } else if url.ends_with("/portal/teams") {
                r#"{"teams":[{"team_id":"42","team_name":"Main"}]}"#
            } else if url.ends_with("/orgs") {
                r#"[{"id":"wrk_fixture123","name":"Main"}]"#
            } else if url.ends_with("/billing/status") {
                r#"{"mode":"pay-as-you-go","billingMode":"prepaid","balanceMicroCents":"1250000000"}"#
            } else if !url.contains("meta.ai") {
                r#"{"Data":{"per5HourPercentage":0.42,"per5HourResetTime":1795651200}}"#
            } else {
                r#"{"subscription_quota":{"tier":"Pro","as_of":1795607990,"window_weighted_used":25,"window_weighted_limit":100,"window_duration_secs":18000,"weekly_weighted_used":10,"weekly_weighted_limit":200}}"#
            };
            (
                200,
                vec![("content-type", "application/json")],
                body.to_owned(),
            )
        })
        .await;

        for (surface, value, sampled) in [
            (Surface::Qwen, 42.0, START),
            (Surface::Muse, 25.0, 1_795_607_990_000),
            (Surface::OpencodeWallet, 12.5, START),
        ] {
            let name = surface.as_str();
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            paste(root, surface, "fixture-first");

            let unread = read(&started(root, &endpoint).saved_view(), surface, START).await;
            assert!(
                unread
                    .as_ref()
                    .is_none_or(|row| row["status"] == "unavailable"
                        && row["sampledAt"].is_null()
                        && row["windows"] == json!([])),
                "{name}: nothing is invented: {unread:?}"
            );
            assert_eq!(hits.load(Ordering::SeqCst), 0, "{name}");

            let live = read(&started(root, &endpoint), surface, START)
                .await
                .unwrap();
            assert_eq!(measured(surface, &live), Some(value), "{name}: {live}");

            provider.store(503, Ordering::SeqCst);
            let later = START + 3_600_000;
            hits.store(0, Ordering::SeqCst);
            let saved = read(&started(root, &endpoint).saved_view(), surface, later)
                .await
                .unwrap_or_else(|| panic!("{name}: the saved reading is shown"));
            assert_eq!(saved["status"], "cached", "{name}: {saved}");
            assert_eq!(measured(surface, &saved), Some(value), "{name}: {saved}");
            assert_eq!(
                reading::moment(&saved["sampledAt"]),
                Some(sampled),
                "{name}: {saved}"
            );
            assert_eq!(hits.load(Ordering::SeqCst), 0, "{name}: nobody is asked");

            let failing = read(&started(root, &endpoint), surface, later)
                .await
                .unwrap_or_else(|| panic!("{name}: a failed read keeps the saved reading"));
            assert_eq!(failing["status"], "cached", "{name}: {failing}");
            assert_eq!(
                measured(surface, &failing),
                Some(value),
                "{name}: {failing}"
            );
            assert_eq!(
                reading::moment(&failing["sampledAt"]),
                Some(sampled),
                "{name}: {failing}"
            );
            assert!(hits.load(Ordering::SeqCst) > 0, "{name}: it is asked again");

            paste(root, surface, "fixture-second");
            let other = read(&started(root, &endpoint).saved_view(), surface, later).await;
            assert!(
                other
                    .as_ref()
                    .is_none_or(|row| measured(surface, row).is_none()),
                "{name}: another session's reading is never shown: {other:?}"
            );

            paste(root, surface, "fixture-first");
            provider.store(401, Ordering::SeqCst);
            read(&started(root, &endpoint), surface, later).await;
            let refused = read(&started(root, &endpoint).saved_view(), surface, later).await;
            assert!(
                refused
                    .as_ref()
                    .is_none_or(|row| measured(surface, row).is_none()),
                "{name}: a refused session's reading never comes back: {refused:?}"
            );
            provider.store(WORKING, Ordering::SeqCst);
            hits.store(0, Ordering::SeqCst);
        }
        server.abort();
    }
}
