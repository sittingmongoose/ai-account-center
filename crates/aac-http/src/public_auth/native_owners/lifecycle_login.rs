use super::{
    NativeOwners, lifecycle_antigravity as antigravity, lifecycle_codex as codex,
    lifecycle_jobs::Jobs,
    lifecycle_maintenance,
    lifecycle_registry::{antigravity_preflight, codex_cli},
    recheck,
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
use aac_core::signin::ErrorCode;
use serde_json::{Map, Value, json};
use std::{path::PathBuf, sync::Arc};

#[derive(Clone)]
pub(super) enum Flow {
    Codex {
        name: String,
        add: bool,
        cli: PathBuf,
    },
    Muse {
        source: Box<Source>,
        alias: String,
        home_id: Option<String>,
    },
    ClaudeOwn {
        name: String,
        account_id: String,
        expected_email: String,
        host: ClaudeOwnHost,
    },
    Antigravity {
        name: String,
        add: bool,
        stage: Option<Arc<antigravity::Stage>>,
    },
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
            Self::Muse { source, .. } => (
                "muse",
                "signin-again",
                Some(source.id.clone()),
                source.id.clone(),
                "mac",
            ),
            Self::ClaudeOwn {
                name,
                account_id,
                host,
                ..
            } => (
                "claude",
                "signin-again",
                Some(account_id.clone()),
                name.clone(),
                host.platform.as_str(),
            ),
            Self::Antigravity { name, add, .. } => (
                "antigravity",
                if *add { "add" } else { "signin-again" },
                (!*add).then(|| format!("antigravity:profile:{name}")),
                name.clone(),
                "ubuntu",
            ),
        };
        let now = now();
        let stamp = storage::iso(now)?;
        Some(DashboardSignInJob {
            id,
            provider: provider.into(),
            kind: if matches!(self, Self::Antigravity { .. } | Self::ClaudeOwn { .. }) {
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
            Self::Muse { alias, home_id, .. } => {
                let command = signin_callbacks::muse_commands(home_id.as_deref())
                    .and_then(|commands| commands["remoteLogin"].as_str().map(str::to_owned))
                    .ok_or(ErrorCode::WriteFailed)?;
                let command = agents
                    .interactive_command(
                        &Selector::usage("mac", Some(alias)),
                        &["/bin/sh".into(), "-c".into(), command.into()],
                    )
                    .await
                    .ok_or(ErrorCode::ToolMissing)?;
                let file = command.file.to_str().ok_or(ErrorCode::ToolMissing)?;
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
            Self::ClaudeOwn {
                name,
                expected_email: _,
                host,
                ..
            } => {
                let selector = host.selector();
                let health = agents
                    .call_value(
                        "health",
                        selector.clone(),
                        json!({}),
                        30_000,
                        30_000,
                        65_536,
                    )
                    .await;
                if let Some(code) = own_capability_error(health.as_ref()) {
                    return Err(code);
                }
                let staging = format!(".staging-{name}");
                let local = agents.is_local(&selector).await;
                let renew_host = aac_claude_renew::config::Host {
                    name: host.id.clone(),
                    os: match host.platform.as_str() {
                        "mac" => aac_claude_renew::config::Os::Mac,
                        "windows" => aac_claude_renew::config::Os::Windows,
                        _ => aac_claude_renew::config::Os::Linux,
                    },
                    ssh: host.ssh_host.clone(),
                    claude: None,
                };
                let script = if local {
                    let dir = claude_own_dir(agents.root(), &staging);
                    let root = agents.root().to_owned();
                    let staging_owned = staging.clone();
                    tokio::task::spawn_blocking(move || {
                        prepare_claude_own_dir(&root, &staging_owned)
                    })
                    .await
                    .map_err(|_| ErrorCode::WriteFailed)??;
                    let found = agents
                        .interactive_command(&selector, &["claude".into()])
                        .await
                        .ok_or(ErrorCode::ToolMissing)?;
                    let claude_path = found
                        .file
                        .to_str()
                        .ok_or(ErrorCode::ToolMissing)?
                        .to_owned();
                    aac_claude_renew::hostcmd::login(
                        &renew_host,
                        &claude_path,
                        &dir.to_string_lossy(),
                        false,
                    )
                } else {
                    aac_claude_renew::hostcmd::login_at_home(
                        &renew_host,
                        &format!("{}/{staging}", aac_core::signin::OWN_LOGINS_DIR),
                    )
                }
                .ok_or(ErrorCode::ToolMissing)?;
                let script = match &script {
                    aac_claude_renew::remote::Script::Sh(text)
                    | aac_claude_renew::remote::Script::Cmd(text) => text.clone(),
                    aac_claude_renew::remote::Script::Pwsh(_) => {
                        return Err(ErrorCode::ToolMissing);
                    }
                };
                let command = agents
                    .interactive_command(&selector, &["/bin/sh".into(), "-c".into(), script.into()])
                    .await
                    .ok_or(ErrorCode::ToolMissing)?;
                let file = command.file.to_str().ok_or(ErrorCode::ToolMissing)?;
                let argv = command
                    .args
                    .iter()
                    .map(|arg| arg.to_str())
                    .collect::<Option<Vec<_>>>()
                    .ok_or(ErrorCode::WriteFailed)?;
                let mut env: Map<_, _> = command
                    .env
                    .into_iter()
                    .filter_map(|(key, value)| {
                        Some((
                            key.into_string().ok()?,
                            Value::String(value.into_string().ok()?),
                        ))
                    })
                    .collect();
                env.insert("TERM".into(), json!("dumb"));
                env.insert("NO_COLOR".into(), json!("1"));
                Ok(json!({"file":file,"args":argv,"env":env,"pty":false}))
            }
            Self::Antigravity { name, stage, .. } => {
                let root = agents.root().to_owned();
                let id = id.to_owned();
                let name = name.clone();
                let (prepared, command) = tokio::task::spawn_blocking(move || {
                    antigravity::Stage::prepare(root, &id, &name)
                })
                .await
                .map_err(|_| ErrorCode::WriteFailed)??;
                *stage = Some(Arc::new(prepared));
                Ok(command)
            }
        }
    }

    pub(super) fn origins(&self) -> &'static [&'static str] {
        match self {
            Self::Codex { .. } => &["https://auth.openai.com"],
            Self::Muse { .. } => &[
                "https://dev.meta.ai",
                "https://auth.meta.com",
                "https://www.meta.ai",
            ],
            Self::Antigravity { .. } => &[antigravity::ORIGIN],
            Self::ClaudeOwn { .. } => &["https://claude.ai", "https://claude.com"],
        }
    }

    pub(super) async fn install(
        &self,
        native: &NativeOwners,
        jobs: Arc<Jobs>,
        id: &str,
    ) -> Result<Value, ErrorCode> {
        if jobs.stopped(id) {
            return Err(ErrorCode::Timeout);
        }
        let agents = &native.agents;
        match self {
            Self::Codex { name, add, .. } => {
                let name = name.clone();
                let add = *add;
                let root = agents.root().to_owned();
                let id = id.to_owned();
                tokio::task::spawn_blocking(move||{
                    let stamp=storage::iso(now()).ok_or(ErrorCode::WriteFailed)?;
                    let identity=codex::install(&root,&id,&name,add,&stamp,||jobs.stopped(&id))?;
                    Ok(json!({"accountId":format!("codex:{name}"),"email":identity.email,"plan":identity.plan}))
                }).await.map_err(|_|ErrorCode::WriteFailed)?
            }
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
                    return Err(ErrorCode::WriteFailed);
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
                    .ok_or(ErrorCode::WriteFailed)?;
                let email = email.trim();
                if jobs.stopped(id) || !signin_callbacks::muse_email_valid(email) {
                    return Err(ErrorCode::WriteFailed);
                }
                Ok(json!({"accountId":source.id,"email":email,"plan":null}))
            }
            Self::ClaudeOwn {
                name,
                account_id,
                expected_email,
                host,
            } => {
                let selector = host.selector();
                let mut args = json!({
                    "name": name,
                    "staging": format!(".staging-{name}"),
                    "expectedEmail": expected_email,
                });
                if agents.is_local(&selector).await
                    && let Some(obj) = args.as_object_mut()
                {
                    obj.insert("ccsDir".into(), json!(agents.root().to_string_lossy()));
                }
                let reply = agents
                    .call_value("claude-own-install", selector, args, 60_000, 60_000, 65_536)
                    .await;
                match reply {
                    Some(value) if value["email"].as_str().is_some() => {
                        Ok(json!({"accountId":account_id,"email":value["email"]}))
                    }
                    Some(value) => Err(value["error"]
                        .as_str()
                        .and_then(ErrorCode::from_word)
                        .unwrap_or(ErrorCode::WriteFailed)),
                    None => Err(ErrorCode::AgentUnreachable),
                }
            }
            Self::Antigravity { name, add, stage } => {
                let stage = stage.clone().ok_or(ErrorCode::WriteFailed)?;
                let name = name.clone();
                let add = *add;
                let native = native.clone();
                let id = id.to_owned();
                tokio::task::spawn_blocking(move || {
                    let identity =
                        antigravity::install(&native, &stage, &name, add, || jobs.stopped(&id))?;
                    Ok(json!({"accountId":format!("antigravity:profile:{name}"),
                        "email":identity.email}))
                })
                .await
                .map_err(|_| ErrorCode::WriteFailed)?
            }
        }
    }

    pub(super) async fn cleanup(self, native: &NativeOwners, root: PathBuf, id: String) {
        match self {
            Self::Codex { .. } => {
                let _ = tokio::task::spawn_blocking(move || codex::cleanup(&root, &id)).await;
            }
            Self::Antigravity { stage, .. } => {
                let _ = tokio::task::spawn_blocking(move || drop(stage)).await;
            }
            Self::Muse { .. } => {}
            Self::ClaudeOwn { name, host, .. } => {
                let selector = host.selector();
                let mut args = json!({ "name": format!(".staging-{name}") });
                if native.agents.is_local(&selector).await
                    && let Some(obj) = args.as_object_mut()
                {
                    obj.insert(
                        "ccsDir".into(),
                        json!(native.agents.root().to_string_lossy()),
                    );
                }
                let _ = native
                    .agents
                    .call_value("claude-own-remove", selector, args, 60_000, 60_000, 65_536)
                    .await;
            }
        }
    }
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

pub(super) fn own_login_name(account_id: &str) -> String {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    let encoded = URL_SAFE_NO_PAD.encode(account_id.as_bytes());
    if encoded.is_empty() {
        aac_core::sha256_hex(account_id)
    } else {
        encoded
    }
}

pub(super) fn claude_own_dir(root: &std::path::Path, name: &str) -> PathBuf {
    root.join(aac_core::signin::OWN_LOGINS_DIR).join(name)
}

fn prepare_claude_own_dir(root: &std::path::Path, name: &str) -> Result<(), ErrorCode> {
    let store = root.join(aac_core::signin::OWN_LOGINS_DIR);
    let dir = store.join(name);
    std::fs::create_dir_all(&dir).map_err(|_| ErrorCode::WriteFailed)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&store, std::fs::Permissions::from_mode(0o700));
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

#[derive(Clone)]
pub(super) struct ClaudeOwnHost {
    pub(super) id: String,
    pub(super) platform: String,
    pub(super) ssh_host: Option<String>,
}
impl ClaudeOwnHost {
    pub(super) fn selector(&self) -> Selector {
        Selector::usage(&self.platform, self.ssh_host.as_deref())
    }
}

pub(super) async fn claude_own_host(native: &NativeOwners) -> Option<ClaudeOwnHost> {
    let hosts = native.agents.usage_hosts().await;
    hosts
        .into_iter()
        .min_by(|a, b| {
            crate::account_usage::coordinator::usage_rank(&a.id)
                .cmp(&crate::account_usage::coordinator::usage_rank(&b.id))
                .then_with(|| a.id.cmp(&b.id))
        })
        .map(|host| ClaudeOwnHost {
            id: host.id,
            platform: host.platform.to_owned(),
            ssh_host: host.alias,
        })
}

pub(super) fn own_capability_error(reply: Option<&Value>) -> Option<ErrorCode> {
    match reply {
        None => Some(ErrorCode::AgentUnreachable),
        Some(value) => {
            let supported = value["agent"]["features"]
                .as_array()
                .is_some_and(|features| {
                    features
                        .iter()
                        .any(|feature| feature.as_str() == Some("claude-own-signin"))
                });
            if supported {
                None
            } else {
                Some(ErrorCode::AgentNeedsUpdate)
            }
        }
    }
}

async fn claude_own_terminal_command(
    native: &NativeOwners,
    host: &ClaudeOwnHost,
    name: &str,
) -> String {
    let staging = format!(".staging-{name}");
    let selector = host.selector();
    let local = native.agents.is_local(&selector).await;
    let renew_host = aac_claude_renew::config::Host {
        name: host.id.clone(),
        os: match host.platform.as_str() {
            "mac" => aac_claude_renew::config::Os::Mac,
            "windows" => aac_claude_renew::config::Os::Windows,
            _ => aac_claude_renew::config::Os::Linux,
        },
        ssh: host.ssh_host.clone(),
        claude: None,
    };
    let script = if local {
        let dir = claude_own_dir(native.agents.root(), &staging);
        aac_claude_renew::hostcmd::login(&renew_host, "claude", &dir.to_string_lossy(), false)
    } else {
        aac_claude_renew::hostcmd::login_at_home(
            &renew_host,
            &format!("{}/{staging}", aac_core::signin::OWN_LOGINS_DIR),
        )
    };
    let text = match &script {
        Some(aac_claude_renew::remote::Script::Sh(text))
        | Some(aac_claude_renew::remote::Script::Cmd(text)) => text.clone(),
        _ => {
            return format!(
                "claude auth login (folder {}/{staging})",
                aac_core::signin::OWN_LOGINS_DIR
            );
        }
    };
    match host.ssh_host.as_deref() {
        Some(alias) if !local => ssh_terminal_command(alias, &text),
        _ => text,
    }
}

fn ssh_terminal_command(alias: &str, script: &str) -> String {
    let quoted = script.replace('\'', "'\\''");
    format!("ssh {alias} '{quoted}'")
}

pub(super) async fn delete_claude_own_login(
    native: &NativeOwners,
    account_id: &str,
) -> Option<String> {
    let name = own_login_name(account_id);
    let note = |host_id: &str| {
        format!(
            "The account was removed, but its AAC sign-in on {host_id} could not be deleted. It is not read again; delete {}/{name} there when convenient.",
            aac_core::signin::OWN_LOGINS_DIR
        )
    };
    let Some(host) = claude_own_host(native).await else {
        return Some(note("that computer"));
    };
    let selector = host.selector();
    let mut args = json!({"name": name});
    if native.agents.is_local(&selector).await
        && let Some(obj) = args.as_object_mut()
    {
        obj.insert(
            "ccsDir".into(),
            json!(native.agents.root().to_string_lossy()),
        );
    }
    let reply = native
        .agents
        .call_value("claude-own-remove", selector, args, 60_000, 60_000, 65_536)
        .await;
    match reply {
        Some(value) if value["removed"] == true || value["missing"] == true => None,
        _ => Some(note(&host.id)),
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
    if !body.is_empty() {
        return lifecycle::invalid_action_body();
    }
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
            let (Some(host), Some(email)) = (
                claude_own_host(native).await,
                crate::account_usage::producer::claude_bound_email(&root, &id),
            ) else {
                return guide("open-app", json!(["mac", "windows"]));
            };
            let name = own_login_name(&id);
            if !secure {
                return terminal(
                    &host.platform,
                    &claude_own_terminal_command(native, &host, &name).await,
                );
            }
            return start(
                native,
                Flow::ClaudeOwn {
                    name,
                    account_id: id,
                    expected_email: email,
                    host,
                },
            );
        }
        if let Some(name) = id.strip_prefix("codex:") {
            let state_root = root.to_owned();
            let step3 = tokio::task::spawn_blocking(move || codex::step3_state(&state_root))
                .await
                .unwrap_or(codex::Step3State::Damaged);
            match step3 {
                codex::Step3State::Active => {
                    return error(
                        409,
                        "step3_t3_signin",
                        "Codex accounts sign in through T3 on your computer while Central Logins step 3 is active.",
                    );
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
                json!({"step3": false, "host": null, "candidates": []}),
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
            }),
        )),
        Err("step3_damaged") => error(
            500,
            "step3_damaged",
            "The Central Logins switch file cannot be read safely.",
        ),
        Err("step3_off") => super::no_store(response(
            200,
            json!({"step3": false, "host": null, "candidates": []}),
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
            "The Codex pin failed and codex-profiles.yaml could not be restored; {name} is still listed in codex-profiles.yaml without a pin."
        ),
        codex::PinRollbackState::StillPinned => format!(
            "The Codex pin reported an error after logins-step3.json was updated and rollback failed; {name} remains pinned in both logins-step3.json and codex-profiles.yaml."
        ),
        codex::PinRollbackState::Unknown => format!(
            "The Codex pin failed and logins-step3.json could not be verified afterwards; codex-profiles.yaml still lists {name}. Reload to check."
        ),
    }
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
                Ok(Err(codex::Step3PinError::RollbackFailed(state))) => error(
                    500,
                    "rollback_failed",
                    &pin_rollback_failed_message(name, state),
                ),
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
    let gate = tokio::task::spawn_blocking(move || {
        let unavailable = || error(500, "registry_unavailable", "Account list could not be read safely.");
        let (_document, parsed) = antigravity::current(&root).map_err(|_| unavailable())?;
        if add && parsed.as_ref().is_some_and(|parsed| parsed.profile(&name).is_some()) {
            return Err(error(409, "id_in_use", "That name is already used by another account."));
        }
        if add && parsed.as_ref().is_some_and(|parsed| parsed.profiles.len() >= 16) {
            return Err(error(409,"too_many_accounts","This provider already has the most accounts allowed."));
        }
        let fallback = format!("ai-account-center antigravity signin {name}");
        let home = std::env::home_dir();
        let preflight = secure.then(|| antigravity_preflight(home.as_deref())).flatten();
        if add && !secure {
            return Err(terminal("ubuntu", &fallback));
        }
        if preflight == Some("tool_missing") {
            return Err(error(409, "tool_missing", "The sign-in tool is not installed on the dashboard computer."));
        }
        let race = || {
            let lock = aac_files::read::entry_exists(&root.join("antigravity-profiles/.transaction-lock"))
                .map_err(|_| unavailable())?;
            if lock {
                return Err(error(409,"activation_running","Another change to these saved logins is running. Wait for it to finish."));
            }
            if lifecycle_maintenance::antigravity_signin_running(&root, &name) {
                return Err(error(409,"signin_running","A sign-in for this account is running."));
            }
            Ok(())
        };
        if !add { race()?; }
        if !secure {
            return Err(terminal("ubuntu", &fallback));
        }
        if preflight.is_some() {
            return Err(super::no_store(response(409, json!({
                "error":"Sign in to this provider from a terminal on Ubuntu with the command shown.",
                "code":"preflight_failed","fallback":{"kind":"terminal","host":"ubuntu","command":fallback}
            }))));
        }
        if add { race()?; }
        Ok(Flow::Antigravity { name, add, stage: None })
    }).await;
    match gate {
        Ok(Ok(flow)) => start(native, flow),
        Ok(Err(reply)) => reply,
        Err(_) => error(
            500,
            "registry_unavailable",
            "Account list could not be read safely.",
        ),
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

    #[tokio::test]
    async fn removal_when_the_own_agent_cannot_be_reached_says_not_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let (native, jobs) = start_native(dir.path()).await;
        let note = super::delete_claude_own_login(&native, "claude:gmail").await;
        jobs.stop().await;
        let name = super::own_login_name("claude:gmail");
        let note = note.expect("removal keeps the account and explains the sign-in");
        assert!(
            note.starts_with("The account was removed, but its AAC sign-in on "),
            "{note}"
        );
        assert!(
            note.ends_with(&format!(
                " could not be deleted. It is not read again; delete {}/{name} there when convenient.", aac_core::signin::OWN_LOGINS_DIR)
            ),
            "{note}"
        );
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
            json!({"step3": false, "host": null, "candidates": []})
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

    #[tokio::test]
    async fn step3_codex_signin_again_returns_409_step3_t3_signin() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().join("ccs");
        fs::create_dir_all(&root).unwrap();
        set_private(&root, 0o700);
        let existing_id = "a".repeat(64);
        write_step3(&root, &[("work", &existing_id, "work@example.test")]);
        let (native, jobs) = start_native(&root).await;

        let (status, _, body) = read_reply(
            handle(
                &native,
                "codex:work",
                post_req("/api/accounts/codex:work/signin-again", json!({})),
            )
            .await,
        )
        .await;
        assert_eq!(status, 409);
        assert_eq!(body["code"], "step3_t3_signin");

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
                .contains("remains pinned in both")
        );
        assert!(
            pin_rollback_failed_message("team", codex::PinRollbackState::Unknown)
                .contains("could not be verified")
        );

        jobs.stop().await;
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod own_name_tests {
    use super::{own_capability_error, own_login_name};
    use aac_core::signin::ErrorCode;
    use serde_json::json;

    #[test]
    fn agent_capability_mapping_is_honest() {
        assert_eq!(
            own_capability_error(None),
            Some(ErrorCode::AgentUnreachable)
        );
        assert_eq!(
            own_capability_error(Some(&json!({"agent":{"features":[]}}))),
            Some(ErrorCode::AgentNeedsUpdate)
        );
        assert_eq!(
            own_capability_error(Some(&json!({"agent":{"features":["claude-own-signin"]}}))),
            None
        );
    }

    #[cfg(unix)]
    #[test]
    fn printed_terminal_command_runs_through_ssh() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let record = dir.path().join("argv.txt");
        let fake = bin.join("ssh");
        std::fs::write(
            &fake,
            format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > {}\n", record.display()),
        )
        .unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let printed = super::ssh_terminal_command("ubuntu-vm", "echo 'hi there'");
        let path = format!("{}:/usr/bin:/bin", bin.display());
        let status = std::process::Command::new("sh")
            .arg("-c")
            .arg(&printed)
            .env("PATH", &path)
            .status()
            .unwrap();
        assert!(status.success(), "printed command runs: {printed}");
        let argv = std::fs::read_to_string(&record).unwrap();
        let lines: Vec<&str> = argv.lines().collect();
        assert_eq!(lines.first(), Some(&"ubuntu-vm"), "{argv}");
        assert_eq!(lines.get(1), Some(&"echo 'hi there'"), "{argv}");
    }

    #[test]
    fn own_login_names_are_unique_per_account() {
        assert_ne!(
            own_login_name("claude:me.work"),
            own_login_name("claude:me-work")
        );
        assert_ne!(
            own_login_name("claude:me/work"),
            own_login_name("claude:me-work")
        );
        assert_eq!(
            own_login_name("claude:gmail"),
            own_login_name("claude:gmail")
        );
    }
    #[cfg(unix)]
    async fn agent_call_e2e(verb: &str, args: serde_json::Value) -> serde_json::Value {
        let payload = json!({"protocol":1,"verb":verb,"id":"e2e","deadlineMs":60000,"args":args})
            .to_string()
            + "\n";
        let mut output = Vec::new();
        let code = aac_agent::run(tokio::io::BufReader::new(payload.as_bytes()), &mut output)
            .await
            .expect("agent run");
        assert_eq!(code, 0, "agent verb {verb}");
        let text = String::from_utf8(output).expect("agent event utf8");
        let event: serde_json::Value = serde_json::from_str(&text).expect("agent event");
        event["value"].clone()
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn remote_own_signin_runs_on_the_data_chosen_host_end_to_end() {
        if std::env::var("AAC_E2E_CHILD").is_err() {
            let exe = std::env::current_exe().unwrap();
            let out = std::process::Command::new(exe)
                .args([
                    "--exact",
                    "public_auth::native_owners::lifecycle_login::own_name_tests::remote_own_signin_runs_on_the_data_chosen_host_end_to_end",
                    "--nocapture",
                ])
                .env("AAC_E2E_CHILD", "1")
                .env("AAC_DASHBOARD_COMPUTER", "none")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "off-host child failed:\n{}",
                String::from_utf8_lossy(&out.stderr)
            );
            return;
        }
        use crate::public_auth::{DashboardEvents, HubCache, native_owners::Groups};
        use std::os::unix::fs::PermissionsExt;
        use std::sync::Weak;

        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        let (tx, _rx) = tokio::sync::broadcast::channel(1);
        let (native, _jobs) = super::NativeOwners::start(
            root.clone(),
            Groups::default(),
            HubCache::default(),
            DashboardEvents(tx),
            Weak::new(),
            std::sync::Arc::new(
                crate::agent_transport::Agents::new(root.clone()).with_fixture_registry(),
            ),
        )
        .unwrap();

        let host = super::claude_own_host(&native)
            .await
            .expect("host chosen from data");
        assert_eq!(
            host.id, "ubuntu",
            "the lowest usage rank serves the own sign-in"
        );
        assert_eq!(
            host.ssh_host.as_deref(),
            Some("ubuntu"),
            "chosen host is remote"
        );

        let name = own_login_name("claude:gmail");
        let command = super::claude_own_terminal_command(&native, &host, &name).await;
        assert!(command.starts_with("ssh ubuntu '"), "{command}");

        let ubuntu_home = dir.path().join("ubuntu-home");
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let write_exe = |path: &std::path::Path, text: &str| {
            std::fs::write(path, text).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        write_exe(
            &bin.join("ssh"),
            "#!/bin/sh\nshift\nexec /bin/sh -c \"$1\"\n",
        );
        write_exe(
            &bin.join("claude"),
            "#!/bin/sh\nmkdir -p \"$CLAUDE_CONFIG_DIR\" || exit 1\nprintf '%s' '{\"oauthAccount\":{\"emailAddress\":\"owner@example.test\",\"accountUuid\":\"22222222-2222-2222-2222-222222222222\",\"organizationUuid\":\"33333333-3333-3333-3333-333333333333\"}}' > \"$CLAUDE_CONFIG_DIR/.claude.json\"\nprintf '%s' '{\"claudeAiOauth\":{\"accessToken\":\"fake-access\",\"refreshToken\":\"fake-refresh\",\"expiresAt\":9000000000000,\"refreshTokenExpiresAt\":9000000000000}}' > \"$CLAUDE_CONFIG_DIR/.credentials.json\"\n",
        );
        let path = format!("{}:/usr/bin:/bin", bin.display());
        let status = std::process::Command::new("sh")
            .arg("-c")
            .arg(&command)
            .env("PATH", &path)
            .env("HOME", &ubuntu_home)
            .env_remove("CCS_HOME")
            .env_remove("CCS_DIR")
            .status()
            .unwrap();
        assert!(status.success(), "printed command runs: {command}");
        let ccs = ubuntu_home.join(".ccs");
        let staging = ccs
            .join(aac_core::signin::OWN_LOGINS_DIR)
            .join(format!(".staging-{name}"));
        assert!(
            staging.join(".credentials.json").exists(),
            "the fake claude wrote the staging login on the chosen host"
        );

        let installed = agent_call_e2e(
            "claude-own-install",
            json!({
                "name": name,
                "staging": format!(".staging-{name}"),
                "expectedEmail": "owner@example.test",
                "ccsDir": ccs,
            }),
        )
        .await;
        assert_eq!(installed["email"], "owner@example.test", "{installed}");
        let installed_dir = ccs.join(aac_core::signin::OWN_LOGINS_DIR).join(&name);
        assert!(installed_dir.join(".credentials.json").exists());

        let inventory = agent_call_e2e(
            "failover-inventory",
            json!({"version":1,"action":"inventory","provider":"claude","homeDir":ubuntu_home}),
        )
        .await;
        let wanted = format!("aac-own-login:{name}");
        assert!(
            inventory["candidates"]
                .as_array()
                .expect("candidates")
                .iter()
                .any(|c| c["selectors"]
                    .as_array()
                    .is_some_and(|ss| ss.iter().any(|v| v.as_str() == Some(wanted.as_str())))),
            "the installed own login is read back as a source: {inventory}"
        );
        assert!(
            !inventory.to_string().contains("fake-access"),
            "no token reaches the inventory reply"
        );

        let removed =
            agent_call_e2e("claude-own-remove", json!({"name": name, "ccsDir": ccs})).await;
        assert_eq!(removed["removed"], true, "{removed}");
        assert!(
            !installed_dir.exists(),
            "removal deletes the whole own folder"
        );
    }
}
