use super::{
    NativeOwners, lifecycle_antigravity as antigravity, lifecycle_codex as codex,
    lifecycle_codex_instance as codex_instance, lifecycle_held, lifecycle_jobs::Jobs,
    lifecycle_maintenance, lifecycle_registry::codex_cli, recheck,
};
use crate::{
    account_reads::public_account_id,
    account_usage::{
        producer,
        sources::{self, Credential, Source},
    },
    agent_transport::{Agents, Selector},
    public_auth::{
        self, DashboardAccess, DashboardSignInJob, Method, Reply, Request, error, lifecycle, now,
        response, storage,
    },
    signin_callbacks,
};
use aac_core::signin::{ErrorCode, Remark};
use serde_json::{Map, Value, json};
use std::{path::PathBuf, sync::Arc};

#[derive(Clone)]
pub(super) enum Flow {
    Codex {
        name: String,
        add: bool,
        cli: PathBuf,
    },
    CodexInstance(Box<codex_instance::Instance>),
    Muse {
        source: Box<Source>,
        alias: String,
        home_id: Option<String>,
    },
    Antigravity(Box<antigravity::SignIn>),
}

impl Flow {
    pub(super) fn initial(&self, id: String) -> Option<DashboardSignInJob> {
        let (provider, mode, account_id, name, platform) = match self {
            Self::Codex { name, add, .. } => (
                "codex",
                if *add { "add" } else { "signin-again" },
                (!*add).then(|| format!("codex:{name}")),
                name.clone(),
                "ubuntu",
            ),
            Self::CodexInstance(instance) => (
                "codex",
                "signin-again",
                Some(format!("codex:{}", instance.name)),
                instance.name.clone(),
                instance.platform,
            ),
            Self::Muse { source, .. } => (
                "muse",
                "signin-again",
                Some(source.id.clone()),
                source.id.clone(),
                "mac",
            ),
            Self::Antigravity(signin) => (
                "antigravity",
                if signin.add { "add" } else { "signin-again" },
                (!signin.add).then(|| format!("antigravity:profile:{}", signin.name)),
                signin.name.clone(),
                "ubuntu",
            ),
        };
        let now = now();
        let stamp = storage::iso(now)?;
        Some(DashboardSignInJob {
            id,
            provider: provider.into(),
            kind: if matches!(self, Self::Antigravity(_)) {
                "supervised-cli"
            } else {
                "device-code"
            }
            .into(),
            mode: mode.into(),
            account_id,
            profile_name: Some(name),
            platform: platform.into(),
            state: "starting".into(),
            verification: None,
            result: None,
            error: None,
            remark: None,
            started_at: stamp.clone(),
            updated_at: stamp,
            expires_at: storage::iso(now + 900_000)?,
        })
    }

    pub(super) async fn prepare(
        &mut self,
        agents: &Arc<Agents>,
        id: &str,
    ) -> Result<Value, ErrorCode> {
        match self {
            Self::Codex { cli, .. } => {
                let cli = cli.clone();
                let root = agents.root().to_owned();
                let id = id.to_owned();
                tokio::task::spawn_blocking(move || codex::prepare(&root, &id, &cli))
                    .await
                    .map_err(|_| ErrorCode::WriteFailed)?
            }
            Self::CodexInstance(instance) => instance.held.command(agents, id).await,
            Self::Muse { alias, home_id, .. } => {
                let relayed = signin_callbacks::muse_login_on_the_mac(home_id.as_deref())
                    .ok_or(ErrorCode::WriteFailed)?;
                relayed_command(
                    agents,
                    &Selector::usage("mac", Some(alias)),
                    &relayed,
                    ErrorCode::ToolMissing,
                )
                .await
            }
            Self::Antigravity(signin) => signin.command(agents, id).await,
        }
    }

    pub(super) fn computer_name(&self) -> String {
        match self {
            Self::Codex { .. } => lifecycle_held::computer_name(None),
            Self::CodexInstance(instance) => instance.held.computer_name(),
            Self::Muse { alias, .. } => lifecycle_held::computer_name(Some(alias)),
            Self::Antigravity(signin) => signin.computer_name(),
        }
    }

    pub(super) fn sign_in_replaces_the_login(&self) -> bool {
        matches!(self, Self::Muse { .. })
    }

    pub(super) fn origins(&self) -> &'static [&'static str] {
        match self {
            Self::Codex { .. } | Self::CodexInstance(_) => &["https://auth.openai.com"],
            Self::Muse { .. } => &[
                "https://dev.meta.ai",
                "https://auth.meta.com",
                "https://www.meta.ai",
            ],
            Self::Antigravity(_) => &[antigravity::ORIGIN],
        }
    }

    pub(super) async fn install(
        &self,
        native: &NativeOwners,
        jobs: Arc<Jobs>,
        id: &str,
    ) -> Result<(Value, Option<Remark>), ErrorCode> {
        if jobs.stopped(id) {
            return Err(ErrorCode::Timeout);
        }
        let agents = &native.agents;
        let result = match self {
            Self::Antigravity(signin) => return signin.install(native, jobs, id).await,
            Self::Codex { name, add, .. } => {
                let name = name.clone();
                let add = *add;
                let root = agents.root().to_owned();
                let id = id.to_owned();
                tokio::task::spawn_blocking(move||{
                    let stamp=storage::iso(now()).ok_or(ErrorCode::WriteFailed)?;
                    let identity=codex::install(&root,&id,&name,add,&stamp,||jobs.commit(&id))?;
                    Ok(json!({"accountId":format!("codex:{name}"),"email":identity.email,"plan":identity.plan}))
                }).await.map_err(|_|ErrorCode::WriteFailed)?
            }
            Self::CodexInstance(instance) => instance.install(agents, &jobs, id).await,
            Self::Muse {
                source,
                alias,
                home_id,
            } => {
                let expected = producer::recheck::lookup(agents.root().to_owned(), &source.id)
                    .await
                    .ok()
                    .flatten()
                    .filter(|resolved| {
                        super::lifecycle_keys::key_binding(&resolved.source, source)
                    });
                if expected.is_none() {
                    return Err(ErrorCode::SignInUnconfirmed);
                }
                let computer = Selector::usage("mac", Some(alias));
                let email = agents
                    .call_value(
                        "muse-login-identity",
                        computer,
                        json!({"homeId":home_id}),
                        58_000,
                        60_000,
                        4096,
                    )
                    .await
                    .and_then(|reply| reply["email"].as_str().map(str::to_owned))
                    .ok_or(ErrorCode::SignInUnconfirmed)?;
                let email = email.trim();
                if !signin_callbacks::muse_email_valid(email) {
                    return Err(ErrorCode::SignInUnconfirmed);
                }
                Ok(json!({"accountId":source.id,"email":email,"plan":null}))
            }
        }?;
        Ok((result, None))
    }

    pub(super) async fn cleanup(self, agents: &Arc<Agents>, id: String) {
        match self {
            Self::Codex { .. } => {
                let root = agents.root().to_owned();
                let _ = tokio::task::spawn_blocking(move || codex::cleanup(&root, &id)).await;
            }
            Self::CodexInstance(instance) => instance.held.discard(agents, &id).await,
            Self::Antigravity(signin) => signin.discard(agents, &id).await,
            Self::Muse { .. } => {}
        }
    }
}

pub(super) async fn relayed_command(
    agents: &Arc<Agents>,
    computer: &Selector,
    relayed: &[std::ffi::OsString],
    unreachable: ErrorCode,
) -> Result<Value, ErrorCode> {
    let command = agents
        .interactive_command(computer, relayed)
        .await
        .ok_or(unreachable)?;
    let file = command.file.to_str().ok_or(unreachable)?;
    let argv = command
        .args
        .iter()
        .map(|arg| arg.to_str())
        .collect::<Option<Vec<_>>>()
        .ok_or(ErrorCode::WriteFailed)?;
    let env: Map<_, _> = command
        .env
        .into_iter()
        .filter_map(|(key, value)| {
            Some((
                key.into_string().ok()?,
                Value::String(value.into_string().ok()?),
            ))
        })
        .collect();
    Ok(json!({"file":file,"args":argv,"env":env,"pty":false}))
}

pub(super) fn route<'a>(method: &Method, path: &'a str) -> Option<&'a str> {
    if !matches!(*method, Method::POST | Method::OPTIONS) {
        return None;
    }
    let id = path
        .strip_prefix("/api/accounts/")?
        .strip_suffix("/signin-again")?;
    (!id.is_empty() && !id.contains('/')).then_some(id)
}

fn the_home_the_page_named(body: &Map<String, Value>) -> Result<Option<String>, Reply> {
    if body.is_empty() {
        return Ok(None);
    }
    if body.len() != 1 {
        return Err(lifecycle::invalid_action_body());
    }
    match body.get("homeKey").and_then(Value::as_str) {
        Some(key)
            if key.len() == 64
                && key
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)) =>
        {
            Ok(Some(key.to_owned()))
        }
        _ => Err(lifecycle::invalid_action_body()),
    }
}

pub(super) async fn handle(native: &NativeOwners, raw_id: &str, request: Request) -> Reply {
    if request.method() == Method::OPTIONS {
        return lifecycle::options("POST", "4");
    }
    let secure = request
        .extensions()
        .get::<DashboardAccess>()
        .is_some_and(|access| access.secure_transport);
    let body = match lifecycle::mutation_body(request).await {
        Ok(body) => body,
        Err(reply) => return reply,
    };
    let home_key = match the_home_the_page_named(&body) {
        Ok(home_key) => home_key,
        Err(reply) => return reply,
    };
    let Some(id) = public_auth::decode_component(raw_id).filter(|id| public_account_id(&json!(id)))
    else {
        return error(400, "invalid_account", "That account id is not valid.");
    };
    let root = native.agents.root().to_owned();
    if !sources::is_additional_account_id(&id) {
        if id.starts_with("plan-opencode-go-console-") {
            return guide("browser-extension", "mac");
        }
        let known = {
            let root = root.clone();
            let id = id.clone();
            tokio::task::spawn_blocking(move || recheck::other_account_exists(&root, &id))
                .await
                .unwrap_or_default()
        };
        if !known {
            return error(404, "unknown_account", "That account was not found.");
        }
        if id.starts_with("claude:") {
            return guide("open-app", json!(["mac", "windows"]));
        }
        if let Some(name) = id.strip_prefix("codex:") {
            let state_root = root.to_owned();
            let step3 = tokio::task::spawn_blocking(move || codex::step3_state(&state_root))
                .await
                .unwrap_or(codex::Step3State::Damaged);
            match step3 {
                codex::Step3State::Active => {
                    if !secure {
                        return error(
                            403,
                            "secure_transport_required",
                            "Use the secure dashboard address (HTTPS or a tunnel) for keys and sign-in codes.",
                        );
                    }
                    return match codex_instance::locate(native, name, home_key).await {
                        Ok(instance) => start(native, Flow::CodexInstance(Box::new(instance))),
                        Err(reply) => reply,
                    };
                }
                codex::Step3State::Damaged => {
                    return error(
                        500,
                        "step3_damaged",
                        "The Central Logins switch file cannot be read safely.",
                    );
                }
                codex::Step3State::Off => {}
            }
            if home_key.is_some() {
                return lifecycle::invalid_action_body();
            }
            if !secure {
                return terminal("ubuntu", "codex login --device-auth");
            }
            return codex_start(native, name, false).await;
        }
        if let Some(name) = id.strip_prefix("antigravity:profile:") {
            return antigravity_start(native, name, false, secure).await;
        }
        return not_implemented();
    }
    if home_key.is_some() {
        return lifecycle::invalid_action_body();
    }
    let source = match producer::recheck::lookup(root, &id).await {
        Ok(Some(row)) => row.source,
        Ok(None) => return error(404, "unknown_account", "That account was not found."),
        Err(_) => {
            return error(
                500,
                "registry_unavailable",
                "Account list could not be read safely.",
            );
        }
    };
    match source.provider.as_str() {
        "cursor" => guide(
            "open-app",
            if source.platform == "ubuntu" {
                json!([])
            } else {
                json!([source.platform])
            },
        ),
        "qwen" => guide(
            "browser-extension",
            if source.platform == "mac" {
                "mac"
            } else {
                "windows"
            },
        ),
        "muse" => {
            if !secure {
                return terminal("mac", "muse login");
            }
            if std::env::var("CCS_MUSE_SIGNIN").as_deref() != Ok("on") {
                return not_implemented();
            }
            let Some(alias) = source.ssh_host.clone().filter(|_| source.platform == "mac") else {
                return not_configured();
            };
            let home_id = match &source.credential {
                Credential::Discover => None,
                Credential::ConfigHome { home_id } => Some(home_id.clone()),
                _ => return not_configured(),
            };
            start(
                native,
                Flow::Muse {
                    source: Box::new(source),
                    alias,
                    home_id,
                },
            )
        }
        provider if aac_providers::provider(provider).is_some_and(|p| p.key_store) => {
            error(409, "use_replace_key", "Use Replace key for this account.")
        }
        _ => not_implemented(),
    }
}

pub(super) fn candidates_route(method: &Method, path: &str) -> bool {
    matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
        && path == "/api/accounts/codex-candidates"
}

pub(super) async fn handle_candidates(native: &NativeOwners, request: Request) -> Reply {
    if request.method() == Method::OPTIONS {
        return lifecycle::options("GET, HEAD", "9");
    }
    if let Err(reply) = lifecycle::admit(&request) {
        return reply;
    }
    if request.uri().query().is_some() {
        return lifecycle::unexpected_query();
    }
    let root = native.agents.root().to_owned();
    let step3 = tokio::task::spawn_blocking(move || codex::step3_state(&root))
        .await
        .unwrap_or(codex::Step3State::Damaged);
    match step3 {
        codex::Step3State::Off => {
            return super::no_store(response(
                200,
                json!({"step3": false, "host": null, "candidates": [], "partialHosts": []}),
            ));
        }
        codex::Step3State::Damaged => {
            return error(
                500,
                "step3_damaged",
                "The Central Logins switch file cannot be read safely.",
            );
        }
        codex::Step3State::Active => {}
    }
    let Some(usage) = &native.usage else {
        return error(
            500,
            "inventory_failed",
            "Codex logins could not be checked right now.",
        );
    };
    match usage.producer.unpinned_codex_candidates().await {
        Ok(found) => super::no_store(response(
            200,
            json!({
                "step3": true,
                "host": found.host,
                "candidates": found.candidates,
                "partialHosts": found.partial_hosts,
            }),
        )),
        Err("step3_damaged") => error(
            500,
            "step3_damaged",
            "The Central Logins switch file cannot be read safely.",
        ),
        Err("step3_off") => super::no_store(response(
            200,
            json!({"step3": false, "host": null, "candidates": [], "partialHosts": []}),
        )),
        Err("registry_unavailable") => error(
            500,
            "registry_unavailable",
            "codex-profiles.yaml could not be read safely.",
        ),
        Err(_) => error(
            502,
            "inventory_failed",
            "T3 Codex logins could not be listed right now.",
        ),
    }
}

fn pin_rollback_failed_message(name: &str, state: codex::PinRollbackState) -> String {
    match state {
        codex::PinRollbackState::Unpinned => format!(
            "The Codex pin failed and the profile list could not be restored; {name} is still in the list without a pin. Reload to check the Codex accounts."
        ),
        codex::PinRollbackState::StillPinned => format!(
            "The Codex pin reported an error after the pin was saved and rollback failed; {name} remains in the list and pinned. Reload to check the Codex accounts."
        ),
        codex::PinRollbackState::Unknown => format!(
            "The Codex pin failed and whether {name} is pinned could not be checked afterwards. Reload to check the Codex accounts."
        ),
    }
}

fn pin_rollback_failed_reply(name: &str, state: codex::PinRollbackState) -> Reply {
    super::rollback_failed(state.word(), &pin_rollback_failed_message(name, state))
}

pub(super) async fn add_codex(
    native: &NativeOwners,
    body: &Map<String, Value>,
    secure: bool,
) -> Reply {
    let root = native.agents.root().to_owned();
    let step3 = tokio::task::spawn_blocking(move || codex::step3_state(&root))
        .await
        .unwrap_or(codex::Step3State::Damaged);
    match step3 {
        codex::Step3State::Damaged => {
            return error(
                500,
                "step3_damaged",
                "The Central Logins switch file cannot be read safely.",
            );
        }
        codex::Step3State::Active => {
            let Some(name) = body
                .get("profileName")
                .and_then(Value::as_str)
                .filter(|name| aac_files::codex_registry::profile_name_error(name).is_ok())
            else {
                return lifecycle::invalid_action_body();
            };
            let Some(identity) = body
                .get("identity")
                .and_then(Value::as_str)
                .filter(|id| aac_files::login_rollback::valid_codex_identity(id))
            else {
                return lifecycle::invalid_action_body();
            };
            if body.len() != 3 {
                return lifecycle::invalid_action_body();
            }
            let Some(usage) = &native.usage else {
                return error(
                    500,
                    "inventory_failed",
                    "T3 Codex logins could not be verified right now.",
                );
            };
            let found = match usage.producer.unpinned_codex_candidates().await {
                Ok(found) => found,
                Err("step3_damaged") => {
                    return error(
                        500,
                        "step3_damaged",
                        "The Central Logins switch file cannot be read safely.",
                    );
                }
                Err("step3_off") => {
                    return error(
                        409,
                        "step3_off",
                        "Central Logins step 3 is not active on this server.",
                    );
                }
                Err("registry_unavailable") => {
                    return error(
                        500,
                        "registry_unavailable",
                        "codex-profiles.yaml could not be read safely.",
                    );
                }
                Err(_) => {
                    return error(
                        502,
                        "inventory_failed",
                        "T3 Codex logins could not be listed right now.",
                    );
                }
            };
            let Some(candidate) = found
                .candidates
                .into_iter()
                .find(|c| c.identity == identity)
            else {
                return error(
                    409,
                    "codex_candidate_missing",
                    "That T3 Codex sign-in is no longer available or is already pinned. Refresh and try again.",
                );
            };
            let Some(stamp) = storage::iso(now()) else {
                return error(500, "write_failed", "The change could not be saved safely.");
            };
            let root = native.agents.root().to_owned();
            let owners = native.owners.clone();
            let name_owned = name.to_owned();
            let id_owned = candidate.identity.clone();
            let email_owned = candidate.email.clone();
            let plan_owned = candidate.plan.clone();
            let res = tokio::task::spawn_blocking(move || {
                codex::pin_step3(
                    &root,
                    &owners,
                    &name_owned,
                    &id_owned,
                    &email_owned,
                    plan_owned.as_deref(),
                    &stamp,
                )
            })
            .await;
            return match res {
                Ok(Ok(())) => {
                    native.changed();
                    super::no_store(response(
                        201,
                        json!({
                            "pinned": true,
                            "account": {
                                "id": format!("codex:{name}"),
                                "provider": "codex",
                                "profileName": name,
                                "email": candidate.email,
                                "plan": candidate.plan,
                            }
                        }),
                    ))
                }
                Ok(Err(codex::Step3PinError::BadName | codex::Step3PinError::BadPin)) => {
                    lifecycle::invalid_action_body()
                }
                Ok(Err(codex::Step3PinError::TooMany)) => error(
                    409,
                    "too_many_accounts",
                    "This provider already has the most accounts allowed.",
                ),
                Ok(Err(codex::Step3PinError::NameInUse)) => error(
                    409,
                    "id_in_use",
                    "That name is already used by another account.",
                ),
                Ok(Err(codex::Step3PinError::QuarantinedName)) => error(
                    409,
                    "name_quarantined",
                    "That name belongs to a saved login AAC keeps in quarantine, so it cannot be reused.",
                ),
                Ok(Err(codex::Step3PinError::DuplicateIdentity(Some(other)))) => {
                    super::no_store(response(
                        409,
                        json!({
                            "error": format!(
                                "That account is already pinned as profile {other}. Repair or remove {other} instead."
                            ),
                            "code": "duplicate_identity",
                            "pinnedName": other,
                        }),
                    ))
                }
                Ok(Err(codex::Step3PinError::DuplicateIdentity(None))) => error(
                    409,
                    "duplicate_identity",
                    "That account is already saved as another profile. Nothing was added.",
                ),
                Ok(Err(codex::Step3PinError::Step3Off)) => error(
                    409,
                    "step3_off",
                    "Central Logins step 3 is not active on this server.",
                ),
                Ok(Err(codex::Step3PinError::Busy)) => error(
                    409,
                    "step3_busy",
                    "Another change to the Central Logins switch is running. Try again in a moment.",
                ),
                Ok(Err(codex::Step3PinError::RegistryUnavailable)) => error(
                    500,
                    "registry_unavailable",
                    "codex-profiles.yaml could not be read safely.",
                ),
                Ok(Err(codex::Step3PinError::Damaged)) => error(
                    500,
                    "step3_damaged",
                    "The Central Logins switch file cannot be read safely.",
                ),
                Ok(Err(codex::Step3PinError::RollbackRecordDamaged)) => error(
                    500,
                    "rollback_record_damaged",
                    "disabled-rollback/manifest.json cannot be read safely on the dashboard computer.",
                ),
                Ok(Err(codex::Step3PinError::RollbackFailed(state))) => {
                    pin_rollback_failed_reply(name, state)
                }
                Ok(Err(codex::Step3PinError::WriteFailed)) | Err(_) => {
                    error(500, "write_failed", "The change could not be saved safely.")
                }
            };
        }
        codex::Step3State::Off => {}
    }
    if !secure {
        return terminal("ubuntu", "codex login --device-auth");
    }
    let Some(name) = body
        .get("profileName")
        .and_then(Value::as_str)
        .filter(|name| {
            body.len() == 2 && aac_files::codex_registry::profile_name_error(name).is_ok()
        })
    else {
        return lifecycle::invalid_action_body();
    };
    codex_start(native, name, true).await
}

pub(super) async fn add_antigravity(
    native: &NativeOwners,
    body: &Map<String, Value>,
    secure: bool,
) -> Reply {
    let Some(name) = body
        .get("profileName")
        .and_then(Value::as_str)
        .filter(|name| body.len() == 2 && crate::antigravity_runtime::profile_id_ok(name))
    else {
        return lifecycle::invalid_action_body();
    };
    antigravity_start(native, name, true, secure).await
}

async fn antigravity_start(native: &NativeOwners, name: &str, add: bool, secure: bool) -> Reply {
    let name = name.to_owned();
    let root = native.agents.root().to_owned();
    let fallback = format!("ai-account-center antigravity signin {name}");
    let unavailable = || {
        error(
            500,
            "registry_unavailable",
            "Account list could not be read safely.",
        )
    };
    let gate = {
        let name = name.clone();
        let fallback = fallback.clone();
        tokio::task::spawn_blocking(move || {
            let (_document, parsed) = antigravity::current(&root).map_err(|_| unavailable())?;
            let record = parsed.as_ref().and_then(|parsed| parsed.profile(&name));
            if add && record.is_some() {
                return Err(error(
                    409,
                    "id_in_use",
                    "That name is already used by another account.",
                ));
            }
            if add
                && parsed
                    .as_ref()
                    .is_some_and(|parsed| parsed.profiles.len() >= 16)
            {
                return Err(error(
                    409,
                    "too_many_accounts",
                    "This provider already has the most accounts allowed.",
                ));
            }
            let identity = record.map(|record| record.identity_key.clone());
            if add && !secure {
                return Err(terminal("ubuntu", &fallback));
            }
            let race = || {
                let lock = aac_files::read::entry_exists(
                    &root.join("antigravity-profiles/.transaction-lock"),
                )
                .map_err(|_| unavailable())?;
                if lock {
                    return Err(error(
                        409,
                        "activation_running",
                        "Another change to these saved logins is running. Wait for it to finish.",
                    ));
                }
                let ours =
                    aac_files::profile_staging::antigravity_marker_of_this_process(&root, &name);
                if !ours && lifecycle_maintenance::antigravity_signin_running(&root, &name) {
                    return Err(error(
                        409,
                        "signin_running",
                        "A sign-in for this account is running.",
                    ));
                }
                Ok(())
            };
            race()?;
            if !secure {
                return Err(terminal("ubuntu", &fallback));
            }
            if !add && identity.is_none() {
                return Err(error(404, "unknown_account", "That account was not found."));
            }
            Ok(identity)
        })
        .await
    };
    let identity = match gate {
        Ok(Ok(identity)) => identity,
        Ok(Err(reply)) => return reply,
        Err(_) => return unavailable(),
    };
    match antigravity::SignIn::locate(native, &name, add, identity).await {
        Some(signin) => start(native, Flow::Antigravity(Box::new(signin))),
        None => super::no_store(response(
            409,
            json!({
                "error":"Sign in to this provider from a terminal on Ubuntu with the command shown.",
                "code":"preflight_failed","fallback":{"kind":"terminal","host":"ubuntu","command":fallback}
            }),
        )),
    }
}

async fn codex_start(native: &NativeOwners, name: &str, add: bool) -> Reply {
    let root = native.agents.root().to_owned();
    let name = name.to_owned();
    let result = tokio::task::spawn_blocking(move || {
        let cli = codex_cli().ok_or((
            "tool_missing",
            "The sign-in tool is not installed on the dashboard computer.",
        ))?;
        if add {
            let registry = codex::registry(&root)
                .map_err(|_| ("write_failed", "The change could not be saved safely."))?;
            if registry.profiles.len() >= 16 {
                return Err((
                    "too_many_accounts",
                    "This provider already has the most accounts allowed.",
                ));
            }
            if codex::name_in_use(&root, &name, &registry) {
                return Err(("id_in_use", "That name is already used by another account."));
            }
            match aac_files::login_rollback::has_quarantined_codex(&root, &name) {
                Ok(true) => {
                    return Err((
                        "name_quarantined",
                        "That name belongs to a saved login AAC keeps in quarantine, so it cannot be reused.",
                    ));
                }
                Err(_) => {
                    return Err((
                        "rollback_record_damaged",
                        "disabled-rollback/manifest.json cannot be read safely on the dashboard computer.",
                    ));
                }
                Ok(false) => {}
            }
        }
        Ok(Flow::Codex { name, add, cli })
    })
    .await;
    match result {
        Ok(Ok(flow)) => start(native, flow),
        Ok(Err(("write_failed", message))) => error(500, "write_failed", message),
        Ok(Err((code, message))) => error(409, code, message),
        Err(_) => error(500, "write_failed", "The change could not be saved safely."),
    }
}

fn guide(kind: &str, target: impl serde::Serialize) -> Reply {
    let guide = if kind == "open-app" {
        json!({"kind":kind,"platforms":target})
    } else {
        json!({"kind":kind,"platform":target})
    };
    super::no_store(response(200, json!({"guide":guide})))
}

fn terminal(host: &str, command: &str) -> Reply {
    super::no_store(response(
        403,
        json!({
            "error":"Use the secure dashboard address (HTTPS or a tunnel) for keys and sign-in codes.",
            "code":"secure_transport_required","fallback":{"kind":"terminal","host":host,"command":command}
        }),
    ))
}

fn not_implemented() -> Reply {
    error(
        409,
        "not_implemented",
        "This action is not available on this server yet.",
    )
}
fn not_configured() -> Reply {
    error(
        409,
        "not_configured",
        "That app has no launcher on that computer.",
    )
}

fn start(native: &NativeOwners, flow: Flow) -> Reply {
    let Some(jobs) = &native.lifecycle_jobs else {
        return not_implemented();
    };
    jobs.clone().start(native.clone(), flow)
}

#[cfg(test)]
mod step3_http_tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::public_auth::{DashboardAccess, DashboardEvents, DashboardPrincipal, HubCache};
    use aac_files::{
        codex_registry::{self, Field, Registry},
        login_rollback::{self, CodexPin},
    };
    use std::{collections::BTreeMap, fs, path::Path, sync::Arc};

    fn set_private(path: &Path, mode: u32) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        }
    }

    fn browser_access() -> DashboardAccess {
        DashboardAccess {
            auth_enabled: true,
            principal: DashboardPrincipal::Browser {
                username: "fixture".into(),
            },
            secure_transport: true,
            plain_transport: false,
            trusted_peer: false,
            same_origin: true,
            origin_present: true,
            local_access: true,
            session_id: Some("fixture-session".into()),
            credential_transport: "direct-loopback",
            direct_loopback: true,
            lan_proxy: false,
            client_address: None,
        }
    }

    fn get_req(uri: &str) -> Request {
        let mut req = axum::http::Request::builder()
            .method(Method::GET)
            .uri(uri)
            .body(axum::body::Body::empty())
            .unwrap();
        req.extensions_mut().insert(browser_access());
        req
    }

    fn post_req(uri: &str, body: Value) -> Request {
        let text = body.to_string();
        let mut req = axum::http::Request::builder()
            .method(Method::POST)
            .uri(uri)
            .header(axum::http::header::CONTENT_TYPE, "application/json")
            .header(axum::http::header::CONTENT_LENGTH, text.len().to_string())
            .body(axum::body::Body::from(text))
            .unwrap();
        req.extensions_mut().insert(browser_access());
        req
    }

    async fn read_reply(reply: Reply) -> (u16, Option<String>, Value) {
        let status = reply.status().as_u16();
        let cache = reply
            .headers()
            .get(axum::http::header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let bytes = axum::body::to_bytes(reply.into_body(), 1 << 20)
            .await
            .unwrap();
        let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, cache, body)
    }

    async fn start_native(root: &Path) -> (NativeOwners, super::super::Jobs) {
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
            Arc::new(crate::agent_transport::Agents::with_default(
                root.to_path_buf(),
                true,
            )),
        )
        .unwrap()
    }

    fn write_step3(root: &Path, profiles: &[(&str, &str, &str)]) {
        let mut pins = BTreeMap::new();
        let mut reg = Registry::empty();
        for (name, id, email) in profiles {
            pins.insert(
                (*name).into(),
                CodexPin {
                    identity: (*id).into(),
                    email: (*email).into(),
                },
            );
            reg.create(
                name,
                "2026-11-01T00:00:00Z",
                vec![("email".into(), Field::Str((*email).into()))],
            )
            .unwrap();
        }
        let sw = login_rollback::Switch {
            version: 1,
            since: "2026-11-29T22:41:20Z".into(),
            codex: Some(pins),
            claude_renewal_host: Some("ubuntu".into()),
        };
        let sw_path = root.join("logins-step3.json");
        fs::write(&sw_path, serde_json::to_vec_pretty(&sw).unwrap()).unwrap();
        set_private(&sw_path, 0o600);
        let reg_path = root.join("codex-profiles.yaml");
        fs::write(&reg_path, codex_registry::emit(&reg).unwrap()).unwrap();
        set_private(&reg_path, 0o600);
    }

    #[tokio::test]
    async fn codex_candidates_enforces_no_store_query_refusal_step3_off_and_damaged_switch() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().join("ccs");
        fs::create_dir_all(&root).unwrap();
        set_private(&root, 0o700);
        let (mut native, jobs) = start_native(&root).await;

        let (status, _, _) = read_reply(
            handle_candidates(&native, get_req("/api/accounts/codex-candidates?extra=1")).await,
        )
        .await;
        assert_eq!(status, 400);

        let (status, cache, body) =
            read_reply(handle_candidates(&native, get_req("/api/accounts/codex-candidates")).await)
                .await;
        assert_eq!(status, 200);
        assert_eq!(cache.as_deref(), Some("no-store"));
        assert_eq!(
            body,
            json!({"step3": false, "host": null, "candidates": [], "partialHosts": []})
        );

        let sw_path = root.join("logins-step3.json");
        fs::write(&sw_path, b"not valid json").unwrap();
        set_private(&sw_path, 0o600);
        let (status, _, body) =
            read_reply(handle_candidates(&native, get_req("/api/accounts/codex-candidates")).await)
                .await;
        assert_eq!(status, 500);
        assert_eq!(body["code"], "step3_damaged");

        let existing_id = "a".repeat(64);
        let fresh_id = "b".repeat(64);
        write_step3(&root, &[("work", &existing_id, "work@example.test")]);
        let fresh_id_clone = fresh_id.clone();
        native.attach_test_codex_inventory(
            Some("ubuntu"),
            Arc::new(move |_, _, verb, _| {
                assert_eq!(verb, "failover-inventory");
                Ok(json!({
                    "version": 1,
                    "action": "inventory",
                    "incompleteSelectors": [],
                    "candidates": [{
                        "locator": "2".repeat(64),
                        "selectors": ["t3"],
                        "identity": {"kind": "codex-principal-v1", "key": fresh_id_clone},
                        "revision": "3".repeat(64),
                        "email": "fresh@example.test",
                        "plan": "pro"
                    }]
                }))
            }),
        );

        let (status, cache, body) =
            read_reply(handle_candidates(&native, get_req("/api/accounts/codex-candidates")).await)
                .await;
        assert_eq!(status, 200);
        assert_eq!(cache.as_deref(), Some("no-store"));
        assert_eq!(body["step3"], true);
        assert_eq!(body["candidates"][0]["identity"], fresh_id);
        assert_eq!(body["candidates"][0]["email"], "fresh@example.test");

        fs::write(root.join("codex-profiles.yaml"), b":::bad_yaml::: [").unwrap();
        set_private(&root.join("codex-profiles.yaml"), 0o600);
        let (status, _, body) =
            read_reply(handle_candidates(&native, get_req("/api/accounts/codex-candidates")).await)
                .await;
        assert_eq!(status, 500);
        assert_eq!(body["code"], "registry_unavailable");

        jobs.stop().await;
    }

    #[tokio::test]
    async fn step3_codex_add_re_verifies_inventory_rejects_extra_fields_and_enforces_cap() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().join("ccs");
        fs::create_dir_all(&root).unwrap();
        set_private(&root, 0o700);
        let existing_id = "a".repeat(64);
        let fresh_id = "b".repeat(64);
        let missing_id = "c".repeat(64);
        write_step3(&root, &[("work", &existing_id, "work@example.test")]);
        let (mut native, jobs) = start_native(&root).await;
        let fresh_for_mock = fresh_id.clone();
        native.attach_test_codex_inventory(
            Some("ubuntu"),
            Arc::new(move |_, _, verb, _| {
                assert_eq!(verb, "failover-inventory");
                Ok(json!({
                    "version": 1,
                    "action": "inventory",
                    "incompleteSelectors": [],
                    "candidates": [{
                        "locator": "2".repeat(64),
                        "selectors": ["t3"],
                        "identity": {"kind": "codex-principal-v1", "key": fresh_for_mock},
                        "revision": "3".repeat(64),
                        "email": "server@example.test",
                        "plan": "pro"
                    }]
                }))
            }),
        );

        let extra_email = json!({
            "provider": "codex",
            "profileName": "extra",
            "identity": fresh_id,
            "email": "spoofed@example.test"
        });
        let (status, _, body) =
            read_reply(add_codex(&native, extra_email.as_object().unwrap(), false).await).await;
        assert_eq!(status, 400);
        assert_eq!(body["code"], "invalid_body");

        let extra_plan = json!({
            "provider": "codex",
            "profileName": "extra",
            "identity": fresh_id,
            "plan": "enterprise"
        });
        let (status, _, body) =
            read_reply(add_codex(&native, extra_plan.as_object().unwrap(), false).await).await;
        assert_eq!(status, 400);
        assert_eq!(body["code"], "invalid_body");

        let missing_body = json!({
            "provider": "codex",
            "profileName": "extra",
            "identity": missing_id
        });
        let (status, _, body) =
            read_reply(add_codex(&native, missing_body.as_object().unwrap(), false).await).await;
        assert_eq!(status, 409);
        assert_eq!(body["code"], "codex_candidate_missing");

        let valid_body = json!({
            "provider": "codex",
            "profileName": "extra",
            "identity": fresh_id
        });
        let (status, cache, body) =
            read_reply(add_codex(&native, valid_body.as_object().unwrap(), false).await).await;
        assert_eq!(status, 201);
        assert_eq!(cache.as_deref(), Some("no-store"));
        assert_eq!(body["pinned"], true);
        assert_eq!(body["account"]["email"], "server@example.test");
        assert_eq!(body["account"]["plan"], "pro");

        let mut cap_profiles: Vec<(String, String, String)> = Vec::new();
        for i in 0..16 {
            cap_profiles.push((
                format!("p{i}"),
                format!("{i:064x}"),
                format!("p{i}@example.test"),
            ));
        }
        let cap_refs: Vec<(&str, &str, &str)> = cap_profiles
            .iter()
            .map(|(n, id, e)| (n.as_str(), id.as_str(), e.as_str()))
            .collect();
        write_step3(&root, &cap_refs);
        let seventeenth_id = "d".repeat(64);
        let seventeenth_for_mock = seventeenth_id.clone();
        native.attach_test_codex_inventory(
            Some("ubuntu"),
            Arc::new(move |_, _, _, _| {
                Ok(json!({
                    "version": 1,
                    "action": "inventory",
                    "incompleteSelectors": [],
                    "candidates": [{
                        "locator": "2".repeat(64),
                        "selectors": ["t3"],
                        "identity": {"kind": "codex-principal-v1", "key": seventeenth_for_mock},
                        "revision": "3".repeat(64),
                        "email": "seventeenth@example.test",
                        "plan": "pro"
                    }]
                }))
            }),
        );
        let cap_body = json!({
            "provider": "codex",
            "profileName": "p16",
            "identity": seventeenth_id
        });
        let (status, _, body) =
            read_reply(add_codex(&native, cap_body.as_object().unwrap(), false).await).await;
        assert_eq!(status, 409);
        assert_eq!(body["code"], "too_many_accounts");

        jobs.stop().await;
    }

    async fn step3_sign_in_again(
        native: &NativeOwners,
        name: &str,
        access: DashboardAccess,
    ) -> (u16, Value) {
        let mut request = post_req(
            &format!("/api/accounts/codex:{name}/signin-again"),
            json!({}),
        );
        request.extensions_mut().insert(access);
        let (status, _, body) =
            read_reply(handle(native, &format!("codex:{name}"), request).await).await;
        (status, body)
    }

    #[tokio::test]
    async fn step3_codex_signin_again_starts_a_job_on_a_secure_connection_only() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().join("ccs");
        fs::create_dir_all(&root).unwrap();
        set_private(&root, 0o700);
        write_step3(&root, &[("work", &"a".repeat(64), "work@example.test")]);
        let computers = root.join("computers.json");
        fs::write(
            &computers,
            json!({"ubuntu":{"label":"Ubuntu","os":"linux","sshAlias":"login.invalid"}})
                .to_string(),
        )
        .unwrap();
        set_private(&computers, 0o600);
        let (mut native, jobs) = start_native(&root).await;
        native.attach_test_codex_inventory(None, Arc::new(|_, _, _, _| Err("unused")));

        let plain = DashboardAccess {
            secure_transport: false,
            plain_transport: true,
            direct_loopback: false,
            ..browser_access()
        };
        let (status, body) = step3_sign_in_again(&native, "work", plain).await;
        assert_eq!(status, 403, "{body}");
        assert_eq!(body["code"], "secure_transport_required");
        assert!(body.get("fallback").is_none(), "{body}");

        let trusted_network = DashboardAccess {
            plain_transport: true,
            trusted_peer: true,
            direct_loopback: false,
            ..browser_access()
        };
        let (status, body) = step3_sign_in_again(&native, "work", trusted_network).await;
        assert_eq!(status, 202, "{body}");
        assert_eq!(body["job"]["provider"], "codex");
        assert_eq!(body["job"]["mode"], "signin-again");
        assert_eq!(body["job"]["accountId"], "codex:work");
        assert_eq!(body["job"]["platform"], "ubuntu");

        jobs.stop().await;
    }

    #[tokio::test]
    async fn step3_codex_signin_again_names_a_profile_without_a_pin() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().join("ccs");
        fs::create_dir_all(&root).unwrap();
        set_private(&root, 0o700);
        write_step3(&root, &[("loose", &"a".repeat(64), "loose@example.test")]);
        let switch = root.join("logins-step3.json");
        let mut unpinned: Value = serde_json::from_slice(&fs::read(&switch).unwrap()).unwrap();
        unpinned["codex"] = json!({});
        fs::write(&switch, unpinned.to_string()).unwrap();
        let (mut native, jobs) = start_native(&root).await;
        native.attach_test_codex_inventory(Some("ubuntu"), Arc::new(|_, _, _, _| Err("unused")));

        let (status, body) = step3_sign_in_again(&native, "loose", browser_access()).await;
        assert_eq!(status, 409, "{body}");
        assert_eq!(body["code"], "codex_not_pinned");

        jobs.stop().await;
    }

    #[tokio::test]
    async fn step3_pin_only_candidates_repair_refusal_and_damaged_manifest_http_flow() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().join("ccs");
        fs::create_dir_all(&root).unwrap();
        set_private(&root, 0o700);
        let work_id = "a".repeat(64);
        let team_id = "b".repeat(64);
        write_step3(&root, &[("work", &work_id, "work@example.test")]);
        login_rollback::pin_codex_as_agent(
            &root,
            "team",
            CodexPin {
                identity: team_id.clone(),
                email: "team@example.test".into(),
            },
        )
        .unwrap();

        let (mut native, jobs) = start_native(&root).await;
        let wid = work_id.clone();
        let tid = team_id.clone();
        native.attach_test_codex_inventory(
            Some("ubuntu"),
            Arc::new(move |_, _, verb, _| {
                assert_eq!(verb, "failover-inventory");
                Ok(json!({
                    "version": 1,
                    "action": "inventory",
                    "incompleteSelectors": [],
                    "candidates": [
                        {
                            "locator": "1".repeat(64),
                            "selectors": ["t3"],
                            "identity": {"kind": "codex-principal-v1", "key": wid},
                            "revision": "3".repeat(64),
                            "email": "work@example.test",
                            "plan": "pro"
                        },
                        {
                            "locator": "2".repeat(64),
                            "selectors": ["t3"],
                            "identity": {"kind": "codex-principal-v1", "key": tid},
                            "revision": "4".repeat(64),
                            "email": "team@example.test",
                            "plan": "pro"
                        }
                    ]
                }))
            }),
        );

        let (status, _, body) =
            read_reply(handle_candidates(&native, get_req("/api/accounts/codex-candidates")).await)
                .await;
        assert_eq!(status, 200);
        assert_eq!(body["candidates"].as_array().unwrap().len(), 1);
        assert_eq!(body["candidates"][0]["identity"], team_id);
        assert_eq!(body["candidates"][0]["pinnedName"], "team");

        let wrong_name = json!({
            "provider": "codex",
            "profileName": "other",
            "identity": team_id
        });
        let (status, _, body) =
            read_reply(add_codex(&native, wrong_name.as_object().unwrap(), false).await).await;
        assert_eq!(status, 409);
        assert_eq!(body["code"], "duplicate_identity");
        assert_eq!(body["pinnedName"], "team");
        assert!(body["error"].as_str().unwrap().contains("team"));

        let manifest = root.join("disabled-rollback/manifest.json");
        fs::create_dir_all(manifest.parent().unwrap()).unwrap();
        set_private(manifest.parent().unwrap(), 0o700);
        fs::write(&manifest, b"not-json").unwrap();
        set_private(&manifest, 0o600);
        let repair_body = json!({
            "provider": "codex",
            "profileName": "team",
            "identity": team_id
        });
        let (status, _, body) =
            read_reply(add_codex(&native, repair_body.as_object().unwrap(), false).await).await;
        assert_eq!(status, 500);
        assert_eq!(body["code"], "rollback_record_damaged");
        assert!(
            body["error"]
                .as_str()
                .unwrap()
                .contains("disabled-rollback/manifest.json")
        );
        fs::remove_file(&manifest).unwrap();

        let held = json!({
            "version": 1,
            "at": "2026-11-29T22:41:20Z",
            "restore": "aac-agent --logins-restore",
            "moved": [{
                "id": "0001",
                "kind": "codex-saved",
                "profile": "held",
                "from": root.join("codex-instances/held/auth.json").to_string_lossy(),
                "size": 10,
                "digest": "f".repeat(16)
            }]
        });
        fs::create_dir_all(manifest.parent().unwrap()).unwrap();
        set_private(manifest.parent().unwrap(), 0o700);
        fs::write(&manifest, serde_json::to_vec_pretty(&held).unwrap()).unwrap();
        set_private(&manifest, 0o600);
        let held_body = json!({
            "provider": "codex",
            "profileName": "held",
            "identity": team_id
        });
        let (status, _, body) =
            read_reply(add_codex(&native, held_body.as_object().unwrap(), false).await).await;
        assert_eq!(status, 409);
        assert_eq!(body["code"], "name_quarantined");
        assert!(body["error"].as_str().unwrap().contains("quarantine"));
        fs::remove_file(&manifest).unwrap();

        let (status, _, body) =
            read_reply(add_codex(&native, repair_body.as_object().unwrap(), false).await).await;
        assert_eq!(status, 201);
        assert_eq!(body["account"]["id"], "codex:team");
        assert!(
            aac_files::codex_registry::read(&root.join("codex-profiles.yaml"))
                .unwrap()
                .has("team")
        );

        let (status, _, body) =
            read_reply(handle_candidates(&native, get_req("/api/accounts/codex-candidates")).await)
                .await;
        assert_eq!(status, 200);
        assert!(body["candidates"].as_array().unwrap().is_empty());

        assert!(
            pin_rollback_failed_message("team", codex::PinRollbackState::Unpinned)
                .contains("without a pin")
        );
        assert!(
            pin_rollback_failed_message("team", codex::PinRollbackState::StillPinned)
                .contains("remains in the list and pinned")
        );
        assert!(
            pin_rollback_failed_message("team", codex::PinRollbackState::Unknown)
                .contains("could not be checked afterwards")
        );

        jobs.stop().await;
    }

    #[tokio::test]
    async fn add_rollback_failed_replies_carry_each_state_word() {
        for (state, word) in [
            (codex::PinRollbackState::Unpinned, "unpinned"),
            (codex::PinRollbackState::StillPinned, "stillPinned"),
            (codex::PinRollbackState::Unknown, "unknown"),
        ] {
            let (status, cache, body) = read_reply(pin_rollback_failed_reply("team", state)).await;
            assert_eq!(status, 500);
            assert_eq!(cache.as_deref(), Some("no-store"));
            assert_eq!(body["code"], "rollback_failed");
            assert_eq!(body["rollbackState"], word);
            assert!(
                body["error"]
                    .as_str()
                    .is_some_and(|message| !message.is_empty())
            );
        }
    }
}
