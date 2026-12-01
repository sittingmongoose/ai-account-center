//! Add and replace credentials through the registry lease and the native host agent.
use super::{
    NativeOwners,
    lifecycle_label::{
        claim_registry, claim_registry_async, entry_view, local_key_info, save_registry,
    },
    recheck,
};
use crate::{
    account_reads::public_account_id,
    account_usage::{
        producer,
        sources::{self, Credential, Source},
    },
    agent_transport::{MutationReply, Selector},
    key_lifecycle::{self, Effect, Workflow},
    public_auth::{
        self, DashboardAccess, Method, Reply, Request, error, lifecycle, now, response, storage,
    },
};
use aac_files::{OwnedStore, read, registry};
use serde_json::{Map, Value, json};
use std::path::Path;

#[derive(Clone, Copy)]
pub(super) enum Action {
    Add,
    Replace,
}

pub(super) fn route<'a>(method: &Method, path: &'a str) -> Option<(Action, &'a str)> {
    let tail = path.strip_prefix("/api/accounts/")?;
    match method {
        &Method::POST | &Method::OPTIONS if tail == "add" => Some((Action::Add, "")),
        &Method::PUT | &Method::OPTIONS => {
            let id = tail.strip_suffix("/key")?;
            (!id.is_empty() && !id.contains('/')).then_some((Action::Replace, id))
        }
        _ => None,
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Failure {
    InvalidBody,
    InvalidAccount,
    UnknownAccount,
    NotOwned,
    NotConfigured,
    NotImplemented,
    Registry,
    Write,
    KeyStore,
    Duplicate,
    Rejected,
    RollbackPending,
    TooMany,
    SingleAccount,
}

impl Failure {
    fn reply(self) -> Reply {
        use Failure::*;
        match self {
            InvalidBody => lifecycle::invalid_action_body(),
            InvalidAccount => error(400, "invalid_account", "That account id is not valid."),
            UnknownAccount => error(404, "unknown_account", "That account was not found."),
            NotOwned => error(
                409,
                "not_aac_owned",
                "This account reads a key saved by another app. Add a key here instead.",
            ),
            NotConfigured => error(
                409,
                "not_configured",
                "That app has no launcher on that computer.",
            ),
            NotImplemented => error(
                409,
                "not_implemented",
                "This action is not available on this server yet.",
            ),
            Registry => error(
                500,
                "registry_unavailable",
                "Account list could not be read safely.",
            ),
            Write => error(500, "write_failed", "The change could not be saved safely."),
            KeyStore => error(
                500,
                "key_store_unavailable",
                "The key could not be stored safely.",
            ),
            Duplicate => error(
                409,
                "duplicate_key",
                "That key is already saved for another account.",
            ),
            Rejected => error(
                422,
                "key_rejected",
                "The provider rejected that key. Nothing was saved.",
            ),
            RollbackPending => error(
                500,
                "key_rollback_pending",
                "The rejected account and its key were kept together. Remove that account to retry cleanup.",
            ),
            TooMany => error(
                409,
                "too_many_accounts",
                "This provider already has the most accounts allowed.",
            ),
            SingleAccount => error(
                409,
                "single_account_provider",
                "This provider supports one account in this version.",
            ),
        }
    }
}

fn secure_error() -> Reply {
    error(
        403,
        "secure_transport_required",
        "Use the secure dashboard address (HTTPS or a tunnel) for keys and sign-in codes.",
    )
}

pub(super) async fn handle(native: &NativeOwners, op: Action, id: &str, request: Request) -> Reply {
    if request.method() == Method::OPTIONS {
        return match op {
            Action::Add => lifecycle::options("POST", "4"),
            Action::Replace => lifecycle::options("PUT", "3"),
        };
    }
    let secure = request
        .extensions()
        .get::<DashboardAccess>()
        .is_some_and(|access| access.secure_transport);
    let body = match lifecycle::mutation_body(request).await {
        Ok(body) => body,
        Err(reply) => return reply,
    };
    match op {
        Action::Add => admit_add(native, secure, body).await,
        Action::Replace => {
            if !secure {
                return secure_error();
            }
            let Some(id) =
                public_auth::decode_component(id).filter(|id| public_account_id(&json!(id)))
            else {
                return Failure::InvalidAccount.reply();
            };
            let root = native.agents.root().to_owned();
            if !sources::is_additional_account_id(&id)
                && producer::recheck::discovered_key_id(&id).is_none()
            {
                let known =
                    tokio::task::spawn_blocking(move || recheck::other_account_exists(&root, &id))
                        .await
                        .unwrap_or_default();
                return if known {
                    Failure::NotOwned
                } else {
                    Failure::UnknownAccount
                }
                .reply();
            }
            let discovered = producer::recheck::discovered_key_id(&id).is_some();
            let resolved = match &native.usage {
                Some(usage) => usage.producer.lookup_recheck(&id).await,
                None => producer::recheck::lookup(root.clone(), &id).await,
            };
            let (source, adopt_from) = match resolved {
                Ok(Some(resolved))
                    if matches!(resolved.source.credential, Credential::AacKey { .. }) =>
                {
                    (resolved.source, None)
                }
                Ok(Some(resolved))
                    if discovered && matches!(resolved.source.credential, Credential::Discover) =>
                {
                    match adoption_source(&root, &id) {
                        Ok(source) => (source, Some(id.clone())),
                        Err(error) => return error.reply(),
                    }
                }
                Ok(Some(_)) => return Failure::NotOwned.reply(),
                Ok(None) => return Failure::UnknownAccount.reply(),
                Err(_) => return Failure::Registry.reply(),
            };
            let Some(secret) = body
                .get("key")
                .and_then(Value::as_str)
                .filter(|key| body.len() == 1 && valid_key(key))
            else {
                return Failure::InvalidBody.reply();
            };
            if !KeyStore::configured(&source) {
                return Failure::NotConfigured.reply();
            }
            let secret = secret.to_owned();
            let native = native.clone();
            match tokio::spawn(async move {
                native
                    .queues
                    .run(&format!("key:{}", source.provider), async {
                        let receipt =
                            replace(&native, &source, &secret, adopt_from.as_deref()).await?;
                        native.changed();
                        Ok::<_, Failure>(receipt)
                    })
                    .await
                    .map_err(|_| Failure::Write)?
            })
            .await
            {
                Ok(Ok(body)) => super::no_store(response(200, body)),
                Ok(Err(error)) => error.reply(),
                Err(_) => Failure::Write.reply(),
            }
        }
    }
}

async fn admit_add(native: &NativeOwners, secure: bool, body: Map<String, Value>) -> Reply {
    let Some(provider) = body
        .get("provider")
        .and_then(Value::as_str)
        .and_then(aac_providers::provider)
        .filter(|row| row.dashboard)
    else {
        return Failure::InvalidBody.reply();
    };
    let name = provider.id.as_str();
    if name == "antigravity" {
        return super::lifecycle_login::add_antigravity(native, &body, secure).await;
    }
    if (provider.key_store || matches!(name, "codex" | "muse")) && !secure {
        if name == "codex" {
            return super::no_store(response(
                403,
                json!({
                    "error":"Use the secure dashboard address (HTTPS or a tunnel) for keys and sign-in codes.",
                    "code":"secure_transport_required",
                    "fallback":{"kind":"terminal","host":"ubuntu","command":"codex login --device-auth"}
                }),
            ));
        }
        return secure_error();
    }
    if name == "codex" {
        return super::lifecycle_login::add_codex(native, &body).await;
    }
    if name == "claude" {
        return super::lifecycle_trash::add_claude(native, &body).await;
    }
    if provider.key_store {
        let Some(secret) = body
            .get("key")
            .and_then(Value::as_str)
            .filter(|key| valid_key(key))
        else {
            return Failure::InvalidBody.reply();
        };
        let label = match body.get("label") {
            None | Some(Value::Null) => None,
            Some(Value::String(label)) if sources::valid_label(label) => Some(label.clone()),
            _ => return Failure::InvalidBody.reply(),
        };
        if body
            .keys()
            .any(|key| !matches!(key.as_str(), "provider" | "key" | "label"))
        {
            return Failure::InvalidBody.reply();
        }
        let secret = secret.to_owned();
        let native = native.clone();
        return created(
            tokio::spawn(async move {
                native
                    .queues
                    .run(&format!("key:{name}"), async {
                        let receipt = add(&native, name, &secret, label).await?;
                        native.changed();
                        Ok(receipt)
                    })
                    .await
                    .map_err(|_| Failure::Write)?
            })
            .await,
        );
    }
    if matches!(name, "cursor" | "qwen") {
        if body.len() != 1 {
            return Failure::InvalidBody.reply();
        }
        let native = native.clone();
        return created(
            tokio::task::spawn_blocking(move || {
                let root = native.agents.root();
                let (writer, mut entries) =
                    claim_registry(root, &native.owners).map_err(|_| Failure::Write)?;
                if entries.iter().any(|entry| entry.provider == name) {
                    return Err(Failure::SingleAccount);
                }
                if entries.len() >= 64 {
                    return Err(Failure::TooMany);
                }
                let (manifest, _) = sources::legacy(Some(root));
                let mut entry = manifest
                    .into_iter()
                    .find(|entry| entry.provider == name)
                    .ok_or(Failure::Write)?;
                entry.created_at = Some(second_stamp()?);
                let mut view = entry_view(&entry, None, false, None).ok_or(Failure::Write)?;
                view["lifecycle"] = json!({"state":"pending_sign_in","jobId":null});
                entries.push(entry);
                save_registry(&writer, &entries).map_err(|_| Failure::Write)?;
                native.changed();
                Ok(json!({"account":view}))
            })
            .await,
        );
    }
    Failure::NotImplemented.reply()
}

fn created(answer: Result<Result<Value, Failure>, tokio::task::JoinError>) -> Reply {
    match answer {
        Ok(Ok(body)) => super::no_store(response(201, body)),
        Ok(Err(error)) => error.reply(),
        Err(_) => Failure::Write.reply(),
    }
}

fn valid_key(secret: &str) -> bool {
    (8..=512).contains(&secret.len()) && secret.bytes().all(|b| (0x21..=0x7e).contains(&b))
}

fn fingerprint(key: &str) -> String {
    let digest = storage::sha(key);
    format!("sha256:{}", &digest[..16])
}

fn second_stamp() -> Result<String, Failure> {
    let now = now();
    storage::iso(now - now.rem_euclid(1000))
        .map(|stamp| stamp.replace(".000Z", "Z"))
        .ok_or(Failure::Write)
}

fn random_key() -> Result<String, Failure> {
    storage::random::<4>()
        .map(|bytes| storage::hex(&bytes))
        .map_err(|_| Failure::KeyStore)
}

pub(super) fn key_id(source: &Source) -> Option<&str> {
    match &source.credential {
        Credential::AacKey { key_id } => Some(key_id),
        _ => None,
    }
}

pub(super) fn key_binding(source: &Source, reviewed: &Source) -> bool {
    source.id == reviewed.id
        && source.provider == reviewed.provider
        && source.platform == reviewed.platform
        && source.ssh_host == reviewed.ssh_host
        && source.credential == reviewed.credential
}

fn registry_entries(root: &Path) -> Result<Vec<Source>, Failure> {
    match sources::read_registry(root).map_err(|_| Failure::Registry)? {
        sources::Sources::V2(entries) => Ok(entries),
        sources::Sources::Legacy => {
            let (entries, valid) = sources::legacy(Some(root));
            valid.then_some(entries).ok_or(Failure::Registry)
        }
    }
}

fn key_receipt(secret: &str, platform: &str) -> Value {
    json!({"last4":&secret[secret.len()-4..],"fingerprint":fingerprint(secret),"storedOn":platform})
}

pub(super) struct KeyStore<'a> {
    pub(super) native: &'a NativeOwners,
    pub(super) source: &'a Source,
}

impl KeyStore<'_> {
    pub(super) fn configured(source: &Source) -> bool {
        matches!(
            (source.platform.as_str(), source.ssh_host.as_deref()),
            ("ubuntu", None) | ("ubuntu" | "mac" | "windows", Some(_))
        )
    }

    fn local_writer(&self, id: &str) -> Result<OwnedStore, Failure> {
        self.native
            .owners
            .claim(
                registry::rows().map_err(|_| Failure::KeyStore)?,
                "account-keys",
                self.native.agents.root(),
                Some(&format!("{}-{id}.json", self.source.provider)),
            )
            .map_err(|_| Failure::KeyStore)
    }

    fn duplicate(&self, secret: &str, exclude: Option<&str>) -> Result<bool, Failure> {
        if self.source.ssh_host.is_some() {
            return Ok(false); // The reference remote store publishes no fingerprint inventory.
        }
        let root = self.native.agents.root();
        let directory = root.join("account-usage/keys");
        let Ok(entries) = read::entries(&directory, 2048) else {
            return Ok(false);
        };
        let prefix = format!("{}-", self.source.provider);
        let digest = fingerprint(secret);
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(read::Listed::TooMany) => return Err(Failure::KeyStore),
                Err(read::Listed::Entry(_)) => continue,
            };
            let name = entry.file_name();
            let Some(id) = name
                .to_str()
                .and_then(|name| name.strip_prefix(&prefix))
                .and_then(|name| name.strip_suffix(".json"))
                .filter(|id| {
                    id.len() == 8
                        && id
                            .bytes()
                            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
                })
            else {
                continue;
            };
            if exclude == Some(id) {
                continue;
            }
            if local_key_info(root, self.source, id)
                .is_some_and(|value| value["fingerprint"] == digest)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    async fn put(&self, id: &str, secret: &str) -> Result<(), Failure> {
        if self.source.ssh_host.is_none() {
            let record = json!({
                "version":1,"provider":self.source.provider,"keyId":id,"secret":secret,
                "fingerprint":fingerprint(secret),"last4":&secret[secret.len()-4..],"createdAt":second_stamp()?
            });
            let mut bytes = record.to_string().into_bytes();
            bytes.push(b'\n');
            return self
                .local_writer(id)?
                .replace_settings(&bytes)
                .map_err(|_| Failure::KeyStore);
        }
        let reply = self.remote("put", id, Some(secret)).await?;
        if reply["ok"] != true
            || reply["fingerprint"] != fingerprint(secret)
            || reply["last4"] != secret[secret.len() - 4..]
            || reply.as_object().is_none_or(|body| body.len() != 3)
        {
            return Err(Failure::KeyStore);
        }
        Ok(())
    }

    pub(super) async fn delete(&self, id: &str) -> Result<(), Failure> {
        if self.source.ssh_host.is_none() {
            return self
                .local_writer(id)?
                .remove_settings()
                .map_err(|_| Failure::KeyStore);
        }
        self.remote("delete", id, None).await.map(|_| ())
    }

    async fn remote(&self, action: &str, id: &str, secret: Option<&str>) -> Result<Value, Failure> {
        let alias = self.source.ssh_host.as_deref().ok_or(Failure::KeyStore)?;
        let selector = Selector::usage(&self.source.platform, Some(alias));
        let mut args = json!({"action":action,"provider":self.source.provider,"keyId":id});
        if let Some(secret) = secret {
            args["secret"] = json!(secret);
        }
        match self
            .native
            .agents
            .call_mutation("key-store", &selector, args, 20_000)
            .await
        {
            MutationReply::Result(value) if action != "delete" => Ok(value),
            MutationReply::Result(value)
                if value["ok"] == true && value.as_object().is_some_and(|row| row.len() == 1) =>
            {
                Ok(Value::Null)
            }
            MutationReply::NotDispatched => Err(Failure::KeyStore),
            MutationReply::Result(_) | MutationReply::Uncertain => Err(Failure::KeyStore),
        }
    }
}

async fn probe(native: &NativeOwners, source: &Source) -> Value {
    if let Some(usage) = &native.usage {
        return usage.producer.probe_key(source, now()).await;
    }
    Value::Null
}

fn checked_status(reading: &Value) -> &'static str {
    match reading["status"].as_str() {
        Some("ok" | "cached") => "ok",
        _ => "unverified",
    }
}

async fn add(
    native: &NativeOwners,
    provider: &str,
    secret: &str,
    label: Option<String>,
) -> Result<Value, Failure> {
    let root = native.agents.root();
    let entries = registry_entries(root)?;
    let slot = loop {
        let slot = random_key()?;
        if !entries
            .iter()
            .any(|entry| entry.provider == provider && key_id(entry) == Some(&slot))
        {
            break slot;
        }
    };
    let source = Source {
        id: format!("{provider}:acct:{slot}"),
        provider: provider.into(),
        platform: "ubuntu".into(),
        ssh_host: None,
        label,
        email: None,
        credential: Credential::AacKey {
            key_id: slot.clone(),
        },
        created_at: Some(second_stamp()?),
        created_by: Some("dashboard".into()),
        discovered_key: None,
    };
    let store = KeyStore {
        native,
        source: &source,
    };
    if store.duplicate(secret, None)? {
        return Err(Failure::Duplicate);
    }
    let reading = std::sync::Mutex::new(Value::Null);
    let accepted = key_lifecycle::run(Workflow::Add, |step| {
        let (store, slot, source, reading) = (&store, &slot, &source, &reading);
        async move {
            match step {
                Effect::Store => store.put(slot, secret).await?,
                Effect::Publish => {
                    let (writer, mut entries) = claim_registry_async(root, &native.owners)
                        .await
                        .map_err(|_| Failure::Write)?;
                    if entries.len() >= 64
                        || entries
                            .iter()
                            .filter(|entry| entry.provider == provider)
                            .count()
                            >= 16
                    {
                        return Err(Failure::TooMany);
                    }
                    entries.push(source.clone());
                    save_registry(&writer, &entries).map_err(|_| Failure::Write)?;
                }
                Effect::Probe => {
                    let sampled = probe(native, source).await;
                    let accepted = sampled["status"] != "needs_sign_in";
                    *reading.lock().map_err(|_| Failure::Write)? = sampled;
                    return Ok(accepted);
                }
                Effect::Unpublish => {
                    let (writer, mut entries) = claim_registry_async(root, &native.owners)
                        .await
                        .map_err(|_| Failure::RollbackPending)?;
                    entries.retain(|entry| !key_binding(entry, source));
                    save_registry(&writer, &entries).map_err(|_| Failure::RollbackPending)?;
                }
                Effect::Discard => store.delete(slot).await?,
            }
            Ok(true)
        }
    })
    .await?;
    if !accepted {
        return Err(Failure::Rejected);
    }
    let reading = reading.into_inner().map_err(|_| Failure::Write)?;
    let info = key_receipt(secret, "ubuntu");
    let email = reading["email"].as_str();
    let account = entry_view(&source, Some(info), true, email).ok_or(Failure::Write)?;
    Ok(json!({"account":account,"check":checked_status(&reading)}))
}

/// Build the in-memory target slot a discovered-key replacement will adopt into AAC's own key
/// store on the dashboard computer (`platform: "ubuntu", ssh_host: None`), without modifying the
/// registry until the replacement key passes validation and probe. A normal or hidden entry for
/// the same key slot means the discovered row is stale.
fn adoption_source(root: &Path, row_id: &str) -> Result<Source, Failure> {
    let parent_id = producer::recheck::discovered_key_id(row_id).ok_or(Failure::InvalidAccount)?;
    let digest = row_id
        .rsplit_once(':')
        .map(|(_, digest)| digest)
        .ok_or(Failure::InvalidAccount)?;
    let metadata_id = format!("opencode-go:acct:{digest}");
    let entries = registry_entries(root)?;
    if !entries.iter().any(|entry| {
        entry.id == parent_id
            && entry.provider == "opencode-go"
            && matches!(entry.credential, Credential::Discover)
    }) {
        return Err(Failure::UnknownAccount);
    }
    if let Some(entry) = entries.iter().find(|entry| entry.id == metadata_id) {
        if sources::discovered_key_metadata(entry).is_none() {
            return Err(Failure::UnknownAccount);
        }
        return Ok(Source {
            platform: "ubuntu".into(),
            ssh_host: None,
            ..entry.clone()
        });
    }
    if entries.len() >= 64
        || entries
            .iter()
            .filter(|entry| entry.provider == "opencode-go")
            .count()
            >= 16
    {
        return Err(Failure::TooMany);
    }
    Ok(Source {
        id: metadata_id,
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
        discovered_key: Some("metadata".into()),
    })
}

/// Move any pasted OpenCode wallet session bound to the discovered row id onto the newly adopted
/// account id so Replace key never drops the owner's wallet balance.
fn migrate_wallet_session(native: &NativeOwners, from_account: &str, to_account: &str) {
    use aac_files::web_session::{
        Surface, delete_for_account_with_owners, load_for_account, save_with_owners,
    };
    let root = native.agents.root();
    let Ok(Some(mut session)) = load_for_account(root, Surface::OpencodeWallet, from_account)
    else {
        return;
    };
    session.meta.account_id = Some(to_account.to_owned());
    if save_with_owners(&native.owners, root, Surface::OpencodeWallet, &session).is_err() {
        tracing::warn!(
            from_account,
            to_account,
            "The adopted account's wallet session could not be moved"
        );
        return;
    }
    let _ =
        delete_for_account_with_owners(&native.owners, root, Surface::OpencodeWallet, from_account);
    if let Some(usage) = &native.usage {
        usage
            .producer
            .clear_web_session_cache(Surface::OpencodeWallet, Some(from_account));
        usage
            .producer
            .clear_web_session_cache(Surface::OpencodeWallet, Some(to_account));
    }
}

async fn replace(
    native: &NativeOwners,
    source: &Source,
    secret: &str,
    adopt_from: Option<&str>,
) -> Result<Value, Failure> {
    let adopt = adopt_from.is_some();
    let root = native.agents.root();
    let existing = registry_entries(root)?;
    if adopt {
        if let Some(entry) = existing.iter().find(|entry| entry.id == source.id) {
            if sources::discovered_key_metadata(entry).is_none() {
                return Err(Failure::UnknownAccount);
            }
        } else if existing.len() >= 64
            || existing
                .iter()
                .filter(|entry| entry.provider == source.provider)
                .count()
                >= 16
        {
            return Err(Failure::TooMany);
        }
    } else if !existing.iter().any(|entry| key_binding(entry, source)) {
        return Err(Failure::UnknownAccount);
    }
    let id = key_id(source).ok_or(Failure::NotOwned)?;
    let store = KeyStore { native, source };
    if store.duplicate(secret, Some(id))? {
        return Err(Failure::Duplicate);
    }
    let slot = loop {
        let slot = random_key()?;
        if !existing
            .iter()
            .any(|entry| entry.provider == source.provider && key_id(entry) == Some(&slot))
            && local_key_info(root, source, &slot).is_none()
        {
            break slot;
        }
    };
    let trial = Source {
        credential: Credential::AacKey {
            key_id: slot.clone(),
        },
        discovered_key: None,
        ..source.clone()
    };
    let reading = std::sync::Mutex::new(Value::Null);
    let accepted = key_lifecycle::run(Workflow::Replace, |step| {
        let (store, slot, trial, reading) = (&store, &slot, &trial, &reading);
        async move {
            match step {
                Effect::Store => store.put(slot, secret).await?,
                Effect::Probe => {
                    let sampled = probe(native, trial).await;
                    let accepted = sampled["status"] != "needs_sign_in";
                    *reading.lock().map_err(|_| Failure::Write)? = sampled;
                    return Ok(accepted);
                }
                Effect::Publish => {
                    let (writer, mut entries) = claim_registry_async(root, &native.owners)
                        .await
                        .map_err(|_| Failure::Write)?;
                    if adopt {
                        let stamp = second_stamp()?;
                        if let Some(position) =
                            entries.iter().position(|entry| entry.id == source.id)
                        {
                            if sources::discovered_key_metadata(&entries[position]).is_none() {
                                return Err(Failure::UnknownAccount);
                            }
                            store.put(id, secret).await?;
                            entries[position].platform = "ubuntu".into();
                            entries[position].ssh_host = None;
                            entries[position].discovered_key = None;
                            entries[position].created_at = Some(stamp);
                            entries[position].created_by = Some("dashboard".into());
                        } else {
                            if entries.len() >= 64
                                || entries
                                    .iter()
                                    .filter(|entry| entry.provider == source.provider)
                                    .count()
                                    >= 16
                            {
                                return Err(Failure::TooMany);
                            }
                            store.put(id, secret).await?;
                            entries.push(Source {
                                platform: "ubuntu".into(),
                                ssh_host: None,
                                discovered_key: None,
                                created_at: Some(stamp),
                                created_by: Some("dashboard".into()),
                                ..source.clone()
                            });
                        }
                        save_registry(&writer, &entries).map_err(|_| Failure::Write)?;
                    } else {
                        if !entries.iter().any(|entry| key_binding(entry, source)) {
                            return Err(Failure::UnknownAccount);
                        }
                        store.put(id, secret).await?;
                    }
                }
                Effect::Discard => store.delete(slot).await?,
                Effect::Unpublish => return Err(Failure::Write),
            }
            Ok(true)
        }
    })
    .await?;
    if !accepted {
        return Err(Failure::Rejected);
    }
    if let Some(old_row_id) = adopt_from {
        migrate_wallet_session(native, old_row_id, &source.id);
    }
    let reading = reading.into_inner().map_err(|_| Failure::Write)?;
    let info = key_receipt(secret, &source.platform);
    let response_source = if adopt {
        registry_entries(root)?
            .into_iter()
            .find(|entry| key_binding(entry, source))
            .ok_or(Failure::UnknownAccount)?
    } else {
        source.clone()
    };
    let account = entry_view(&response_source, Some(info), true, None).ok_or(Failure::Write)?;
    Ok(json!({"account":account,"check":checked_status(&reading)}))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::public_auth::{DashboardEvents, HubCache};

    #[tokio::test]
    async fn lifecycle_key_replacement_keeps_one_registered_credential_and_echoes_no_secret() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().canonicalize().unwrap();
        let (native, jobs) = NativeOwners::start(
            root.clone(),
            super::super::Groups {
                writes: true,
                lifecycle: true,
                ..Default::default()
            },
            HubCache::default(),
            DashboardEvents(tokio::sync::broadcast::channel(4).0),
            Default::default(),
            std::sync::Arc::new(crate::agent_transport::Agents::with_default(
                root.clone(),
                true,
            )),
        )
        .unwrap();
        // The boot maintenance sweep claims the same key stores this test writes; stop it before
        // the writes so a sweep tick cannot answer StorageUnavailable (measured on Windows: 2 of
        // 8 sequential runs failed with the sweep alive).
        jobs.stop().await;
        let provider = "zai";
        let old = "fixture-key-before";
        let new = "fixture-key-after";
        let baseline = registry_entries(&root).unwrap();
        let added = add(&native, provider, old, Some("Work".into()))
            .await
            .unwrap();
        assert_eq!(added["check"], "unverified");
        assert!(!added.to_string().contains(old));
        let entries = registry_entries(&root).unwrap();
        assert_eq!(entries.len(), baseline.len() + 1);
        assert!(entries.iter().zip(&baseline).all(|(migrated, prior)| {
            key_binding(migrated, prior)
                && migrated.label == prior.label
                && migrated.created_by.as_deref() == Some("migration")
                && migrated.created_at.is_some()
        }));
        let source = entries.last().unwrap();
        assert_eq!(added["account"]["id"], source.id);
        assert!(matches!(
            add(&native, provider, old, None).await,
            Err(Failure::Duplicate)
        ));
        let replaced = replace(&native, source, new, None).await.unwrap();
        assert_eq!(replaced["account"]["id"], source.id);
        assert_eq!(
            replaced["account"]["credential"]["fingerprint"],
            fingerprint(new)
        );
        assert!(!replaced.to_string().contains(new));
        assert_eq!(registry_entries(&root).unwrap().len(), baseline.len() + 1);
        let store = KeyStore {
            native: &native,
            source,
        };
        let lease = store.local_writer(key_id(source).unwrap()).unwrap();
        assert!(matches!(
            store.local_writer("deadbeef"),
            Err(Failure::KeyStore)
        ));
        drop(lease);
        let files = std::fs::read_dir(root.join("account-usage/keys"))
            .unwrap()
            .filter_map(Result::ok)
            .filter(|file| file.path().extension().is_some_and(|ext| ext == "json"))
            .count();
        assert_eq!(files, 1);
    }
    /// Replacing a key discovered in another app's store adopts its digest slot in AAC's own
    /// registry and key store. The probe writes the trial slot only; publish writes the digest
    /// slot and turns the metadata-only entry into the ordinary stored-key account.
    #[tokio::test(flavor = "multi_thread")]
    async fn replacing_a_discovered_opencode_key_adopts_its_key_slot_without_echoing_it() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().canonicalize().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let (native, jobs) = {
            use crate::public_auth::{DashboardEvents, HubCache};
            NativeOwners::start(
                root.clone(),
                super::super::Groups {
                    writes: true,
                    lifecycle: true,
                    ..Default::default()
                },
                HubCache::default(),
                DashboardEvents(tokio::sync::broadcast::channel(4).0),
                Default::default(),
                std::sync::Arc::new(crate::agent_transport::Agents::with_default(
                    root.clone(),
                    true,
                )),
            )
            .unwrap()
        };
        jobs.stop().await;
        let entry = |id: &str,
                     credential: Credential,
                     label: Option<&str>,
                     discovered_key: Option<&str>| Source {
            id: id.into(),
            provider: "opencode-go".into(),
            platform: "ubuntu".into(),
            ssh_host: None,
            label: label.map(str::to_owned),
            email: None,
            credential,
            created_at: None,
            created_by: None,
            discovered_key: discovered_key.map(str::to_owned),
        };
        let mut parent = entry(
            "opencode-go:usage",
            Credential::Discover,
            Some("OpenCode Go"),
            None,
        );
        parent.ssh_host = Some("ubuntu-vm".into());
        let mut metadata = entry(
            "opencode-go:acct:cccccccc",
            Credential::AacKey {
                key_id: "cccccccc".into(),
            },
            Some("Minae"),
            Some("metadata"),
        );
        metadata.email = Some("minae@example.test".into());
        let (writer, _) = claim_registry_async(&root, &native.owners).await.unwrap();
        save_registry(&writer, &[parent, metadata]).unwrap();
        drop(writer);

        // Save a wallet session on the discovered row id to confirm adoption migrates it.
        let mut wallet = aac_files::web_session::parse_pasted(
            aac_files::web_session::Surface::OpencodeWallet,
            "auth=fixture-wallet-cookie",
            &aac_files::web_session::PasteOptions {
                workspace_id: Some("wrk_fixture123".into()),
                ..Default::default()
            },
            "2026-11-28T12:00:00Z",
        )
        .unwrap();
        wallet.meta.account_id = Some("opencode-go:usage:cccccccc".into());
        aac_files::web_session::save_with_owners(
            &native.owners,
            &root,
            aac_files::web_session::Surface::OpencodeWallet,
            &wallet,
        )
        .unwrap();

        let adopted = adoption_source(&root, "opencode-go:usage:cccccccc").unwrap();
        assert_eq!(adopted.ssh_host, None, "adopted AAC key lives locally");
        let secret = "fixture-replacement-key";
        let receipt = replace(
            &native,
            &adopted,
            secret,
            Some("opencode-go:usage:cccccccc"),
        )
        .await
        .unwrap();
        assert_eq!(receipt["account"]["id"], "opencode-go:acct:cccccccc");
        assert!(!receipt.to_string().contains(secret));

        let entries = registry_entries(&root).unwrap();
        let stored = entries
            .iter()
            .find(|entry| entry.id == "opencode-go:acct:cccccccc")
            .unwrap();
        assert_eq!(stored.label.as_deref(), Some("Minae"));
        assert_eq!(stored.email.as_deref(), Some("minae@example.test"));
        assert_eq!(stored.ssh_host, None);
        assert_eq!(stored.discovered_key, None);
        assert_eq!(stored.created_by.as_deref(), Some("dashboard"));
        assert!(stored.created_at.is_some());
        let key_file = root.join("account-usage/keys/opencode-go-cccccccc.json");
        let key: Value = serde_json::from_slice(&std::fs::read(key_file).unwrap()).unwrap();
        assert_eq!(key["provider"], "opencode-go");
        assert_eq!(key["keyId"], "cccccccc");
        assert_eq!(key["last4"], &secret[secret.len() - 4..]);
        assert!(key["secret"].as_str().is_some_and(|value| value.len() >= 8));
        assert!(
            aac_files::web_session::load_for_account(
                &root,
                aac_files::web_session::Surface::OpencodeWallet,
                "opencode-go:usage:cccccccc"
            )
            .unwrap()
            .is_none()
        );
        assert!(
            aac_files::web_session::load_for_account(
                &root,
                aac_files::web_session::Surface::OpencodeWallet,
                "opencode-go:acct:cccccccc"
            )
            .unwrap()
            .is_some()
        );

        // Adopting a never-renamed discovered key adds its registry entry only on publish.
        let second = adoption_source(&root, "opencode-go:usage:dddddddd").unwrap();
        assert!(
            !registry_entries(&root)
                .unwrap()
                .iter()
                .any(|e| e.id == "opencode-go:acct:dddddddd"),
            "adoption_source must not mutate the registry before publish"
        );
        let receipt2 = replace(
            &native,
            &second,
            "fixture-replacement-key-two",
            Some("opencode-go:usage:dddddddd"),
        )
        .await
        .unwrap();
        assert_eq!(receipt2["account"]["id"], "opencode-go:acct:dddddddd");
        assert!(
            registry_entries(&root)
                .unwrap()
                .iter()
                .any(|e| e.id == "opencode-go:acct:dddddddd" && e.discovered_key.is_none())
        );
    }
}
