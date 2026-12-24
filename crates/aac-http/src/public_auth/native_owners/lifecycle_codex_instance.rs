use super::{NativeOwners, lifecycle_login};
use crate::{
    agent_transport::{Agents, Selector, VerbAnswer},
    public_auth::{Reply, error, now, storage},
    signin_callbacks,
};
use aac_agent::signin_session::process::relay_argv;
use aac_core::signin::ErrorCode;
use aac_files::login_rollback;
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::Arc,
};

const VERB: &str = "codex-signin";
const DEADLINE_MS: u64 = 58_000;
const TIMEOUT_MS: u64 = 60_000;
const REPLY_CAP: usize = 64 * 1024;

#[derive(Clone)]
pub(super) struct Instance {
    pub(super) name: String,
    pub(super) platform: &'static str,
    identity: String,
    email: String,
    computer: Selector,
    ccs: Option<PathBuf>,
}

#[derive(Clone, Copy)]
enum Step {
    Prepare,
    Install,
    Discard,
}

impl Step {
    fn word(self) -> &'static str {
        match self {
            Self::Prepare => "prepare",
            Self::Install => "install",
            Self::Discard => "discard",
        }
    }

    fn unanswered(self) -> ErrorCode {
        match self {
            Self::Prepare | Self::Discard => ErrorCode::ComputerUnreachable,
            Self::Install => ErrorCode::InstallUnconfirmed,
        }
    }
}

impl Instance {
    #[cfg(test)]
    pub(super) fn on_this_computer(name: &str, ccs: PathBuf) -> Self {
        Self {
            name: name.to_owned(),
            platform: "ubuntu",
            identity: "a".repeat(64),
            email: format!("{name}@example.test"),
            computer: Selector::usage("ubuntu", None),
            ccs: Some(ccs),
        }
    }

    async fn ask(&self, agents: &Arc<Agents>, step: Step, job: &str) -> Result<Value, ErrorCode> {
        let mut args = json!({
            "action": step.word(),
            "jobId": job,
            "identity": self.identity,
            "email": self.email,
        });
        if let Some(ccs) = &self.ccs {
            args["ccsDir"] = json!(ccs);
        }
        let answer = agents
            .call_verb(
                VERB,
                self.computer.clone(),
                args,
                DEADLINE_MS,
                TIMEOUT_MS,
                REPLY_CAP,
            )
            .await;
        match answer {
            VerbAnswer::Value(reply) if reply["status"] == "ok" => Ok(reply),
            VerbAnswer::Value(reply) => Err(reply["code"]
                .as_str()
                .and_then(ErrorCode::from_word)
                .unwrap_or(ErrorCode::UnexpectedOutput)),
            VerbAnswer::Outdated => Err(ErrorCode::AgentOutdated),
            VerbAnswer::Failed => Err(ErrorCode::WriteFailed),
            VerbAnswer::Unanswered => Err(step.unanswered()),
        }
    }

    pub(super) async fn command(
        &self,
        agents: &Arc<Agents>,
        job: &str,
    ) -> Result<Value, ErrorCode> {
        let reply = self.ask(agents, Step::Prepare, job).await?;
        let argv: Vec<String> = serde_json::from_value(reply["argv"].clone())
            .map_err(|_| ErrorCode::UnexpectedOutput)?;
        if self.computer.is_local() {
            let (file, args) = argv.split_first().ok_or(ErrorCode::UnexpectedOutput)?;
            let env = signin_callbacks::codex_passed_env(std::env::vars_os());
            return Ok(json!({"file": file, "args": args, "env": env, "pty": true}));
        }
        let relayed: Vec<OsString> = relay_argv(true, argv)
            .into_iter()
            .map(OsString::from)
            .collect();
        lifecycle_login::relayed_command(
            agents,
            &self.computer,
            &relayed,
            ErrorCode::ComputerUnreachable,
        )
        .await
    }

    pub(super) async fn install(
        &self,
        agents: &Arc<Agents>,
        job: &str,
    ) -> Result<Value, ErrorCode> {
        let reply = self.ask(agents, Step::Install, job).await?;
        Ok(json!({
            "accountId": format!("codex:{}", self.name),
            "email": reply["email"],
            "plan": reply["plan"],
        }))
    }

    pub(super) async fn discard(&self, agents: &Arc<Agents>, job: &str) {
        let _ = self.ask(agents, Step::Discard, job).await;
    }
}

pub(super) const COMPUTER_UNAVAILABLE: &str = "codex_computer_unavailable";

fn computer_unavailable(why: &str) -> Reply {
    error(409, COMPUTER_UNAVAILABLE, why)
}

fn platform(os: &str) -> Result<&'static str, Reply> {
    match os {
        "mac" => Ok("mac"),
        "windows" => Err(computer_unavailable(
            "AI Account Center cannot run a Codex sign-in on a Windows computer.",
        )),
        _ => Ok("ubuntu"),
    }
}

pub(super) fn computer_configured(root: &Path) -> bool {
    let id = aac_status::computers::t3_codex_computer_id();
    crate::dashboard_host::names(crate::dashboard_host::this_computer(), id)
        || aac_status::computers::resolve_ssh_route(root, id)
            .is_ok_and(|route| route.os != "windows")
}

pub(super) async fn locate(native: &NativeOwners, name: &str) -> Result<Instance, Reply> {
    let unavailable = || {
        error(
            500,
            "registry_unavailable",
            "Account list could not be read safely.",
        )
    };
    let usage = native.usage.as_ref().ok_or_else(unavailable)?;
    let root = native.agents.root().to_owned();
    let account = format!("codex:{name}");
    let cache = usage.cache.clone();
    let wanted = name.to_owned();
    let (pin, row_host) = tokio::task::spawn_blocking(move || {
        let pin = login_rollback::read_switch(&root)
            .ok()?
            .and_then(|switch| switch.codex)
            .and_then(|mut pins| pins.remove(&wanted));
        let at = now();
        let row_host = storage::iso(at)
            .and_then(|stamp| cache.merged_accounts(&stamp, at).ok())
            .into_iter()
            .flatten()
            .find(|row| row["id"] == account.as_str())
            .and_then(|row| row["host"].as_str().map(str::to_owned));
        Some((pin, row_host))
    })
    .await
    .ok()
    .flatten()
    .ok_or_else(unavailable)?;
    let pin = pin.ok_or_else(|| {
        error(
            409,
            "codex_not_pinned",
            "This Codex account is not tied to a T3 sign-in yet. Remove it and add it again.",
        )
    })?;
    let host = row_host.unwrap_or_else(|| usage.producer.codex_home_computer().to_owned());
    let named = Selector::usage("ubuntu", Some(&host));
    let (computer, platform) = if usage.producer.is_this_computer(&named) {
        let platform = platform(crate::dashboard_host::this_os())?;
        (Selector::usage(platform, None), platform)
    } else {
        let root = native.agents.root().to_owned();
        let route = tokio::task::spawn_blocking(move || {
            aac_status::computers::resolve_ssh_route(&root, &host)
        })
        .await
        .map_err(|_| unavailable())?
        .map_err(|why| computer_unavailable(why.message()))?;
        let platform = platform(&route.os)?;
        (Selector::usage(platform, Some(&route.id)), platform)
    };
    Ok(Instance {
        name: name.to_owned(),
        platform,
        identity: pin.identity,
        email: pin.email,
        ccs: computer.is_local().then(|| native.agents.root().to_owned()),
        computer,
    })
}
