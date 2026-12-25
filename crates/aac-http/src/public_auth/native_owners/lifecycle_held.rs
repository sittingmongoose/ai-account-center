use super::lifecycle_login;
use crate::{
    account_usage::AccountUsageCache,
    agent_transport::{Agents, Selector, VerbAnswer},
    public_auth::{now, storage},
    signin_callbacks,
};
use aac_agent::signin_session::process::relay_argv;
use aac_core::signin::ErrorCode;
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::Arc,
};

const DEADLINE_MS: u64 = 58_000;
const TIMEOUT_MS: u64 = 60_000;
const REPLY_CAP: usize = 64 * 1024;

#[derive(Clone, Copy)]
pub(super) enum Step {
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

#[derive(Clone)]
pub(super) struct Held {
    verb: &'static str,
    terminal: bool,
    computer: Selector,
    ccs: Option<PathBuf>,
    account: Value,
}

impl Held {
    pub(super) fn new(
        verb: &'static str,
        terminal: bool,
        computer: Selector,
        root: &Path,
        account: Value,
    ) -> Self {
        Self {
            verb,
            terminal,
            ccs: computer.is_local().then(|| root.to_owned()),
            computer,
            account,
        }
    }

    pub(super) fn computer_name(&self) -> String {
        computer_name(self.computer.ssh_host.as_deref())
    }

    pub(super) async fn ask(
        &self,
        agents: &Arc<Agents>,
        step: Step,
        job: &str,
    ) -> Result<Value, ErrorCode> {
        let mut args = self.account.clone();
        args["action"] = json!(step.word());
        args["jobId"] = json!(job);
        if let Some(ccs) = &self.ccs {
            args["ccsDir"] = json!(ccs);
        }
        let answer = agents
            .call_verb(
                self.verb,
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
            let terminal = self.terminal;
            let argv = if terminal {
                argv
            } else {
                relay_argv(false, argv)
            };
            let (file, args) = argv.split_first().ok_or(ErrorCode::UnexpectedOutput)?;
            let env = signin_callbacks::signin_passed_env(std::env::vars_os());
            return Ok(json!({"file": file, "args": args, "env": env, "pty": terminal}));
        }
        let relayed: Vec<OsString> = relay_argv(self.terminal, argv)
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

    pub(super) async fn discard(&self, agents: &Arc<Agents>, job: &str) {
        if let Err(code) = self.ask(agents, Step::Discard, job).await {
            tracing::warn!(
                code = code.word(),
                "{}",
                aac_core::signin::LEFT_STAGED_HOME
            );
        }
    }
}

pub(super) fn computer_name(named: Option<&str>) -> String {
    named
        .or(crate::dashboard_host::this_computer())
        .map_or_else(
            || "that computer".to_owned(),
            |name| {
                let machine = aac_status::computers::exact_computer(name).unwrap_or(name);
                aac_status::computers::machine_label(machine).to_owned()
            },
        )
}

pub(super) fn row_host(cache: &AccountUsageCache, account: &str) -> Option<String> {
    let at = now();
    storage::iso(at)
        .and_then(|stamp| cache.merged_accounts(&stamp, at).ok())
        .into_iter()
        .flatten()
        .find(|row| row["id"] == account)
        .and_then(|row| row["host"].as_str().map(str::to_owned))
}
