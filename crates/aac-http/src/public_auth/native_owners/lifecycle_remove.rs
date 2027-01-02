use super::{
    NativeOwners, lifecycle_antigravity as antigravity,
    lifecycle_codex::{self as codex, RemoveError},
    lifecycle_keys::{KeyStore, key_binding, key_id},
    lifecycle_label::{SaveError, claim_registry_async, save_registry},
};
use crate::{
    account_reads::public_account_id,
    account_usage::{
        producer,
        sources::{self, Credential, Source},
    },
    key_lifecycle::{self, Effect, Workflow},
    public_auth::{
        self, DashboardAccess, Method, Reply, Request, error, lifecycle, response, storage,
    },
};
use aac_core::Cause;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};

pub(super) fn route<'a>(method: &Method, path: &'a str) -> Option<&'a str> {
    if !matches!(*method, Method::POST | Method::OPTIONS) {
        return None;
    }
    let id = path
        .strip_prefix("/api/accounts/")?
        .strip_suffix("/remove")?;
    (!id.is_empty() && !id.contains('/')).then_some(id)
}

#[derive(Clone, Copy, Debug)]
enum Refusal {
    Missing,
    Stale,
    Running,
    Failed,
}
impl Refusal {
    fn reply(self) -> Reply {
        match self {
            Self::Missing => error(404, "unknown_account", "That account was not found."),
            Self::Stale => error(
                409,
                "confirmation_stale",
                "The account changed. Review it again.",
            ),
            Self::Running => error(
                409,
                "signin_running",
                "A sign-in for this account is running.",
            ),
            Self::Failed => error(
                500,
                "remove_failed",
                "The account could not be removed safely. Nothing was changed.",
            ),
        }
    }
}

fn remove_effects(source: &Source, computer: &str) -> Vec<String> {
    if key_id(source).is_some() {
        let mut effects = vec![format!("The stored key is deleted from {computer}.")];
        if source.provider == "opencode-go" {
            effects.push("Its pasted wallet session, if any, is deleted.".to_owned());
        }
        return effects;
    }
    if source.provider == "opencode-go"
        && matches!(source.credential, Credential::Discover)
        && producer::recheck::discovered_key_id(&source.id).is_some()
    {
        return vec![
            "The dashboard hides this discovered key and stops reading it.".to_owned(),
            format!("The key saved by the other app on {computer} is not changed or deleted."),
            "Its pasted wallet session, if any, is deleted.".to_owned(),
        ];
    }
    if source.provider == "opencode-go" && matches!(source.credential, Credential::Discover) {
        return vec![
            "It stops reading every stored key no account names.".to_owned(),
            "No stored key is deleted.".to_owned(),
        ];
    }
    if source.provider == "antigravity" && matches!(source.credential, Credential::Discover) {
        return vec![
            format!(
                "Every Antigravity account found on {computer} that no saved copy holds leaves the page."
            ),
            format!("No Antigravity sign-in on {computer} is changed or deleted."),
        ];
    }
    vec![
        "The account is no longer read by the dashboard.".to_owned(),
        format!("Its sign-in on {computer} is not changed."),
    ]
}

pub(super) async fn handle(native: &NativeOwners, raw_id: &str, request: Request) -> Reply {
    if request.method() == Method::OPTIONS {
        return lifecycle::options("POST", "4");
    }
    let session = request
        .extensions()
        .get::<DashboardAccess>()
        .and_then(|access| access.session_id.as_deref())
        .unwrap_or_default()
        .to_owned();
    let body = match lifecycle::destructive_body(request).await {
        Ok(body) => body,
        Err(reply) => return reply,
    };
    let offered = body
        .get("confirmationToken")
        .and_then(Value::as_str)
        .filter(|token| {
            token.len() == 43
                && token
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        });
    if !body.is_empty()
        && (offered.is_none()
            || body
                .keys()
                .any(|key| !matches!(key.as_str(), "confirmationToken" | "confirm"))
            || body.get("confirm").is_some_and(|value| {
                value
                    .as_str()
                    .is_none_or(|s| s.encode_utf16().count() > 320)
            }))
    {
        return lifecycle::invalid_action_body();
    }
    let Some(id) = public_auth::decode_component(raw_id).filter(|id| public_account_id(&json!(id)))
    else {
        return error(400, "invalid_account", "That account id is not valid.");
    };
    if let Some(profile) = id.strip_prefix("claude:") {
        return super::lifecycle_trash::remove_claude(
            native,
            profile,
            &session,
            offered,
            body.get("confirm").and_then(Value::as_str),
        )
        .await;
    }
    let root = native.agents.root().to_owned();
    if let Some(profile) = id
        .strip_prefix("codex:")
        .map(SavedProfile::Codex)
        .or_else(|| {
            id.strip_prefix("antigravity:profile:")
                .map(SavedProfile::Antigravity)
        })
    {
        return remove_saved(native, &id, profile, &session, offered).await;
    }
    if !sources::is_additional_account_id(&id)
        && producer::recheck::discovered_key_id(&id).is_none()
    {
        return missing(offered);
    }
    let resolved = match &native.usage {
        Some(usage) => usage.producer.lookup_recheck(&id).await,
        None => producer::recheck::lookup(root, &id).await,
    };
    let source = match resolved {
        Ok(Some(row)) => row.source,
        Ok(None) => return missing(offered),
        Err(_) => {
            return error(
                500,
                "registry_unavailable",
                "Account list could not be read safely.",
            );
        }
    };
    if running(native, &id) {
        return Refusal::Running.reply();
    }
    let fingerprint=storage::sha(&json!({
        "id":source.id,"platform":source.platform,"sshHost":source.ssh_host,"credential":source.credential
    }).to_string());
    let (_, computer) = producer::source_host(&source.platform, source.ssh_host.as_deref());
    let effects = remove_effects(&source, &computer);
    let effects: Vec<&str> = effects.iter().map(String::as_str).collect();
    if let Some(reply) = approve(
        native,
        Review {
            subject: &id,
            session: &session,
            fingerprint: &fingerprint,
            token: offered,
            effects: &effects,
        },
    ) {
        return reply;
    }
    match remove_in_turn(native, source).await {
        Ok(()) => removed_reply(),
        Err(refusal) => refusal.reply(),
    }
}

async fn remove_in_turn(native: &NativeOwners, source: Source) -> Result<(), Refusal> {
    let provider = source.provider.clone();
    let native = native.clone();
    let removal = tokio::spawn(async move {
        native
            .queues
            .run(&format!("key:{}", source.provider), async {
                if running(&native, &source.id) {
                    return Err(Refusal::Running);
                }
                remove(&native, &source).await?;
                native.removed(&source.id).await;
                Ok(())
            })
            .await
    });
    match removal.await {
        Ok(Ok(answer)) => answer,
        Ok(Err(failure)) => Err(removal_failed(
            &provider,
            "the queue that carries this removal refused it",
            Some(failure.cause),
        )),
        Err(_) => Err(removal_failed(
            &provider,
            "the task that removes the account ended early",
            None,
        )),
    }
}

fn missing(token: Option<&str>) -> Reply {
    if token.is_some() {
        Refusal::Stale
    } else {
        Refusal::Missing
    }
    .reply()
}

#[derive(Clone, Copy)]
enum SavedProfile<'a> {
    Codex(&'a str),
    Antigravity(&'a str),
}

async fn remove_saved(
    native: &NativeOwners,
    id: &str,
    profile: SavedProfile<'_>,
    session: &str,
    token: Option<&str>,
) -> Reply {
    let step3_codex = if matches!(profile, SavedProfile::Codex(_)) {
        let root = native.agents.root().to_owned();
        tokio::task::spawn_blocking(move || codex::step3_state(&root) == codex::Step3State::Active)
            .await
            .unwrap_or(false)
    } else {
        false
    };
    let (is_codex, name, effects): (bool, &str, &[&str]) = match profile {
        SavedProfile::Codex(name) if step3_codex => (
            true,
            name,
            &[
                "The account is unpinned and removed from the dashboard.",
                "Its T3 Codex sign-ins on your computers are not changed.",
                "Any earlier quarantined copy stays in disabled-rollback and comes back on --logins-restore.",
            ],
        ),
        SavedProfile::Codex(name) => (
            true,
            name,
            &[
                "The saved Codex login of this profile is deleted from Ubuntu.",
                "The live Codex login and the other profiles are not changed.",
            ],
        ),
        SavedProfile::Antigravity(name) => (
            false,
            name,
            &[
                "The saved Antigravity login of this profile is deleted from Ubuntu.",
                "The live Antigravity login, its history and the other profiles are not changed.",
            ],
        ),
    };
    let provider = if is_codex { "codex" } else { "antigravity" };
    let name = name.to_owned();
    let (owner, reviewed_name, subject) = (native.clone(), name.clone(), id.to_owned());
    let fingerprint = match tokio::task::spawn_blocking(move || {
        if is_codex {
            codex::review(
                owner.agents.root(),
                &reviewed_name,
                running(&owner, &subject),
            )
        } else {
            antigravity::review(&owner, &reviewed_name)
        }
    })
    .await
    {
        Ok(Ok(fingerprint)) => fingerprint,
        Ok(Err(reason)) => return saved_error(reason, token.is_some(), provider),
        Err(_) => {
            return removal_failed(
                provider,
                "the task that reviews the saved login ended early",
                None,
            )
            .reply();
        }
    };
    if let Some(reply) = approve(
        native,
        Review {
            subject: id,
            session,
            fingerprint: &fingerprint,
            token,
            effects,
        },
    ) {
        return reply;
    }
    if running(native, id) {
        return Refusal::Running.reply();
    }
    let owner = native.clone();
    match tokio::task::spawn_blocking(move || {
        if is_codex {
            codex::remove(owner.agents.root(), &owner.owners, &name, &fingerprint)
        } else {
            antigravity::remove(&owner, &name, &fingerprint)
        }
    })
    .await
    {
        Ok(Ok(())) => {
            native.removed(id).await;
            removed_reply()
        }
        Ok(Err(reason)) => saved_error(reason, true, provider),
        Err(_) => removal_failed(
            provider,
            "the task that deletes the saved login ended early",
            None,
        )
        .reply(),
    }
}

fn removed_reply() -> Reply {
    super::no_store(response(
        200,
        json!({"removed":true,"trashId":null,"purgeAfter":null}),
    ))
}

struct Review<'a> {
    subject: &'a str,
    session: &'a str,
    fingerprint: &'a str,
    token: Option<&'a str>,
    effects: &'a [&'a str],
}

fn approve(native: &NativeOwners, review: Review<'_>) -> Option<Reply> {
    let Some(approvals) = &native.trash else {
        return Some(Refusal::Failed.reply());
    };
    if let Some(token) = review.token {
        return approvals
            .approval(
                "consume",
                "remove",
                review.subject,
                review.session,
                review.fingerprint,
                token,
            )
            .is_none_or(|receipt| receipt["consumed"] != true)
            .then(|| Refusal::Stale.reply());
    }
    let Ok(bytes) = storage::random::<32>() else {
        return Some(Refusal::Failed.reply());
    };
    let token = URL_SAFE_NO_PAD.encode(bytes);
    let expires = approvals
        .approval(
            "issue",
            "remove",
            review.subject,
            review.session,
            review.fingerprint,
            &token,
        )
        .and_then(|receipt| receipt["expiresAtMs"].as_i64())
        .and_then(storage::iso);
    Some(match expires {
        Some(expires) => super::no_store(response(
            200,
            json!({
                "confirmation":{"token":token,"expiresAt":expires,"effects":review.effects}
            }),
        )),
        None => Refusal::Failed.reply(),
    })
}

fn remove_rollback_failed_message(state: codex::RemoveRollbackState) -> &'static str {
    match state {
        codex::RemoveRollbackState::Unpinned => {
            "The removal failed and the account is still in the list without a pin. Reload to check the Codex accounts."
        }
        codex::RemoveRollbackState::Restored => {
            "The removal failed and the account stayed in the list and pinned. Reload to check the Codex accounts."
        }
        codex::RemoveRollbackState::Unknown => {
            "The removal failed and whether the account is pinned could not be checked afterwards. Reload to check the Codex accounts."
        }
    }
}

fn saved_login_step(commit: bool) -> &'static str {
    if commit {
        "deleting the saved login"
    } else {
        "checking the saved login"
    }
}

fn saved_error(reason: RemoveError, commit: bool, provider: &str) -> Reply {
    let (code, message) = match reason {
        RemoveError::Missing if !commit => return Refusal::Missing.reply(),
        RemoveError::Missing | RemoveError::Stale => return Refusal::Stale.reply(),
        RemoveError::Failed => {
            return removal_failed(provider, saved_login_step(commit), None).reply();
        }
        RemoveError::Stopped(cause) => {
            return removal_failed(provider, saved_login_step(commit), Some(cause)).reply();
        }
        RemoveError::RollbackFailed(state, cause) => {
            removal_failed(provider, "putting the saved login back", cause);
            return super::rollback_failed(state.word(), remove_rollback_failed_message(state));
        }
        RemoveError::Running => return Refusal::Running.reply(),
        RemoveError::Active => (
            "account_active",
            "This is the live login on its computer, so it cannot be removed.",
        ),
        RemoveError::Default => (
            "account_default",
            "This is the default account. Make another account the default first.",
        ),
        RemoveError::Last => ("last_account", "This is the last account of this provider."),
        RemoveError::Busy => (
            "activation_running",
            "Another change to these saved logins is running. Wait for it to finish.",
        ),
    };
    error(409, code, message)
}

pub(super) fn running(native: &NativeOwners, id: &str) -> bool {
    native.lifecycle_jobs.as_ref().is_some_and(|jobs| {
        jobs.running(false)
            .iter()
            .any(|job| job.account_id.as_deref() == Some(id))
    })
}

struct Failed {
    refusal: Refusal,
    step: &'static str,
    cause: Option<Cause>,
}

impl Failed {
    fn of(refusal: Refusal) -> Self {
        Self {
            refusal,
            step: "the removal",
            cause: None,
        }
    }

    fn at(step: &'static str) -> Self {
        Self::because(step, None)
    }

    fn because(step: &'static str, cause: Option<Cause>) -> Self {
        Self {
            refusal: Refusal::Failed,
            step,
            cause,
        }
    }

    fn from_save(step: &'static str, error: SaveError) -> Self {
        Self::because(
            step,
            match error {
                SaveError::Busy => Some(Cause::Busy),
                SaveError::Stopped(cause) => Some(cause),
                SaveError::Missing | SaveError::Write => None,
            },
        )
    }
}

fn removal_failed(provider: &str, step: &'static str, cause: Option<Cause>) -> Refusal {
    match cause {
        Some(cause) => tracing::warn!(provider, step, ?cause, "the removal failed"),
        None => tracing::warn!(provider, step, "the removal failed"),
    }
    Refusal::Failed
}

async fn remove(native: &NativeOwners, source: &Source) -> Result<(), Refusal> {
    match remove_inner(native, source).await {
        Ok(()) => Ok(()),
        Err(failed) => {
            if matches!(failed.refusal, Refusal::Failed) {
                Err(removal_failed(&source.provider, failed.step, failed.cause))
            } else {
                Err(failed.refusal)
            }
        }
    }
}

async fn remove_inner(native: &NativeOwners, source: &Source) -> Result<(), Failed> {
    let key = key_id(source);
    if key.is_some() && !KeyStore::configured(source) {
        return Err(Failed::at("the key folder is not set up for this account"));
    }
    if source.provider == "opencode-go"
        && matches!(source.credential, Credential::Discover)
        && let Some(parent_id) = producer::recheck::discovered_key_id(&source.id)
    {
        let digest = source
            .id
            .rsplit_once(':')
            .map(|(_, digest)| digest)
            .ok_or_else(|| Failed::at("the discovered account has no key id"))?;
        let slot_id = format!("opencode-go:acct:{digest}");
        let root = native.agents.root();
        let (writer, mut entries) = claim_registry_async(root, &native.owners)
            .await
            .map_err(|error| Failed::from_save("claiming the account list", error))?;
        if !entries.iter().any(|entry| {
            entry.id == parent_id
                && entry.provider == "opencode-go"
                && matches!(entry.credential, Credential::Discover)
        }) {
            return Err(Failed::of(Refusal::Stale));
        }
        if let Some(position) = entries.iter().position(|entry| entry.id == slot_id) {
            if sources::discovered_key_metadata(&entries[position]).is_none() {
                return Err(Failed::of(Refusal::Stale));
            }
            entries[position].label = None;
            entries[position].email = None;
            entries[position].discovered_key = Some("hidden".into());
        } else {
            if entries.len() >= 64
                || entries
                    .iter()
                    .filter(|entry| entry.provider == "opencode-go")
                    .count()
                    >= 16
            {
                return Err(Failed::at("the account list has no room for this account"));
            }
            entries.push(Source {
                id: slot_id,
                provider: "opencode-go".into(),
                platform: "ubuntu".into(),
                ssh_host: None,
                label: None,
                email: None,
                credential: Credential::AacKey {
                    key_id: digest.to_owned(),
                },
                created_at: None,
                created_by: None,
                discovered_key: Some("hidden".into()),
            });
        }
        save_registry(&writer, &entries)
            .map_err(|error| Failed::from_save("saving the account list", error))?;
        forget_wallet_session(native, &source.id);
        return Ok(());
    }
    let store = KeyStore { native, source };
    let root = native.agents.root();
    let (writer, entries) = claim_registry_async(root, &native.owners)
        .await
        .map_err(|error| Failed::from_save("claiming the account list", error))?;
    let mut remaining = entries.clone();
    let position = remaining
        .iter()
        .position(|entry| key_binding(entry, source))
        .ok_or_else(|| Failed::of(Refusal::Stale))?;
    remaining.remove(position);
    key_lifecycle::run(Workflow::Remove, |step| {
        let (store, writer, entries, remaining) = (&store, &writer, &entries, &remaining);
        async move {
            match step {
                Effect::Unpublish => save_registry(writer, remaining)
                    .map_err(|error| Failed::from_save("saving the account list", error))?,
                Effect::Discard => {
                    if let Some(key) = key {
                        store.delete(key).await.map_err(|failure| {
                            Failed::because("deleting the stored key", failure.cause())
                        })?;
                    }
                }
                Effect::Publish => save_registry(writer, entries)
                    .map_err(|error| Failed::from_save("saving the account list", error))?,
                Effect::Store | Effect::Probe => {
                    return Err(Failed::at("a step a removal does not take"));
                }
            }
            Ok(true)
        }
    })
    .await?;
    if source.provider == "opencode-go" && key.is_some() {
        forget_wallet_session(native, &source.id);
    }
    Ok(())
}

fn forget_wallet_session(native: &NativeOwners, account: &str) {
    use aac_files::web_session::{Surface, delete_for_account_with_owners};
    if delete_for_account_with_owners(
        &native.owners,
        native.agents.root(),
        Surface::OpencodeWallet,
        account,
    )
    .is_err()
    {
        tracing::warn!(
            account,
            "The removed account's wallet session could not be deleted"
        );
    }
    if let Some(usage) = &native.usage {
        usage
            .producer
            .clear_web_session_cache(Surface::OpencodeWallet, Some(account));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::{NativeOwners, Refusal, remove, remove_effects};
    use crate::account_usage::sources::{self, Credential, Source};
    use crate::public_auth::{DashboardAccess, DashboardPrincipal, Method, Request};
    use aac_files::web_session::{self, PasteOptions, Surface};
    use std::path::Path;

    async fn start_native(root: &Path) -> (NativeOwners, super::super::Jobs) {
        use crate::public_auth::{DashboardEvents, HubCache};
        NativeOwners::start(
            root.to_path_buf(),
            super::super::Groups {
                writes: true,
                lifecycle: true,
                ..Default::default()
            },
            HubCache::default(),
            DashboardEvents(tokio::sync::broadcast::channel(4).0),
            Default::default(),
            std::sync::Arc::new(crate::agent_transport::Agents::with_default(
                root.to_path_buf(),
                true,
            )),
        )
        .unwrap()
    }

    fn named_key(platform: &str, ssh_host: Option<&str>) -> Source {
        Source {
            id: "opencode-go:acct:52f3251b".to_owned(),
            provider: "opencode-go".to_owned(),
            platform: platform.to_owned(),
            ssh_host: ssh_host.map(str::to_owned),
            label: Some("Work key".to_owned()),
            email: None,
            credential: Credential::AacKey {
                key_id: "52f3251b".to_owned(),
            },
            created_at: Some("2026-11-20T00:00:00.000Z".to_owned()),
            created_by: Some("dashboard".to_owned()),
            discovered_key: None,
        }
    }

    fn save_wallet(native: &NativeOwners, root: &Path, account: &str) {
        let mut parsed = web_session::parse_pasted(
            Surface::OpencodeWallet,
            "auth=fixture-wallet-cookie",
            &PasteOptions {
                workspace_id: Some("wrk_fixture123".into()),
                ..Default::default()
            },
            "2026-11-26T12:00:00Z",
        )
        .unwrap();
        parsed.meta.account_id = Some(account.to_owned());
        web_session::save_with_owners(&native.owners, root, Surface::OpencodeWallet, &parsed)
            .unwrap();
    }

    fn wallet_kept(root: &Path, account: &str) -> bool {
        web_session::load_for_account(root, Surface::OpencodeWallet, account)
            .unwrap()
            .is_some()
    }

    fn access(secure: bool, origin_present: bool) -> DashboardAccess {
        DashboardAccess {
            auth_enabled: true,
            principal: DashboardPrincipal::Browser {
                username: "fixture".into(),
            },
            secure_transport: secure,
            plain_transport: false,
            trusted_peer: false,
            same_origin: true,
            origin_present,
            local_access: true,
            session_id: Some("fixture-session".into()),
            credential_transport: if secure { "loopback" } else { "plain" },
            direct_loopback: secure,
            lan_proxy: false,
            client_address: Some("192.168.1.50".into()),
        }
    }

    fn removal(access: DashboardAccess) -> Request {
        removal_with(access, "{}")
    }

    fn removal_with(access: DashboardAccess, body: &str) -> Request {
        Request::builder()
            .method(Method::POST)
            .uri("/api/accounts/opencode-go:acct:52f3251b/remove")
            .header(axum::http::header::CONTENT_TYPE, "application/json")
            .header(axum::http::header::CONTENT_LENGTH, body.len())
            .extension(access)
            .body(axum::body::Body::from(body.to_owned()))
            .unwrap()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_removal_needs_a_secure_hop_and_a_present_origin() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let (native, jobs) = start_native(&root).await;
        for (secure, origin_present, code) in [
            (false, true, "secure_transport_required"),
            (true, false, "origin_required"),
        ] {
            let reply = super::handle(
                &native,
                "opencode-go:acct:52f3251b",
                removal(access(secure, origin_present)),
            )
            .await;
            assert_eq!(
                reply.status(),
                403,
                "secure={secure} origin_present={origin_present}"
            );
            let body: serde_json::Value = serde_json::from_slice(
                &axum::body::to_bytes(reply.into_body(), 4096).await.unwrap(),
            )
            .unwrap();
            assert_eq!(body["code"], code);
        }
        assert!(
            !listed(&root, "opencode-go:acct:52f3251b"),
            "a refused removal leaves the registry untouched"
        );
        jobs.stop().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_trusted_plain_hop_removes_as_the_loopback_hop_does() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let (native, jobs) = start_native(&root).await;
        let trusted_plain = DashboardAccess {
            plain_transport: true,
            trusted_peer: true,
            credential_transport: "plain",
            direct_loopback: false,
            ..access(true, true)
        };
        let reply =
            super::handle(&native, "opencode-go:acct:52f3251b", removal(trusted_plain)).await;
        assert_eq!(reply.status(), 404, "the trusted plain hop was not refused");
        let body: serde_json::Value =
            serde_json::from_slice(&axum::body::to_bytes(reply.into_body(), 4096).await.unwrap())
                .unwrap();
        assert_eq!(body["code"], "unknown_account");
        jobs.stop().await;
    }

    fn listed(root: &Path, id: &str) -> bool {
        match sources::read_registry(root).unwrap() {
            sources::Sources::V2(rows) => rows.iter().any(|row| row.id == id),
            sources::Sources::Legacy => false,
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_removed_account_stays_away_when_its_list_breaks_before_the_next_reading() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let (native, jobs) = start_native(&root).await;
        let going = named_key("ubuntu", None);
        let staying = Source {
            id: "opencode-go:acct:aaaaaaaa".into(),
            credential: Credential::AacKey {
                key_id: "aaaaaaaa".into(),
            },
            ..named_key("ubuntu", None)
        };
        let (writer, _) = super::claim_registry_async(&root, &native.owners)
            .await
            .unwrap();
        super::save_registry(&writer, &[going.clone(), staying.clone()]).unwrap();
        drop(writer);
        let kept = || {
            sources::listed(&root).known().map(|list| {
                list.sources
                    .into_iter()
                    .map(|row| row.id)
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(kept(), Some(vec![going.id.clone(), staying.id.clone()]));

        let mut body = "{}".to_owned();
        for step in ["confirmation", "removed"] {
            let reply =
                super::handle(&native, &going.id, removal_with(access(true, true), &body)).await;
            assert_eq!(reply.status(), 200);
            let answer: serde_json::Value = serde_json::from_slice(
                &axum::body::to_bytes(reply.into_body(), 4096).await.unwrap(),
            )
            .unwrap();
            assert!(!answer[step].is_null(), "{answer}");
            body = serde_json::json!({"confirmationToken": answer["confirmation"]["token"]})
                .to_string();
        }
        std::fs::write(root.join("account-usage-accounts.json"), b"half a file").unwrap();
        assert_eq!(kept(), Some(vec![staying.id]));
        jobs.stop().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_removal_never_acts_on_a_kept_account_list() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let (native, jobs) = start_native(&root).await;
        let account = named_key("ubuntu", None);
        let (writer, _) = super::claim_registry_async(&root, &native.owners)
            .await
            .unwrap();
        super::save_registry(&writer, std::slice::from_ref(&account)).unwrap();
        drop(writer);
        assert_eq!(sources::listed(&root).known().unwrap().sources.len(), 1);
        let ask = || super::handle(&native, &account.id, removal(access(true, true)));
        assert_eq!(ask().await.status(), 200);
        let file = root.join("account-usage-accounts.json");
        std::fs::write(&file, b"half a file").unwrap();
        assert_eq!(sources::listed(&root).known().unwrap().sources.len(), 1);
        assert_eq!(ask().await.status(), 500);
        assert_eq!(std::fs::read(&file).unwrap(), b"half a file");
        jobs.stop().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_removal_keeps_the_wallet_session_and_a_committed_one_deletes_it() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let (native, jobs) = start_native(&root).await;
        let account = "opencode-go:acct:52f3251b";

        let remote = named_key("mac", Some("fixture-mac"));
        let (writer, _) = super::claim_registry_async(&root, &native.owners)
            .await
            .unwrap();
        super::save_registry(&writer, std::slice::from_ref(&remote)).unwrap();
        drop(writer);
        save_wallet(&native, &root, account);
        assert!(matches!(
            remove(&native, &remote).await,
            Err(Refusal::Failed)
        ));
        assert!(
            listed(&root, account),
            "the compensated removal keeps the account"
        );
        assert!(wallet_kept(&root, account), "and its wallet session");

        let reviewed = named_key("ubuntu", None);
        assert!(matches!(
            remove(&native, &reviewed).await,
            Err(Refusal::Stale)
        ));
        assert!(wallet_kept(&root, account));

        let (writer, _) = super::claim_registry_async(&root, &native.owners)
            .await
            .unwrap();
        super::save_registry(&writer, std::slice::from_ref(&reviewed)).unwrap();
        drop(writer);
        remove(&native, &reviewed).await.unwrap();
        assert!(!listed(&root, account));
        assert!(!wallet_kept(&root, account));
        jobs.stop().await;
    }

    fn key_file(root: &Path) -> std::path::PathBuf {
        root.join("account-usage/keys/opencode-go-52f3251b.json")
    }

    fn hold_key_folder(
        root: &Path,
        owners: &aac_files::registry::Owners,
        name: &str,
    ) -> aac_files::OwnedStore {
        let rows = aac_files::registry::rows().unwrap();
        aac_files::wait_while_busy(std::time::Duration::from_secs(30), || {
            owners.claim(rows, "account-keys", root, Some(name))
        })
        .unwrap()
    }

    fn save_key(root: &Path, owners: &aac_files::registry::Owners) {
        hold_key_folder(root, owners, "opencode-go-52f3251b.json")
            .replace_settings(
                br#"{"version":1,"provider":"opencode-go","keyId":"52f3251b","secret":"sk-fixture-0000","fingerprint":"fixture","last4":"0000","createdAt":"2026-11-20T00:00:00Z"}"#,
            )
            .unwrap();
    }

    async fn ready_root(root: &Path, native: &NativeOwners) {
        let account = "opencode-go:acct:52f3251b";
        let reviewed = named_key("ubuntu", None);
        let (writer, _) = super::claim_registry_async(root, &native.owners)
            .await
            .unwrap();
        super::save_registry(&writer, std::slice::from_ref(&reviewed)).unwrap();
        drop(writer);
        save_wallet(native, root, account);
        save_key(root, &native.owners);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_removal_waits_for_a_busy_key_folder_and_goes_through() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let (native, jobs) = start_native(&root).await;
        let account = "opencode-go:acct:52f3251b";
        ready_root(&root, &native).await;
        assert!(key_file(&root).exists(), "the key is stored first");

        let held = hold_key_folder(&root, &native.owners, "opencode-go-00000000.json");
        let releaser = tokio::task::spawn_blocking(move || {
            std::thread::sleep(std::time::Duration::from_millis(200));
            drop(held);
        });
        remove(&native, &named_key("ubuntu", None)).await.unwrap();
        releaser.await.unwrap();

        assert!(!listed(&root, account), "the account is gone");
        assert!(!key_file(&root).exists(), "and its key");
        assert!(!wallet_kept(&root, account), "and its wallet session");
        jobs.stop().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_removal_held_past_the_wait_fails_and_changes_nothing() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let (native, jobs) = start_native(&root).await;
        let account = "opencode-go:acct:52f3251b";
        ready_root(&root, &native).await;

        let held = hold_key_folder(&root, &native.owners, "opencode-go-00000000.json");
        let started = std::time::Instant::now();
        let answer = remove(&native, &named_key("ubuntu", None)).await;
        let waited = started.elapsed();
        drop(held);

        assert!(matches!(answer, Err(Refusal::Failed)), "{answer:?}");
        assert!(
            waited >= aac_files::BUSY_WAIT,
            "the removal waited the whole limit, {waited:?}"
        );
        assert!(listed(&root, account), "the account stays in the list");
        assert!(key_file(&root).exists(), "and its key");
        assert!(wallet_kept(&root, account), "and its wallet session");
        jobs.stop().await;
    }

    struct CaptureWriter(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for CaptureWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().expect("removal log").extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    struct Capture(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Capture {
        type Writer = CaptureWriter;

        fn make_writer(&'a self) -> Self::Writer {
            CaptureWriter(self.0.clone())
        }
    }

    type LogBuffer = std::sync::Arc<std::sync::Mutex<Vec<u8>>>;

    fn removal_log() -> (tracing::subscriber::DefaultGuard, LogBuffer) {
        let buffer = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::fmt()
            .with_writer(Capture(buffer.clone()))
            .with_ansi(false)
            .with_max_level(tracing::Level::WARN)
            .finish();
        (tracing::subscriber::set_default(subscriber), buffer)
    }

    fn logged_here(buffer: &LogBuffer) -> String {
        String::from_utf8_lossy(&buffer.lock().expect("removal log")).to_string()
    }

    #[tokio::test]
    async fn a_failed_removal_names_its_reason_in_the_log_and_no_key() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let (native, jobs) = start_native(&root).await;
        ready_root(&root, &native).await;
        let held = hold_key_folder(&root, &native.owners, "opencode-go-00000000.json");

        let (_own, log) = removal_log();
        let answer = remove(&native, &named_key("ubuntu", None)).await;
        drop(held);
        assert!(matches!(answer, Err(Refusal::Failed)));

        let text = logged_here(&log);
        assert!(
            !text.contains("a removed account's stored key was left in place"),
            "the removal writes one line, and that line is not a second one: {text}"
        );
        let of_the_removal: Vec<&str> = text
            .lines()
            .filter(|line| line.contains("the removal failed"))
            .collect();
        assert_eq!(
            of_the_removal.len(),
            1,
            "exactly one line of the removal, in its own window: {text}"
        );
        assert!(
            of_the_removal[0].contains("Busy"),
            "the line names what stopped the claim, {text}"
        );
        assert!(!text.contains("52f3251b"), "no key in the log, {text}");
        assert!(
            !text.contains("opencode-go:acct"),
            "no account in the log, {text}"
        );
        jobs.stop().await;
    }

    #[tokio::test]
    async fn r1_a_removal_refused_for_a_busy_account_list_names_its_reason() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let (native, jobs) = start_native(&root).await;
        ready_root(&root, &native).await;
        let held = native
            .owners
            .claim(
                aac_files::registry::rows().unwrap(),
                "account-registry",
                &root,
                None,
            )
            .unwrap();

        let (_own, log) = removal_log();
        let started = std::time::Instant::now();
        let answer = remove(&native, &named_key("ubuntu", None)).await;
        let waited = started.elapsed();
        drop(held);
        let text = logged_here(&log);
        println!("R1 account list held: waited {waited:?}, answer {answer:?}, log {text:?}");
        assert!(matches!(answer, Err(Refusal::Failed)));
        let of_the_removal: Vec<&str> = text
            .lines()
            .filter(|line| line.contains("the removal failed"))
            .collect();
        assert_eq!(
            of_the_removal.len(),
            1,
            "exactly one line of the removal, in its own window: {text:?}"
        );
        assert!(
            of_the_removal[0].contains("Busy"),
            "the line names the cause: {text:?}"
        );
        jobs.stop().await;
    }

    #[tokio::test]
    async fn r1_a_removal_s_own_line_is_not_a_neighbour_s() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let (native, jobs) = start_native(&root).await;
        ready_root(&root, &native).await;
        let held = native
            .owners
            .claim(
                aac_files::registry::rows().unwrap(),
                "account-registry",
                &root,
                None,
            )
            .unwrap();

        let (_own, log) = removal_log();
        tracing::warn!(
            provider = "ubuntu",
            cause = ?aac_core::Cause::Busy,
            "the stored key folder could not be claimed"
        );
        let answer = remove(&native, &named_key("ubuntu", None)).await;
        drop(held);
        let text = logged_here(&log);
        assert!(matches!(answer, Err(Refusal::Failed)));
        assert!(
            text.contains("the stored key folder could not be claimed"),
            "the neighbour's line stands in the same window, {text}"
        );
        let of_the_removal: Vec<&str> = text
            .lines()
            .filter(|line| line.contains("the removal failed"))
            .collect();
        assert_eq!(
            of_the_removal.len(),
            1,
            "only the removal writes this line, and it writes it once: {text}"
        );
        assert!(
            of_the_removal[0].contains("Busy"),
            "and it names the cause: {text}"
        );
        jobs.stop().await;
    }

    #[tokio::test]
    async fn a_removal_the_account_list_refuses_names_the_step_and_the_cause() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let (native, jobs) = start_native(&root).await;
        ready_root(&root, &native).await;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o500)).unwrap();
        }
        #[cfg(windows)]
        {
            let list = root.join(
                aac_files::registry::row("account-registry")
                    .unwrap()
                    .file(None)
                    .unwrap(),
            );
            let mut allowed = std::fs::metadata(&list).unwrap().permissions();
            allowed.set_readonly(true);
            std::fs::set_permissions(&list, allowed).unwrap();
        }

        let (_own, log) = removal_log();
        let answer = remove(&native, &named_key("ubuntu", None)).await;
        let text = logged_here(&log);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        #[cfg(windows)]
        {
            let list = root.join(
                aac_files::registry::row("account-registry")
                    .unwrap()
                    .file(None)
                    .unwrap(),
            );
            let mut allowed = std::fs::metadata(&list).unwrap().permissions();
            allowed.set_readonly(false);
            std::fs::set_permissions(&list, allowed).unwrap();
        }
        assert!(matches!(answer, Err(Refusal::Failed)), "{answer:?}");
        println!("the account list refused: {text:?}");
        let of_the_removal: Vec<&str> = text
            .lines()
            .filter(|line| line.contains("the removal failed"))
            .collect();
        assert_eq!(
            of_the_removal.len(),
            1,
            "exactly one line of the removal, in its own window: {text:?}"
        );
        assert!(
            of_the_removal[0].contains("step="),
            "the line names the step it stopped at: {text:?}"
        );
        assert!(
            of_the_removal[0].contains("cause="),
            "and what stopped it, not a word for not knowing: {text:?}"
        );
        assert!(
            !of_the_removal[0].contains("unnamed"),
            "no unnamed left: {text:?}"
        );
        jobs.stop().await;
    }

    #[test]
    fn a_saved_login_whose_removal_failed_names_its_step() {
        let (_own, log) = removal_log();
        let reply = super::saved_error(super::codex::RemoveError::Failed, true, "codex");
        assert_eq!(reply.status(), 500, "the answer is still the failed one");
        let text = logged_here(&log);
        let of_the_removal: Vec<&str> = text
            .lines()
            .filter(|line| line.contains("the removal failed"))
            .collect();
        assert_eq!(
            of_the_removal.len(),
            1,
            "the saved login's own road leaves its line: {text:?}"
        );
        assert!(
            of_the_removal[0].contains("deleting the saved login"),
            "and names the step: {text:?}"
        );
    }

    fn source(provider: &str, credential: Credential) -> Source {
        Source {
            id: format!("{provider}:usage"),
            provider: provider.to_owned(),
            platform: "ubuntu".to_owned(),
            ssh_host: None,
            label: None,
            email: None,
            credential,
            created_at: None,
            created_by: None,
            discovered_key: None,
        }
    }

    #[test]
    fn the_discover_entry_review_stops_reading_unnamed_keys_and_deletes_none() {
        let discover = source("opencode-go", Credential::Discover);
        assert_eq!(
            remove_effects(&discover, "Ubuntu"),
            [
                "It stops reading every stored key no account names.",
                "No stored key is deleted.",
            ]
        );
        let named = source(
            "opencode-go",
            Credential::AacKey {
                key_id: "52f3251b".to_owned(),
            },
        );
        assert_eq!(
            remove_effects(&named, "Ubuntu"),
            [
                "The stored key is deleted from Ubuntu.",
                "Its pasted wallet session, if any, is deleted.",
            ]
        );
        let zai = source("zai", Credential::Discover);
        assert_eq!(
            remove_effects(&zai, "Ubuntu"),
            [
                "The account is no longer read by the dashboard.",
                "Its sign-in on Ubuntu is not changed.",
            ]
        );
    }
    #[test]
    fn r3_s3_fault_the_review_of_agys_row_says_the_other_accounts_go_too() {
        let said = remove_effects(&source("antigravity", Credential::Discover), "Ubuntu");
        assert_ne!(
            said,
            remove_effects(&source("zai", Credential::Discover), "Ubuntu"),
            "R3 S3: the review speaks of one account only: {said:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn r3_s3_what_removing_agys_row_leaves_in_the_list() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let (native, _jobs) = start_native(&root).await;
        let entry = source("antigravity", Credential::Discover);
        let (writer, _) = super::claim_registry_async(&root, &native.owners)
            .await
            .unwrap();
        super::save_registry(&writer, std::slice::from_ref(&entry)).unwrap();
        drop(writer);
        remove(&native, &entry).await.unwrap();
        let sources::Sources::V2(entries) = sources::read_registry(&root).unwrap() else {
            panic!("v2 registry");
        };
        assert!(
            entries.is_empty(),
            "the entry every T3 account's row is built from is gone: {entries:?}"
        );
    }
    #[tokio::test(flavor = "multi_thread")]
    async fn a_discovered_key_removal_hides_its_row_and_deletes_only_its_wallet_session() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let (native, jobs) = start_native(&root).await;
        let parent = source("opencode-go", Credential::Discover);
        let (writer, _) = super::claim_registry_async(&root, &native.owners)
            .await
            .unwrap();
        super::save_registry(&writer, std::slice::from_ref(&parent)).unwrap();
        drop(writer);
        let account = "opencode-go:usage:cccccccc";
        let mut discovered = source("opencode-go", Credential::Discover);
        discovered.id = account.to_owned();
        save_wallet(&native, &root, account);

        remove(&native, &discovered).await.unwrap();

        let sources::Sources::V2(entries) = sources::read_registry(&root).unwrap() else {
            panic!("v2 registry");
        };
        let hidden = entries
            .iter()
            .find(|entry| entry.id == "opencode-go:acct:cccccccc")
            .unwrap();
        assert_eq!(sources::discovered_key_hidden(hidden), Some("cccccccc"));
        assert!(!root.join("account-visibility.json").exists());
        assert!(!wallet_kept(&root, account));
        assert!(matches!(
            remove(&native, &discovered).await,
            Err(Refusal::Stale)
        ));
        jobs.stop().await;
    }

    #[test]
    fn remove_rollback_failed_messages_match_reread_state() {
        assert!(
            super::remove_rollback_failed_message(super::codex::RemoveRollbackState::Unpinned)
                .contains("still in the list without a pin")
        );
        assert!(
            super::remove_rollback_failed_message(super::codex::RemoveRollbackState::Restored)
                .contains("stayed in the list and pinned")
        );
        assert!(
            super::remove_rollback_failed_message(super::codex::RemoveRollbackState::Unknown)
                .contains("could not be checked afterwards")
        );
    }

    #[tokio::test]
    async fn remove_rollback_failed_replies_carry_the_reread_state() {
        for (state, word) in [
            (super::codex::RemoveRollbackState::Unpinned, "unpinned"),
            (super::codex::RemoveRollbackState::Restored, "restored"),
            (super::codex::RemoveRollbackState::Unknown, "unknown"),
        ] {
            let reply = super::saved_error(
                super::codex::RemoveError::RollbackFailed(state, None),
                true,
                "codex",
            );
            assert_eq!(reply.status().as_u16(), 500);
            assert_eq!(
                reply
                    .headers()
                    .get("cache-control")
                    .and_then(|value| value.to_str().ok()),
                Some("no-store")
            );
            let bytes = axum::body::to_bytes(reply.into_body(), 1 << 20)
                .await
                .unwrap();
            let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(body["code"], "rollback_failed");
            assert_eq!(body["rollbackState"], word);
            assert!(
                body["error"]
                    .as_str()
                    .is_some_and(|message| !message.is_empty())
            );
        }
    }
    async fn rev2_removal_lines(hold: &str, provider_gone: bool) -> Vec<String> {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let (_own, buffer) = removal_log();
        let (native, jobs) = start_native(&root).await;
        ready_root(&root, &native).await;
        let rows = aac_files::registry::rows().unwrap();
        let held = match hold {
            "keys" => Some(hold_key_folder(
                &root,
                &native.owners,
                "opencode-go-00000000.json",
            )),
            "list" => Some(
                native
                    .owners
                    .claim(rows, "account-registry", &root, None)
                    .unwrap(),
            ),
            _ => None,
        };
        let mut reviewed = named_key("ubuntu", None);
        if provider_gone {
            reviewed.id = "opencode-go:acct:ffffffff".into();
            reviewed.credential = Credential::AacKey {
                key_id: "ffffffff".into(),
            };
        }
        buffer.lock().unwrap().clear();
        let answer = remove(&native, &reviewed).await;
        let text = logged_here(&buffer);
        drop(held);
        jobs.stop().await;
        println!("REV2 hold {hold} answer {answer:?} log {text}");
        text.lines().map(str::to_owned).collect()
    }

    #[tokio::test]
    async fn rev2_a_removal_stopped_by_a_busy_key_folder_writes_one_line() {
        let lines = rev2_removal_lines("keys", false).await;
        assert_eq!(lines.len(), 1, "one failed removal, one line: {lines:#?}");
    }

    #[tokio::test]
    async fn rev2_a_removal_stopped_by_a_busy_key_folder_names_busy() {
        let lines = rev2_removal_lines("keys", false).await;
        let own = lines
            .iter()
            .find(|line| line.contains("the removal failed"))
            .unwrap();
        assert!(
            own.contains("Busy"),
            "the removal's own line names its cause: {own}"
        );
    }

    #[tokio::test]
    async fn rev2_a_removal_stopped_by_a_busy_account_list_writes_one_line() {
        let lines = rev2_removal_lines("list", false).await;
        assert_eq!(lines.len(), 1, "one failed removal, one line: {lines:#?}");
        assert!(lines[0].contains("Busy"), "{lines:?}");
    }

    #[tokio::test]
    async fn rev2_a_removal_of_a_changed_account_writes_no_line() {
        let lines = rev2_removal_lines("none", true).await;
        assert!(
            lines.is_empty(),
            "an answer that is not failed writes none: {lines:#?}"
        );
    }

    #[test]
    fn rev2_a_review_that_failed_does_not_say_it_was_deleting() {
        let (_own, log) = removal_log();
        let _ = super::saved_error(super::codex::RemoveError::Failed, false, "codex");
        let text = logged_here(&log);
        println!("REV2 review: {text}");
        assert!(
            !text.contains("deleting"),
            "the first click only reviews, the line names another step: {text}"
        );
    }

    #[test]
    fn rev2_a_deletion_that_failed_says_it_was_deleting() {
        let (_own, log) = removal_log();
        let _ = super::saved_error(super::codex::RemoveError::Failed, true, "codex");
        assert!(logged_here(&log).contains("deleting"));
    }

    #[test]
    fn a_saved_login_that_could_not_be_put_back_writes_its_own_line() {
        let (_own, log) = removal_log();
        let _ = super::saved_error(
            super::codex::RemoveError::RollbackFailed(
                super::codex::RemoveRollbackState::Restored,
                Some(aac_core::Cause::NotWritable),
            ),
            true,
            "codex",
        );
        let text = logged_here(&log);
        println!("REV2 put back: {text}");
        assert!(
            text.contains("putting the saved login back"),
            "a saved login that could not be put back says so: {text}"
        );
        assert!(text.contains("NotWritable"), "and why: {text}");
    }

    #[test]
    fn neighbour_a_review_that_failed_writes_no_put_back_line() {
        let (_own, log) = removal_log();
        let _ = super::saved_error(super::codex::RemoveError::Failed, false, "codex");
        let text = logged_here(&log);
        assert!(
            !text.contains("putting the saved login back"),
            "only a put back that failed says it was putting one back: {text}"
        );
    }

    async fn removal_with_the_queue(refused: bool) -> (Result<(), Refusal>, Vec<String>) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let (_own, buffer) = removal_log();
        let (native, jobs) = start_native(&root).await;
        ready_root(&root, &native).await;
        if refused {
            let _ = std::fs::remove_dir_all(root.join("run"));
            std::fs::write(root.join("run"), b"").unwrap();
        }
        buffer.lock().unwrap().clear();
        let answer = super::remove_in_turn(&native, named_key("ubuntu", None)).await;
        let lines = logged_here(&buffer).lines().map(str::to_owned).collect();
        jobs.stop().await;
        (answer, lines)
    }

    #[tokio::test]
    async fn r3_a_removal_its_queue_refused_writes_one_line() {
        let (answer, lines) = removal_with_the_queue(true).await;
        assert!(matches!(answer, Err(Refusal::Failed)), "{answer:?}");
        assert_eq!(lines.len(), 1, "one failed removal, one line: {lines:#?}");
        assert!(
            lines[0].contains("the queue that carries this removal refused it")
                && lines[0].contains("cause="),
            "{lines:?}"
        );
    }

    #[tokio::test]
    async fn r3_neighbour_a_removal_its_queue_took_writes_no_line() {
        let (answer, lines) = removal_with_the_queue(false).await;
        assert!(answer.is_ok(), "{answer:?}");
        assert!(lines.is_empty(), "{lines:#?}");
    }
}
