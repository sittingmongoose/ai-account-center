use super::{
    NativeOwners,
    lifecycle_held::{self, Held, Step},
    lifecycle_jobs::Jobs,
};
use crate::{
    agent_transport::{Agents, Selector},
    public_auth::{Reply, error},
};
use aac_core::signin::ErrorCode;
use aac_files::login_rollback;
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};

const VERB: &str = "codex-signin";

#[derive(Clone)]
pub(super) struct Instance {
    pub(super) name: String,
    pub(super) platform: &'static str,
    pub(super) held: Held,
}

impl Instance {
    #[cfg(test)]
    pub(super) fn on_this_computer(name: &str, ccs: std::path::PathBuf) -> Self {
        Self {
            name: name.to_owned(),
            platform: "ubuntu",
            held: Held::new(
                VERB,
                true,
                Selector::usage("ubuntu", None),
                &ccs,
                json!({"identity": "a".repeat(64), "email": format!("{name}@example.test")}),
            ),
        }
    }

    pub(super) async fn install(
        &self,
        agents: &Arc<Agents>,
        jobs: &Jobs,
        job: &str,
    ) -> Result<Value, ErrorCode> {
        if !jobs.commit(job) {
            return Err(ErrorCode::Timeout);
        }
        let reply = self.held.ask(agents, Step::Install, job).await?;
        Ok(json!({
            "accountId": format!("codex:{}", self.name),
            "email": reply["email"],
            "plan": reply["plan"],
        }))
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

pub(super) fn computer_configured(here: Option<&str>, root: &Path) -> bool {
    let id = aac_status::computers::t3_codex_computer_id();
    crate::dashboard_host::names(here, id)
        || aac_status::computers::resolve_ssh_route(root, id)
            .is_ok_and(|route| route.os != "windows")
}

pub(super) async fn locate(
    native: &NativeOwners,
    name: &str,
    home_key: Option<String>,
) -> Result<Instance, Reply> {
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
    let (pin, pins, row_host) = tokio::task::spawn_blocking(move || {
        let mut pins = login_rollback::read_switch(&root)
            .ok()?
            .and_then(|switch| switch.codex)?;
        let pin = pins.remove(&wanted);
        Some((pin, pins, lifecycle_held::row_host(&cache, &account)))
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
    let (computer, platform, elsewhere) = if usage.producer.is_this_computer(&named) {
        let platform = platform(crate::dashboard_host::this_os())?;
        (Selector::usage(platform, None), platform, None)
    } else {
        let root = native.agents.root().to_owned();
        let route = tokio::task::spawn_blocking(move || {
            aac_status::computers::resolve_ssh_route(&root, &host)
        })
        .await
        .map_err(|_| unavailable())?
        .map_err(|why| computer_unavailable(why.message()))?;
        let platform = platform(&route.os)?;
        (
            Selector::usage(platform, Some(&route.id)),
            platform,
            Some(route.id),
        )
    };
    if let Some(key) = &home_key {
        let shared_address = pins.values().any(|other| {
            other.identity != pin.identity && other.email.eq_ignore_ascii_case(&pin.email)
        });
        let offer = usage
            .producer
            .codex_homes(platform, elsewhere.as_deref())
            .await
            .and_then(|inventory| {
                inventory["homes"]
                    .as_array()?
                    .iter()
                    .find(|home| home["key"].as_str() == Some(key.as_str()))
                    .and_then(|home| {
                        home["offers"].as_array()?.iter().find(|offer| {
                            offer["identity"].as_str() == Some(pin.identity.as_str())
                        })
                    })
                    .cloned()
            })
            .ok_or_else(|| {
                error(
                    409,
                    "codex_home_not_offered",
                    "This home no longer offers a sign-in to this Codex account. Reload and try again.",
                )
            })?;
        if offer["proof"] == "name" && shared_address {
            return Err(error(
                409,
                "codex_address_ambiguous",
                "Two Codex accounts use this address, so AAC cannot tell which one this home belongs to. Sign in again without choosing a home, or remove one of the two accounts.",
            ));
        }
    }
    let mut account = json!({"identity": pin.identity, "email": pin.email});
    if let Some(home_key) = home_key {
        account["homeKey"] = json!(home_key);
    }
    Ok(Instance {
        name: name.to_owned(),
        platform,
        held: Held::new(VERB, true, computer, native.agents.root(), account),
    })
}
