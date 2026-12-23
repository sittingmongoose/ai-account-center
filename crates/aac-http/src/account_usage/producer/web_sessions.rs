use super::{
    Asking, Producer,
    observations::{Asked, Ending, Login},
    reading,
};
use crate::account_usage::{rows, sources::Source};
use aac_agent::web_session::{
    ReqwestTransport, host_platform, iso_seconds,
    muse::{self, MuseBinding, MuseError},
    opencode::{self, OpenCodeError},
    qwen::{self, QwenError},
};
use aac_files::web_session::{self, Surface};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Mutex, time::Duration};

#[derive(Clone, Default)]
struct SurfaceCache {
    fingerprint: String,
    checked_at_ms: i64,
    cooldown_until_ms: i64,
    refused: Option<Value>,
}

struct Known {
    last_good: Option<Value>,
    refused: Option<Value>,
    checked_at_ms: i64,
    cooldown_until_ms: i64,
}

impl Known {
    fn after_a_failed_read(
        &self,
        source: &Source,
        now_iso: &str,
        message: &str,
        unread: impl FnOnce() -> Value,
    ) -> Value {
        match (&self.last_good, &self.refused) {
            (Some(good), _) => apply_source_identity(
                with_status(good.clone(), "cached", now_iso, message),
                source,
            ),
            (None, Some(refused)) => apply_source_identity(refused.clone(), source),
            (None, None) => unread(),
        }
    }

    fn refused(
        &self,
        source: &Source,
        now_iso: &str,
        message: &str,
        unread: impl FnOnce() -> Value,
    ) -> Value {
        match self.last_good.as_ref().or(self.refused.as_ref()) {
            Some(last) => apply_source_identity(
                with_status(last.clone(), "needs_sign_in", now_iso, message),
                source,
            ),
            None => unread(),
        }
    }
}

const MAX_SESSIONS: usize = 64;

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

fn reading_identity(binding: &str) -> Value {
    json!({"kind": READING_KIND, "key": binding})
}

impl Producer {
    async fn known(
        &self,
        surface: Surface,
        account: Option<&str>,
        binding: &str,
        now: i64,
    ) -> Known {
        let key = reading_key(surface, account);
        let record = self.saved_observation(&key).await;
        let last_good =
            reading::saved(record, &key, &reading_identity(binding), now).map(|saved| saved.shown);
        let held = self.web_sessions.snapshot(surface, account, binding);
        Known {
            last_good,
            refused: held.refused,
            checked_at_ms: held.checked_at_ms,
            cooldown_until_ms: held.cooldown_until_ms,
        }
    }

    async fn session_read(
        &self,
        surface: Surface,
        account: Option<&str>,
        binding: &str,
        now: i64,
        asked: Asked,
        last_good: Value,
    ) {
        self.web_sessions.record_ok(surface, account, binding, now);
        let key = reading_key(surface, account);
        let reading = saved_reading(&last_good);
        let identity = reading_identity(binding);
        let record = reading::saved_record(&key, &identity, &reading, last_good, None);
        self.keep_observation(key, record, asked).await;
    }

    async fn session_refused(
        &self,
        surface: Surface,
        account: Option<&str>,
        binding: &str,
        asked: Asked,
        shown: Option<Value>,
    ) {
        self.web_sessions
            .record_refusal(surface, account, binding, shown);
        self.end_reading(
            &reading_key(surface, account),
            &reading_identity(binding),
            Ending::Refused(Login::OWN),
            asked,
        )
        .await;
    }

    pub(crate) async fn forget_web_session(&self, surface: Surface, account: Option<&str>) {
        let asked = self.asked();
        self.web_sessions.clear(surface, account);
        let key = reading_key(surface, account);
        let record = self.saved_observation(&key).await.unwrap_or_default();
        let ending = Ending::SignedOut(Login::OWN);
        self.end_reading(&key, &record["identity"], ending, asked)
            .await;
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

    fn record(
        &self,
        surface: Surface,
        account: Option<&str>,
        fingerprint: &str,
        change: impl FnOnce(&mut SurfaceCache),
    ) {
        let mut guard = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let key: CacheKey = (surface, account.map(str::to_owned));
        if guard.len() >= MAX_SESSIONS
            && !guard.contains_key(&key)
            && let Some(old) = guard
                .iter()
                .min_by_key(|(_, entry)| entry.cooldown_until_ms.max(entry.checked_at_ms))
                .map(|(old, _)| old.clone())
        {
            guard.remove(&old);
        }
        let entry = guard.entry(key).or_default();
        if entry.fingerprint != fingerprint {
            *entry = SurfaceCache {
                fingerprint: fingerprint.to_owned(),
                ..Default::default()
            };
        }
        change(entry);
    }

    fn record_refusal(
        &self,
        surface: Surface,
        account: Option<&str>,
        fingerprint: &str,
        shown: Option<Value>,
    ) {
        self.record(surface, account, fingerprint, |entry| {
            entry.checked_at_ms = 0;
            entry.refused = shown;
        });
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

    fn record_ok(&self, surface: Surface, account: Option<&str>, fingerprint: &str, now_ms: i64) {
        self.record(surface, account, fingerprint, |entry| {
            entry.checked_at_ms = now_ms;
            entry.cooldown_until_ms = 0;
            entry.refused = None;
        });
    }

    fn record_cooldown(
        &self,
        surface: Surface,
        account: Option<&str>,
        fingerprint: &str,
        until_ms: i64,
    ) {
        self.record(surface, account, fingerprint, |entry| {
            entry.cooldown_until_ms = entry.cooldown_until_ms.max(until_ms);
        });
    }
}

fn build_transport(state: &WebSessionState) -> Option<ReqwestTransport> {
    ReqwestTransport::with_endpoint(Duration::from_secs(12), state.endpoint()).ok()
}

fn with_status(mut cached: Value, status: &str, fetched_at: &str, message: &str) -> Value {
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

impl Producer {
    pub(super) async fn qwen_session(
        &self,
        source: &Source,
        now_ms: i64,
        force: bool,
    ) -> Option<Value> {
        let asked = self.asked();
        let asking = self.asking(force);
        let now_iso = iso_seconds(now_ms);
        let platform = host_platform();
        let root_buf = self.root.clone();
        let unread = |status: &str, message: &str| {
            qwen_error_row(source, platform, status, message, &now_iso)
        };
        let stored =
            match tokio::task::spawn_blocking(move || web_session::load(&root_buf, Surface::Qwen))
                .await
            {
                Ok(Ok(Some(stored))) => stored,
                _ => {
                    return Some(unread(
                        "needs_sign_in",
                        "Paste a Qwen console session to refresh usage.",
                    ));
                }
            };
        let fp = session_binding(&stored);
        let known = self.known(Surface::Qwen, None, &fp, now_ms).await;

        if asking == Asking::Nobody {
            return Some(match known.last_good {
                Some(last) => apply_source_identity(last, source),
                None => unread("unavailable", "Qwen usage has not been read yet."),
            });
        }
        let failed = |shown: &str, status: &str, message: &str| {
            Some(known.after_a_failed_read(source, &now_iso, shown, || unread(status, message)))
        };

        if asking != Asking::Forced && now_ms < known.cooldown_until_ms {
            return failed(
                "Qwen rate limited the usage check; showing the last cached reading.",
                "error",
                "Qwen rate limited the usage check; try again later.",
            );
        }

        let Some(transport) = build_transport(&self.web_sessions) else {
            return failed(
                "HTTP client unavailable; showing the last cached Qwen reading.",
                "error",
                "HTTP client unavailable for Qwen usage check.",
            );
        };

        match qwen::collect_stored(&transport, &stored, now_ms).await {
            Ok(reading) => {
                let row = qwen::to_account_row(&reading, platform, "Pasted Qwen console session");
                let row = apply_source_identity(row, source);
                self.session_read(Surface::Qwen, None, &fp, now_ms, asked, row.clone())
                    .await;
                Some(row)
            }
            Err(QwenError::NeedsSignIn(message)) => {
                let row = known.refused(source, &now_iso, &message, || {
                    unread("needs_sign_in", &message)
                });
                self.session_refused(Surface::Qwen, None, &fp, asked, Some(row.clone()))
                    .await;
                Some(row)
            }
            Err(QwenError::RateLimited {
                retry_after_seconds,
                message,
            }) => {
                let until = now_ms.saturating_add((retry_after_seconds * 1000.0) as i64);
                self.web_sessions
                    .record_cooldown(Surface::Qwen, None, &fp, until);
                failed(&message, "error", &message)
            }
            Err(QwenError::Unavailable(message)) => failed(&message, "unavailable", &message),
            Err(QwenError::ProviderError(message)) => failed(
                "Showing the last cached Qwen reading; live check failed.",
                "error",
                &message,
            ),
        }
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

impl Producer {
    pub(super) async fn wallet_session(
        &self,
        source: &Source,
        now_ms: i64,
        force: bool,
    ) -> Option<Option<Value>> {
        let asked = self.asked();
        let account = source.id.as_str();
        let root_buf = self.root.clone();
        let account_buf = account.to_owned();
        let stored = match tokio::task::spawn_blocking(move || {
            web_session::load_for_account(&root_buf, Surface::OpencodeWallet, &account_buf)
        })
        .await
        {
            Ok(Ok(Some(stored))) => stored,
            _ => return None,
        };
        Some(
            self.read_wallet(stored, account, now_ms, asked, force)
                .await,
        )
    }

    async fn read_wallet(
        &self,
        stored: web_session::StoredSession,
        account: &str,
        now_ms: i64,
        asked: Asked,
        force: bool,
    ) -> Option<Value> {
        let asking = self.asking(force);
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
        let known = self
            .known(Surface::OpencodeWallet, Some(account), &fp, now_ms)
            .await;

        if asking == Asking::Nobody {
            return known.last_good.and_then(|last| wallet_window(last, true));
        }

        let unread = |reason: &str| -> Option<Value> {
            tracing::warn!(account, reason);
            Some(unavailable_wallet_window())
        };
        let failed = |reason: &str| -> Option<Value> {
            known
                .last_good
                .as_ref()
                .and_then(|last| wallet_window(last.clone(), true))
                .or_else(|| known.refused.clone())
                .or_else(|| unread(reason))
        };

        if asking != Asking::Forced && now_ms < known.cooldown_until_ms {
            return failed("OpenCode console rate limited the wallet check");
        }

        let Some(transport) = build_transport(&self.web_sessions) else {
            return failed("OpenCode console wallet check has no HTTP client");
        };

        let reason = match opencode::collect(&transport, &cookies, Some(&workspace), now_ms).await {
            Ok(reading) => {
                let Some(mut window) = reading
                    .windows
                    .iter()
                    .find(|w| w["key"] == "zen-balance")
                    .cloned()
                else {
                    tracing::warn!(
                        account,
                        "OpenCode console reading carries no wallet balance"
                    );
                    self.session_refused(Surface::OpencodeWallet, Some(account), &fp, asked, None)
                        .await;
                    return None;
                };
                window["label"] = json!("Wallet");
                window["sampledAt"] = json!(reading.sampled_at);
                self.session_read(
                    Surface::OpencodeWallet,
                    Some(account),
                    &fp,
                    now_ms,
                    asked,
                    window.clone(),
                )
                .await;
                return wallet_window(window, false);
            }
            Err(OpenCodeError::RateLimited {
                retry_after_seconds,
            }) => {
                let secs = retry_after_seconds.unwrap_or(60.0).clamp(30.0, 86_400.0);
                self.web_sessions.record_cooldown(
                    Surface::OpencodeWallet,
                    Some(account),
                    &fp,
                    now_ms.saturating_add((secs * 1000.0) as i64),
                );
                return failed("OpenCode console rate limited the wallet check");
            }
            Err(
                OpenCodeError::InvalidResponse
                | OpenCodeError::ProviderError
                | OpenCodeError::NetworkError,
            ) => return failed("The OpenCode console wallet could not be read"),
            Err(OpenCodeError::NeedsSignIn) => {
                let shown =
                    failed("The pasted OpenCode console session has expired; paste a fresh one");
                self.session_refused(
                    Surface::OpencodeWallet,
                    Some(account),
                    &fp,
                    asked,
                    shown.clone(),
                )
                .await;
                return shown;
            }
            Err(OpenCodeError::WorkspaceMismatch | OpenCodeError::ChooseWorkspace(_)) => {
                "The saved OpenCode workspace no longer matches this account; showing no wallet line"
            }
            Err(OpenCodeError::WalletNotPrepaid) => {
                "The saved OpenCode workspace is not a prepaid Zen wallet"
            }
        };
        tracing::warn!(account, reason);
        self.session_refused(Surface::OpencodeWallet, Some(account), &fp, asked, None)
            .await;
        None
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

impl Producer {
    pub(super) async fn muse_session(
        &self,
        source: &Source,
        now_ms: i64,
        force: bool,
    ) -> Option<Value> {
        let asked = self.asked();
        let asking = self.asking(force);
        let now_iso = iso_seconds(now_ms);
        let platform = host_platform();
        let root_buf = self.root.clone();
        let stored =
            match tokio::task::spawn_blocking(move || web_session::load(&root_buf, Surface::Muse))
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
        let known = self.known(Surface::Muse, None, &fp, now_ms).await;
        let unread = |email: Option<&str>, status: &str, message: &str| {
            let plan = stored.meta.plan.as_deref();
            muse_error_row(source, email, plan, platform, status, message, &now_iso)
        };
        let bound_email = stored.meta.email.as_deref();

        if asking == Asking::Nobody {
            return Some(match known.last_good {
                Some(last) => apply_source_identity(last, source),
                None => unread(
                    bound_email,
                    "unavailable",
                    "Muse Code usage has not been read yet.",
                ),
            });
        }
        let failed =
            |email: Option<&str>, shown: &str, message: &str| {
                Some(known.after_a_failed_read(source, &now_iso, shown, || {
                    unread(email, "error", message)
                }))
            };

        if asking != Asking::Forced && now_ms < known.cooldown_until_ms {
            return failed(
                bound_email,
                "Muse Code rate limited the check; showing the last cached reading.",
                "Muse Code rate limited the check; try again later.",
            );
        }

        let refresh_budget_ms = (muse::REFRESH_SECONDS as i64).saturating_mul(1000);
        if asking != Asking::Forced
            && let Some(last) = known.last_good.as_ref()
            && now_ms.saturating_sub(known.checked_at_ms) < refresh_budget_ms
        {
            return Some(apply_source_identity(last.clone(), source));
        }

        let Some(transport) = build_transport(&self.web_sessions) else {
            return failed(
                bound_email,
                "HTTP client unavailable; showing the last cached Muse reading.",
                "HTTP client unavailable for Muse Code check.",
            );
        };

        let local_email = if bound_email.is_none() {
            self.home.as_deref().and_then(muse::read_local_cli_email)
        } else {
            None
        };
        let expected_email = bound_email.or(local_email.as_deref());
        let binding = MuseBinding {
            expected_email,
            expected_plan: stored.meta.plan.as_deref(),
            requested_team: stored.meta.team_id.as_deref(),
            bound_team: stored.meta.team_id.as_deref(),
            bound_user_hash: stored.meta.user_hash.as_deref(),
        };

        const NO_MATCH: &str = "The pasted Muse Code session no longer matches the bound account or team. Paste a fresh session.";
        let (same_account, message) =
            match muse::collect(&transport, &cookies, &binding, now_ms).await {
                Ok(reading) => {
                    let row = muse::to_account_row(&reading, platform);
                    let row = apply_source_identity(row, source);
                    self.session_read(Surface::Muse, None, &fp, now_ms, asked, row.clone())
                        .await;
                    return Some(row);
                }
                Err(MuseError::RateLimited {
                    retry_after_seconds,
                }) => {
                    self.web_sessions.record_cooldown(
                        Surface::Muse,
                        None,
                        &fp,
                        now_ms.saturating_add((retry_after_seconds * 1000.0) as i64),
                    );
                    return failed(
                        expected_email,
                        "Muse Code rate limited the check; showing the last cached reading.",
                        "Muse Code rate limited the check; try again later.",
                    );
                }
                Err(
                    MuseError::InvalidResponse | MuseError::ProviderError | MuseError::NetworkError,
                ) => {
                    return failed(
                        expected_email,
                        "Showing the last cached Muse Code reading; live check failed.",
                        "Muse Code portal quota could not be read.",
                    );
                }
                Err(MuseError::IdentityUnavailable) => {
                    return failed(
                        expected_email,
                        "Muse Code named no account email; showing the last cached reading.",
                        "Muse Code named no account email; try again later.",
                    );
                }
                Err(MuseError::NeedsSignIn) => (
                    true,
                    "The pasted Muse Code portal session has expired. Paste a fresh session.",
                ),
                Err(
                    MuseError::AccountMismatch
                    | MuseError::PlanMismatch
                    | MuseError::TeamMismatch
                    | MuseError::ChooseTeam(_),
                ) => (false, NO_MATCH),
            };
        let bare = || unread(expected_email, "needs_sign_in", message);
        let row = if same_account {
            known.refused(source, &now_iso, message, bare)
        } else {
            bare()
        };
        self.session_refused(Surface::Muse, None, &fp, asked, Some(row.clone()))
            .await;
        Some(row)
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
    use std::path::Path;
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

        let producer = started(dir.path(), &endpoint);
        let source = dummy_source("qwen");
        let t0 = 1_795_608_000_000_i64;

        let ok = producer.qwen_session(&source, t0, false).await.unwrap();
        assert_eq!(ok["status"], "ok");
        assert_eq!(ok["windows"][0]["usedPercent"], 42.0);
        assert_eq!(ok["source"], "Pasted Qwen console session");

        mode.store(1, Ordering::SeqCst);
        let limited = producer
            .qwen_session(&source, t0 + 10_000, true)
            .await
            .unwrap();
        assert_eq!(limited["status"], "cached");
        assert_eq!(limited["windows"][0]["usedPercent"], 42.0);

        mode.store(2, Ordering::SeqCst);
        let expired = producer
            .qwen_session(&source, t0 + 200_000, true)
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

        let producer = started(dir.path(), &endpoint);
        let t0 = 1_795_608_000_000_i64;

        assert!(
            producer
                .wallet_window(&source_a("opencode-go:acct:52f3251b"), t0, false)
                .await
                .is_none()
        );

        let window = producer
            .wallet_window(&source_a(&account_a), t0, false)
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
        let window_b = producer
            .wallet_window(&source_a(&account_b), t0, false)
            .await
            .unwrap();
        assert_eq!(window_b["remaining"], 3.25);

        mode.store(2, Ordering::SeqCst);
        let zero = producer
            .wallet_window(&source_a(&account_a), t0 + 30_000, true)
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
            producer
                .wallet_window(&source_a(&account_a), t0 + 60_000, true)
                .await
                .is_none()
        );
        let wallet = producer
            .wallet_session(&source_a(&account_a), t0 + 60_000, true)
            .await;
        assert_eq!(wallet, Some(None));
        let mut row = json!({"windows":[],"capabilities":{"codexProfile":null}});
        attach_wallet(&mut row, wallet);
        assert_eq!(row["capabilities"]["openCodeWalletSession"], true);
        assert_eq!(row["windows"], json!([]));
        let none = producer
            .wallet_session(&source_a("opencode-go:acct:0000aaaa"), t0 + 60_000, true)
            .await;
        assert_eq!(none, None);
        let mut bare = json!({"windows":[],"capabilities":{"codexProfile":null}});
        attach_wallet(&mut bare, none);
        assert_eq!(
            bare,
            json!({"windows":[],"capabilities":{"codexProfile":null}})
        );

        mode.store(0, Ordering::SeqCst);
        let fresh = producer
            .wallet_window(&source_a(&account_a), t0 + 120_000, true)
            .await
            .unwrap();
        assert_eq!(fresh["remaining"], 12.5);
        mode.store(4, Ordering::SeqCst);
        let stale = producer
            .wallet_window(&source_a(&account_a), t0 + 180_000, true)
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
            let producer = started(dir.path(), &endpoint);
            mode.store(m, Ordering::SeqCst);
            let window = producer
                .wallet_window(&source, t0, true)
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

        let producer = started(dir.path(), &endpoint);
        mode.store(3, Ordering::SeqCst);
        assert!(producer.wallet_window(&source, t0, true).await.is_none());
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

        let producer = started(dir.path(), &endpoint);
        let source = dummy_source("muse");
        let t0 = 1_795_608_000_000_i64;

        let ok = producer.muse_session(&source, t0, false).await.unwrap();
        assert_eq!(ok["status"], "ok");
        assert_eq!(ok["windows"][0]["usedPercent"], 25.0);
        assert_eq!(hits.load(Ordering::SeqCst), 3);

        let budgeted = producer
            .muse_session(&source, t0 + 120_000, false)
            .await
            .unwrap();
        assert_eq!(budgeted["status"], "ok");
        assert_eq!(hits.load(Ordering::SeqCst), 3);

        mode.store(1, Ordering::SeqCst);
        let expired = producer
            .muse_session(&source, t0 + 130_000, true)
            .await
            .unwrap();
        assert_eq!(expired["status"], "needs_sign_in");
        assert_eq!(expired["windows"][0]["usedPercent"], 25.0);

        server.abort();
    }

    #[tokio::test]
    async fn retired_bridge_surfaces_require_pasted_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let producer = started(dir.path(), "");
        let now = 1_795_608_000_000_i64;

        let qwen = producer
            .qwen_session(&dummy_source("qwen"), now, false)
            .await
            .expect("Qwen must not fall back to the retired bridge");
        assert_eq!(qwen["status"], "needs_sign_in");
        assert_eq!(qwen["windows"], json!([]));

        assert!(
            producer
                .wallet_window(&dummy_source("opencode-go"), now, false)
                .await
                .is_none()
        );

        let muse = producer
            .muse_session(&dummy_source("muse"), now, false)
            .await
            .expect("Muse must not fall back to the retired bridge");
        assert_eq!(muse["status"], "needs_sign_in");
        assert_eq!(muse["windows"], json!([]));
    }

    impl Producer {
        async fn wallet_window(&self, source: &Source, now: i64, force: bool) -> Option<Value> {
            self.wallet_session(source, now, force).await.flatten()
        }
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

    const WORKING: usize = 200;
    const OTHER_WORKSPACE: usize = 1;
    const NOT_PREPAID: usize = 2;
    const NO_EMAIL: usize = 3;

    struct Site {
        answer: Arc<AtomicUsize>,
        hits: Arc<AtomicUsize>,
        asked: Arc<tokio::sync::Notify>,
        endpoint: String,
        server: tokio::task::JoinHandle<()>,
    }

    async fn site() -> Site {
        let answer = Arc::new(AtomicUsize::new(WORKING));
        let hits = Arc::new(AtomicUsize::new(0));
        let asked = Arc::new(tokio::sync::Notify::new());
        let (status, counted, heard) = (answer.clone(), hits.clone(), asked.clone());
        let (endpoint, server) = spawn_fixture(move |url, _| {
            counted.fetch_add(1, Ordering::SeqCst);
            heard.notify_one();
            let status = status.load(Ordering::SeqCst);
            if ![WORKING, OTHER_WORKSPACE, NOT_PREPAID, NO_EMAIL].contains(&status) {
                return (status as u16, vec![], String::new());
            }
            let body = if url.contains("info.json") {
                r#"{"data":{"secToken":"sec-tok"}}"#
            } else if url.ends_with("/auth/me") && status == NO_EMAIL {
                "{}"
            } else if url.ends_with("/auth/me") {
                r#"{"email":"dev@example.test","userId":"1001"}"#
            } else if url.ends_with("/portal/teams") && status == OTHER_WORKSPACE {
                r#"{"teams":[{"team_id":"77","team_name":"Other"}]}"#
            } else if url.ends_with("/portal/teams") {
                r#"{"teams":[{"team_id":"42","team_name":"Main"}]}"#
            } else if url.ends_with("/orgs") && status == OTHER_WORKSPACE {
                r#"[{"id":"wrk_zzzz999","name":"Other"}]"#
            } else if url.ends_with("/orgs") {
                r#"[{"id":"wrk_fixture123","name":"Main"}]"#
            } else if url.ends_with("/billing/status") && status == NOT_PREPAID {
                r#"{"mode":"pay-as-you-go","billingMode":"legacy","balanceMicroCents":"1250000000"}"#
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
        Site {
            answer,
            hits,
            asked,
            endpoint,
            server,
        }
    }

    const PASTED: [Surface; 3] = [Surface::Qwen, Surface::Muse, Surface::OpencodeWallet];

    fn a_while_ago() -> i64 {
        (super::super::now_at_least(0) / 1000 - 1_000) * 1000
    }

    fn sampled(shown: &Value) -> Option<i64> {
        reading::moment(&shown["sampledAt"])
    }

    fn read_at(surface: Surface, now: i64) -> i64 {
        match surface {
            Surface::Muse => 1_795_607_990_000,
            Surface::Qwen | Surface::OpencodeWallet => now,
        }
    }

    fn list_accounts(root: &Path, providers: &[&str]) {
        let registry = root.join("account-usage-accounts.json");
        let accounts: Vec<Value> = providers
            .iter()
            .map(|provider| {
                json!({"id":format!("{provider}:usage"),"provider":provider,"platform":"ubuntu",
                    "label":"Fixture","credential":{"kind":"discover"}})
            })
            .collect();
        let text = json!({"version":2,"accounts":accounts}).to_string();
        std::fs::write(&registry, text).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let private = |path: &Path, mode| {
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
            };
            private(root, 0o700);
            private(&registry, 0o600);
        }
    }

    fn save_cursor_quota(root: &Path, digest: &str, used: f64) {
        use crate::account_usage::provider_caches::CURSOR_QUOTA;
        let at = "2026-11-25T12:00:00.000Z";
        let record = json!({
            "version":1,"fingerprint":format!("sha256:{digest}"),"checkedAt":at,
            "account":{
                "id":"cursor:usage","provider":"cursor","providerLabel":"Cursor","label":"Cursor",
                "email":null,"plan":null,"platform":"ubuntu","source":"Cursor API key",
                "status":"ok","message":null,"fetchedAt":at,"sampledAt":at,"isActive":true,
                "windows":[{"key":"plan-reported","label":"Included usage","usedPercent":used,
                    "remainingPercent":100.0-used,"resetAt":null,"windowMinutes":null,
                    "used":null,"limit":null,"unit":null}],
                "capabilities":{"codexProfile":null,"claudeProfileId":null,"claudePlatforms":[]}
            }
        });
        crate::collection_cache::write(
            &super::super::tests::collection_owners(),
            root,
            CURSOR_QUOTA,
            digest,
            record.to_string().as_bytes(),
        )
        .unwrap();
    }

    fn published(cache: &crate::account_usage::AccountUsageCache, provider: &str) -> Value {
        cache.hub_dashboards("fixture", START)[0]["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["provider"] == provider)
            .unwrap()
            .clone()
    }

    #[tokio::test(start_paused = true)]
    async fn a_silent_cursor_key_helper_holds_back_no_other_account() {
        use super::super::{Asking, CompanionInputs, selection::KeyProof};
        let site = site().await;
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        list_accounts(&root, &["qwen", "cursor"]);
        paste(&root, Surface::Qwen, "fixture-first");
        read(&started(&root, &site.endpoint), Surface::Qwen, START)
            .await
            .unwrap();
        let digest = "d".repeat(16);
        save_cursor_quota(&root, &digest, 12.0);

        let producer = started(&root, &site.endpoint);
        let (prove, proven) = tokio::sync::oneshot::channel::<Value>();
        let (sent, mut reports) = tokio::sync::mpsc::unbounded_channel();
        let cancel = tokio_util::sync::CancellationToken::new();
        let running = producer.run_from(
            KeyProof::new(async move { proven.await.unwrap() }),
            crate::account_usage::AccountUsageCache::default(),
            cancel.clone(),
            |asking| async move {
                if asking != Asking::Nobody {
                    std::future::pending::<()>().await;
                }
                CompanionInputs::default()
            },
            move |cache| {
                sent.send(["qwen", "cursor"].map(|provider| published(&cache, provider)))
                    .unwrap();
                async {}
            },
        );
        let watching = async {
            let [qwen, cursor] = reports.recv().await.unwrap();
            assert_eq!(qwen["status"], "cached", "{qwen}");
            assert_eq!(measured(Surface::Qwen, &qwen), Some(42.0), "{qwen}");
            assert_eq!(cursor["status"], "unavailable", "{cursor}");
            assert_eq!(cursor["windows"], json!([]), "{cursor}");
            let key = json!({"present":true,"fingerprint":format!("sha256:{digest}")});
            prove.send(key).unwrap();
            let [qwen, cursor] = reports.recv().await.unwrap();
            assert_eq!(qwen["status"], "cached", "{qwen}");
            assert_eq!(cursor["status"], "cached", "{cursor}");
            assert_eq!(cursor["windows"][0]["usedPercent"], 12.0, "{cursor}");
            cancel.cancel();
        };
        tokio::join!(running, watching);
        site.server.abort();
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum KeyComes {
        WhileSaving,
        WhileAsking,
        After(Duration),
    }

    struct LateKey {
        site: Site,
        _dir: tempfile::TempDir,
        producer: Producer,
        key: Value,
    }

    async fn late_key() -> LateKey {
        let site = site().await;
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        list_accounts(&root, &["qwen", "cursor"]);
        paste(&root, Surface::Qwen, "fixture-first");
        read(&started(&root, &site.endpoint), Surface::Qwen, START)
            .await
            .unwrap();
        let digest = "d".repeat(16);
        save_cursor_quota(&root, &digest, 12.0);
        LateKey {
            producer: started(&root, &site.endpoint),
            key: json!({"present":true,"fingerprint":format!("sha256:{digest}")}),
            site,
            _dir: dir,
        }
    }

    async fn first_live_dashboard(
        mut reports: tokio::sync::mpsc::UnboundedReceiver<bool>,
        cancel: tokio_util::sync::CancellationToken,
    ) -> bool {
        let live = async {
            while let Some(live) = reports.recv().await {
                if live {
                    return true;
                }
            }
            false
        };
        let came = tokio::time::timeout(Duration::from_secs(25), live).await;
        cancel.cancel();
        came.unwrap_or(false)
    }

    async fn live_pass_ends(when: KeyComes) -> bool {
        use super::super::{Asking, CompanionInputs, selection::KeyProof};
        let LateKey {
            site,
            _dir,
            producer,
            key,
        } = late_key().await;
        let (prove, proven) = tokio::sync::oneshot::channel::<Value>();
        let (sent, reports) = tokio::sync::mpsc::unbounded_channel();
        let cancel = tokio_util::sync::CancellationToken::new();
        let (hits, observations) = (site.hits.clone(), producer.observations.clone());
        let before = hits.load(Ordering::SeqCst);
        let (go, live_started) = std::sync::mpsc::channel::<()>();
        let helper = std::thread::spawn(move || {
            if live_started.recv().is_err() {
                return;
            }
            let until = std::time::Instant::now() + Duration::from_secs(20);
            let asked = || hits.load(Ordering::SeqCst) > before;
            while !asked() && std::time::Instant::now() < until {
                std::thread::sleep(Duration::from_micros(5));
            }
            match when {
                KeyComes::WhileSaving => {
                    while !observations.busy() && std::time::Instant::now() < until {
                        std::hint::spin_loop();
                    }
                }
                KeyComes::WhileAsking => {}
                KeyComes::After(wait) => std::thread::sleep(wait),
            }
            let _ = prove.send(key);
        });
        let running = producer.run_from(
            KeyProof::new(async move { proven.await.unwrap_or_default() }),
            crate::account_usage::AccountUsageCache::default(),
            cancel.clone(),
            |asking| {
                if asking != Asking::Nobody {
                    let _ = go.send(());
                }
                async { CompanionInputs::default() }
            },
            move |cache| {
                let _ = sent.send(cache.live().is_some());
                async {}
            },
        );
        let ((), live) = tokio::join!(running, first_live_dashboard(reports, cancel.clone()));
        helper.join().unwrap();
        site.server.abort();
        live
    }

    async fn stuck_starts(starts: Vec<KeyComes>) -> Vec<KeyComes> {
        use futures_util::{StreamExt, stream};
        stream::iter(starts)
            .map(|when| async move { (when, live_pass_ends(when).await) })
            .buffer_unordered(24)
            .filter_map(|(when, live)| async move { (!live).then_some(when) })
            .collect()
            .await
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_cursor_key_that_comes_while_a_reading_is_saved_lets_the_live_pass_end() {
        assert_eq!(stuck_starts(vec![KeyComes::WhileSaving; 5]).await, []);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_cursor_key_that_comes_while_a_provider_is_asked_lets_the_live_pass_end() {
        assert_eq!(stuck_starts(vec![KeyComes::WhileAsking; 3]).await, []);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_cursor_key_that_comes_at_any_time_lets_the_live_pass_end() {
        let spread = (0..120).map(|n| KeyComes::After(Duration::from_micros(n * 250)));
        assert_eq!(stuck_starts(spread.collect()).await, []);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_live_pass_that_holds_the_readings_goes_on_when_the_cursor_key_comes() {
        use super::super::{Asking, CompanionInputs, selection::KeyProof};
        let LateKey {
            site,
            _dir,
            producer,
            key,
        } = late_key().await;
        let (prove, proven) = tokio::sync::oneshot::channel::<Value>();
        let prove = Mutex::new(Some(prove));
        let (sent, reports) = tokio::sync::mpsc::unbounded_channel();
        let cancel = tokio_util::sync::CancellationToken::new();
        let running = producer.run_from(
            KeyProof::new(async move { proven.await.unwrap() }),
            crate::account_usage::AccountUsageCache::default(),
            cancel.clone(),
            |asking| {
                let prove = (asking != Asking::Nobody)
                    .then(|| prove.lock().unwrap().take())
                    .flatten();
                let (key, observations) = (key.clone(), producer.observations.clone());
                async move {
                    if let Some(prove) = prove {
                        let holding = async {
                            prove.send(key).unwrap();
                            tokio::time::sleep(Duration::from_secs(1)).await;
                        };
                        observations.busy_during(holding).await;
                    }
                    CompanionInputs::default()
                }
            },
            move |cache| {
                let _ = sent.send(cache.live().is_some());
                async {}
            },
        );
        let ((), live) = tokio::join!(running, first_live_dashboard(reports, cancel.clone()));
        assert!(live, "the saved view stopped the live pass");
        site.server.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_first_pass_ends_the_word_that_it_is_running() {
        use super::super::{Asking, CompanionInputs, selection::KeyProof};
        let site = site().await;
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        list_accounts(&root, &["qwen"]);
        paste(&root, Surface::Qwen, "fixture-first");
        read(&started(&root, &site.endpoint), Surface::Qwen, START)
            .await
            .unwrap();
        let codex_list = root.join("codex-profiles.yaml");

        let producer = started(&root, &site.endpoint);
        let (sent, mut reports) = tokio::sync::mpsc::unbounded_channel();
        let cancel = tokio_util::sync::CancellationToken::new();
        let passes = AtomicUsize::new(0);
        let running = producer.run_from(
            KeyProof::new(async { json!({"present":false}) }),
            crate::account_usage::AccountUsageCache::default(),
            cancel.clone(),
            |asking| {
                if asking != Asking::Nobody {
                    match passes.fetch_add(1, Ordering::SeqCst) {
                        0 | 1 => std::fs::write(&codex_list, "not a list").unwrap(),
                        _ => std::fs::remove_file(&codex_list).unwrap(),
                    }
                }
                async { CompanionInputs::default() }
            },
            move |cache| {
                let live = cache.live().is_some();
                sent.send((live, published(&cache, "qwen"))).unwrap();
                async {}
            },
        );
        let watching = async {
            let mut shown = Vec::new();
            for (live, status, reason) in [
                (false, "cached", json!("refresh_pending")),
                (false, "cached", json!("read_failed")),
                (true, "ok", Value::Null),
            ] {
                let (is_live, row) = reports.recv().await.unwrap();
                assert_eq!(is_live, live, "{row}");
                assert_eq!(row["status"], status, "{row}");
                assert_eq!(row["cacheReason"], reason, "{row}");
                shown.push(row);
            }
            assert_ne!(shown[0]["message"], shown[1]["message"]);
            for same in ["sampledAt", "fetchedAt", "windows"] {
                assert_eq!(shown[0][same], shown[1][same]);
            }
            cancel.cancel();
        };
        tokio::join!(running, watching);
        assert_eq!(
            passes.into_inner(),
            3,
            "the second failure says nothing new"
        );
        site.server.abort();
    }

    #[tokio::test]
    async fn the_saved_view_shows_a_session_as_cached_with_its_own_times() {
        use crate::account_usage::producer::CompanionInputs;
        let site = site().await;
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        list_accounts(&root, &["qwen", "muse"]);
        for surface in [Surface::Qwen, Surface::Muse] {
            paste(&root, surface, "fixture-first");
            let now = a_while_ago();
            let live = read(&started(&root, &site.endpoint), surface, now)
                .await
                .unwrap();
            assert_eq!(live["status"], "ok", "{live}");
            let samples = started(&root, &site.endpoint)
                .saved_view()
                .collect(CompanionInputs::default())
                .await
                .unwrap();
            for sample in samples {
                let shown = sample.dashboard["accounts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|row| row["id"] == live["id"])
                    .unwrap()
                    .clone();
                assert_eq!(shown["status"], "cached", "{shown}");
                assert_eq!(shown["cacheReason"], "refresh_pending", "{shown}");
                assert_eq!(measured(surface, &shown), measured(surface, &live));
                assert_eq!(sampled(&shown), Some(read_at(surface, now)), "{shown}");
                assert_eq!(
                    reading::moment(&shown["fetchedAt"]),
                    reading::moment(&live["fetchedAt"]),
                    "{shown}"
                );
            }
        }
        site.server.abort();
    }

    fn holds_no_reading(shown: &Option<Value>) -> bool {
        shown.as_ref().is_none_or(|row| {
            !matches!(row["status"].as_str(), Some("ok" | "cached"))
                && row["remaining"].is_null()
                && row["windows"].as_array().is_none_or(Vec::is_empty)
        })
    }

    async fn read_when_due(producer: &Producer, surface: Surface, now: i64) -> Option<Value> {
        match surface {
            Surface::Qwen => {
                producer
                    .qwen_session(&dummy_source("qwen"), now, false)
                    .await
            }
            Surface::Muse => {
                producer
                    .muse_session(&dummy_source("muse"), now, false)
                    .await
            }
            Surface::OpencodeWallet => {
                producer
                    .wallet_window(&dummy_source("opencode-go"), now, false)
                    .await
            }
        }
    }

    #[tokio::test]
    async fn a_refused_sessions_reading_stays_away_through_an_outage_and_two_restarts() {
        for surface in PASTED {
            let name = surface.as_str();
            let site = site().await;
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            paste(root, surface, "fixture-first");
            let now = a_while_ago();
            let producer = started(root, &site.endpoint);
            let live = read(&producer, surface, now).await.unwrap();
            assert!(measured(surface, &live).is_some(), "{name}: {live}");

            site.answer.store(401, Ordering::SeqCst);
            let word = match surface {
                Surface::OpencodeWallet => "cached",
                Surface::Qwen | Surface::Muse => "needs_sign_in",
            };
            let still_refused = |shown: Option<Value>, when: &str| {
                let shown = shown.unwrap_or_else(|| panic!("{name} {when}: a line stays"));
                assert_eq!(shown["status"], word, "{name} {when}: {shown}");
                assert_eq!(measured(surface, &shown), measured(surface, &live));
                assert_eq!(
                    sampled(&shown),
                    Some(read_at(surface, now)),
                    "{name} {when}"
                );
            };
            still_refused(read(&producer, surface, now + 1_000).await, "refused");
            still_refused(
                read_when_due(&producer, surface, now + 2_000).await,
                "refused again",
            );
            site.answer.store(503, Ordering::SeqCst);
            for after in [3_000, 400_000] {
                still_refused(
                    read_when_due(&producer, surface, now + after).await,
                    "an outage",
                );
            }
            for restart in 1..=2 {
                let producer = started(root, &site.endpoint);
                let saved = read(&producer.saved_view(), surface, now + 500_000).await;
                assert!(holds_no_reading(&saved), "{name} {restart}: {saved:?}");
                let failing = read(&producer, surface, now + 600_000).await;
                assert!(holds_no_reading(&failing), "{name} {restart}: {failing:?}");
            }
            site.server.abort();
        }
    }

    #[tokio::test]
    async fn saved_sessions_stay_apart_and_hold_no_secret_and_survive_a_damaged_neighbour() {
        let (endpoint, server) = spawn_fixture(move |url, _| {
            let body = if url.contains("info.json") {
                r#"{"data":{"secToken":"SECRET_SECTOKEN_999"}}"#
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
            (200, vec![("content-type", "application/json")], body.to_owned())
        })
        .await;

        let dir = tempfile::tempdir().expect("dir");
        let root = dir.path();
        paste(root, Surface::Qwen, "SECRET_QWEN_TICKET_999");
        paste(root, Surface::Muse, "SECRET_MUSE_SESS_999");

        let save_wallet = |account: &str, cookie_val: &str| {
            let mut parsed = parse_pasted(
                Surface::OpencodeWallet,
                &format!("auth={cookie_val}"),
                &PasteOptions {
                    workspace_id: Some("wrk_fixture123".into()),
                    ..Default::default()
                },
                "2026-11-26T12:00:00Z",
            )
            .expect("parse wallet");
            parsed.meta.workspace_id = Some("wrk_fixture123".into());
            parsed.meta.account_id = Some(account.to_owned());
            save_as_agent(root, Surface::OpencodeWallet, &parsed).expect("save wallet");
        };
        let acct_a = "opencode-go:acct:1111aaaa";
        let acct_b = "opencode-go:acct:2222bbbb";
        save_wallet(acct_a, "SECRET_WALLET_AUTH_999");
        save_wallet(acct_b, "SECRET_WALLET_OTHER_888");

        let source_for = |id: &str| Source {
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

        let prod = started(root, &endpoint);
        assert!(
            prod.qwen_session(&dummy_source("qwen"), START, false)
                .await
                .is_some()
        );
        assert!(
            prod.muse_session(&dummy_source("muse"), START, false)
                .await
                .is_some()
        );
        let w_a = prod
            .wallet_session(&source_for(acct_a), START, false)
            .await
            .flatten()
            .expect("wallet a");
        assert_eq!(w_a["remaining"], 12.5);

        let obs_dir = root.join("account-usage-failover");
        let allowed_fields = [
            "version",
            "key",
            "identity",
            "primary",
            "saved",
            "nextAttempt",
            "fresh",
            "freshUntil",
            "primaryFailure",
            "primarySignIn",
            "observedPlan",
            "observedPlanAt",
            "observedPlanPeer",
        ];
        let mut count = 0;
        for entry in std::fs::read_dir(&obs_dir).expect("read_dir") {
            let entry = entry.expect("entry");
            let path = entry.path();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = entry.metadata().expect("meta").permissions().mode() & 0o777;
                assert_eq!(mode, 0o600, "{path:?}");
            }
            let text = std::fs::read_to_string(&path).expect("read obs");
            for secret in [
                "SECRET_QWEN_TICKET_999",
                "SECRET_MUSE_SESS_999",
                "SECRET_WALLET_AUTH_999",
                "SECRET_WALLET_OTHER_888",
                "SECRET_SECTOKEN_999",
                "login_aliyunid",
                "llama_dev_sess",
                "auth=",
            ] {
                assert!(!text.contains(secret), "{secret} is in {path:?}");
            }
            #[cfg(not(unix))]
            if path.file_name().is_some_and(|name| name == ".writer.lock") {
                assert_eq!(text, "", "{path:?}");
                continue;
            }
            let val: Value = serde_json::from_str(&text).expect("json");
            let stem = path.file_stem().expect("stem").to_str().expect("str");
            assert_eq!(val["version"], 1);
            assert_eq!(val["key"], stem);
            assert!(val["nextAttempt"].is_number());
            for k in val.as_object().expect("obj").keys() {
                assert!(allowed_fields.contains(&k.as_str()), "unexpected field {k}");
            }
            count += 1;
        }
        assert_eq!(count, 3);

        let restarted = started(root, &endpoint).saved_view();
        let recalled_a = restarted
            .wallet_session(&source_for(acct_a), START + 60_000, false)
            .await;
        assert_eq!(recalled_a.flatten().expect("acct_a")["remaining"], 12.5);
        let recalled_b = restarted
            .wallet_session(&source_for(acct_b), START + 60_000, false)
            .await;
        assert_eq!(
            recalled_b,
            Some(None),
            "another account never gets this wallet"
        );

        let qwen_file = obs_dir.join(format!("{}.json", reading_key(Surface::Qwen, None)));
        std::fs::write(&qwen_file, b"{broken-json").expect("damage qwen obs");
        let restarted2 = started(root, &endpoint).saved_view();
        let q_damaged = restarted2
            .qwen_session(&dummy_source("qwen"), START + 60_000, false)
            .await
            .expect("qwen");
        assert_eq!(q_damaged["status"], "unavailable");
        assert_eq!(q_damaged["windows"], json!([]));
        let m_ok = restarted2
            .muse_session(&dummy_source("muse"), START + 60_000, false)
            .await
            .expect("muse");
        assert_eq!(m_ok["windows"][0]["usedPercent"], 25.0);
        server.abort();
    }

    #[test]
    fn removed_accounts_do_not_pile_up_in_memory() {
        let state = WebSessionState::default();
        for at in 1..=(MAX_SESSIONS as i64 + 40) {
            let account = format!("opencode-go:acct:{at}");
            state.record_ok(Surface::OpencodeWallet, Some(&account), "bound", at);
        }
        let entries = state.entries.lock().unwrap();
        assert_eq!(entries.len(), MAX_SESSIONS);
        let oldest = entries.values().map(|entry| entry.checked_at_ms).min();
        assert_eq!(oldest, Some(41), "the longest unused go first");
    }

    #[tokio::test]
    async fn another_team_or_wallet_ends_the_reading_at_once_and_for_good() {
        for (surface, ending) in [
            (Surface::Muse, OTHER_WORKSPACE),
            (Surface::OpencodeWallet, OTHER_WORKSPACE),
            (Surface::OpencodeWallet, NOT_PREPAID),
        ] {
            let name = surface.as_str();
            let site = site().await;
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            paste(root, surface, "fixture-first");
            let now = a_while_ago();
            let producer = started(root, &site.endpoint);
            let live = read(&producer, surface, now).await.unwrap();
            assert!(measured(surface, &live).is_some(), "{name}: {live}");
            site.answer.store(ending, Ordering::SeqCst);
            let ended = read(&producer, surface, now + 1_000).await;
            assert!(
                ended.as_ref().is_none_or(
                    |row| row["windows"] == json!([]) && row["status"] == "needs_sign_in"
                ),
                "{name} {ending}: {ended:?}"
            );
            site.answer.store(503, Ordering::SeqCst);
            let failing = read(&producer, surface, now + 2_000).await;
            assert!(holds_no_reading(&failing), "{name} {ending}: {failing:?}");
            for restart in 1..=2 {
                let producer = started(root, &site.endpoint);
                let saved = read(&producer.saved_view(), surface, now + 3_000).await;
                assert!(
                    holds_no_reading(&saved),
                    "{name} {ending} {restart}: {saved:?}"
                );
                let failing = read(&producer, surface, now + 4_000).await;
                assert!(
                    holds_no_reading(&failing),
                    "{name} {ending} {restart}: {failing:?}"
                );
            }
            site.server.abort();
        }
    }

    #[tokio::test]
    async fn a_session_that_works_again_is_kept_again() {
        let soon_and_later = PASTED
            .into_iter()
            .flat_map(|surface| [0, 60_000].map(|gap| (surface, gap)));
        for (surface, gap) in soon_and_later {
            let name = surface.as_str();
            let site = site().await;
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            paste(root, surface, "fixture-first");
            let now = a_while_ago();
            let producer = started(root, &site.endpoint);
            read(&producer, surface, now).await.unwrap();
            site.answer.store(401, Ordering::SeqCst);
            read(&producer, surface, now + 400).await;
            site.answer.store(WORKING, Ordering::SeqCst);
            let live = read(&producer, surface, now + gap + 600).await.unwrap();
            let value = measured(surface, &live);
            assert!(value.is_some(), "{name}: {live}");
            site.answer.store(503, Ordering::SeqCst);
            let failing = read(&producer, surface, now + gap + 1_000).await.unwrap();
            assert_eq!(failing["status"], "cached", "{name}: {failing}");
            assert_eq!(measured(surface, &failing), value, "{name}: {failing}");
            let restarted = started(root, &site.endpoint).saved_view();
            let saved = read(&restarted, surface, now + gap + 2_000).await.unwrap();
            assert_eq!(measured(surface, &saved), value, "{name}: {saved}");
            let at = Some(read_at(surface, now + gap));
            assert_eq!(sampled(&saved), at, "{name}: {saved}");
            assert_eq!(saved["fetchedAt"], live["fetchedAt"], "{name}: {saved}");
            site.server.abort();
        }
    }

    #[tokio::test]
    async fn an_answer_asked_before_the_session_was_removed_is_not_kept() {
        for (surface, had_a_reading) in PASTED
            .into_iter()
            .flat_map(|surface| [false, true].map(|had| (surface, had)))
        {
            let name = surface.as_str();
            let site = site().await;
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            paste(root, surface, "fixture-first");
            let now = a_while_ago();
            let producer = started(root, &site.endpoint);
            if had_a_reading {
                read(&producer, surface, now).await.unwrap();
                site.asked.notified().await;
            }
            let account = (surface == Surface::OpencodeWallet).then_some("opencode-go:usage");
            {
                let mut outstanding = std::pin::pin!(read(&producer, surface, now + 1_000));
                tokio::select! {
                    biased;
                    () = site.asked.notified() => {}
                    early = &mut outstanding => panic!("{name}: answered first: {early:?}"),
                }
                producer.forget_web_session(surface, account).await;
                outstanding.await;
            }
            let restarted = started(root, &site.endpoint).saved_view();
            let saved = read(&restarted, surface, now + 2_000).await;
            assert!(holds_no_reading(&saved), "{name}: {saved:?}");

            let live = read(&producer, surface, now + 3_000).await.unwrap();
            let restarted = started(root, &site.endpoint).saved_view();
            let saved = read(&restarted, surface, now + 4_000).await.unwrap();
            assert!(measured(surface, &saved).is_some(), "{name}: {saved}");
            assert_eq!(
                measured(surface, &saved),
                measured(surface, &live),
                "{name}: {saved}"
            );
            site.server.abort();
        }
    }

    #[tokio::test]
    async fn an_answer_without_an_email_leaves_the_muse_reading() {
        for (answer, stays) in [(NO_EMAIL, true), (401, false)] {
            let site = site().await;
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            paste(root, Surface::Muse, "fixture-first");
            let now = a_while_ago();
            let producer = started(root, &site.endpoint);
            let live = read(&producer, Surface::Muse, now).await.unwrap();
            site.answer.store(answer, Ordering::SeqCst);
            let failing = read(&producer, Surface::Muse, now + 1_000).await.unwrap();
            assert_eq!(failing["status"] == "cached", stays, "{failing}");
            let restarted = started(root, &site.endpoint).saved_view();
            let saved = read(&restarted, Surface::Muse, now + 2_000).await;
            if stays {
                let saved = saved.expect("the reading stays");
                let value = measured(Surface::Muse, &live);
                assert!(value.is_some(), "{live}");
                assert_eq!(measured(Surface::Muse, &saved), value, "{saved}");
                assert_eq!(sampled(&saved), sampled(&live), "{saved}");
            } else {
                assert!(holds_no_reading(&saved), "{saved:?}");
            }
            site.server.abort();
        }
    }

    #[tokio::test]
    async fn a_removed_sessions_reading_is_gone_for_good() {
        for surface in PASTED {
            let name = surface.as_str();
            let site = site().await;
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            paste(root, surface, "fixture-first");
            let now = a_while_ago();
            let producer = started(root, &site.endpoint);
            read(&producer, surface, now).await.unwrap();
            let account = (surface == Surface::OpencodeWallet).then_some("opencode-go:usage");
            producer.forget_web_session(surface, account).await;
            site.answer.store(503, Ordering::SeqCst);
            let failing = read(&producer, surface, now + 1_000).await;
            assert!(holds_no_reading(&failing), "{name}: {failing:?}");
            for restart in 1..=2 {
                let restarted = started(root, &site.endpoint).saved_view();
                let saved = read(&restarted, surface, now + 2_000).await;
                assert!(holds_no_reading(&saved), "{name} {restart}: {saved:?}");
            }
            site.server.abort();
        }
    }

    #[tokio::test]
    async fn a_pasted_sessions_last_reading_survives_a_dashboard_restart() {
        let Site {
            answer: provider,
            hits,
            endpoint,
            server,
            ..
        } = site().await;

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
