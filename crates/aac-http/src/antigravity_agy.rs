//! Saved Antigravity profile quotas through an agent-side `agy usage --json` read.

use crate::agent_transport::Agents;
use crate::collection::{Collection, Verb};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::sync::Arc;

pub(crate) const OWNER_HOST_ID: &str = "ubuntu";
const NO_AGENT_MESSAGE: &str = "Antigravity limits need agy on a computer with the AAC agent.";
const UNAVAILABLE_MESSAGE: &str = "Could not read Antigravity limits.";

pub(crate) struct ProfileAsk<'a> {
    pub(crate) profile_id: &'a str,
    pub(crate) email: &'a str,
    pub(crate) identity_key: &'a str,
    pub(crate) credential_revision: &'a str,
}

fn reply_reason(reply: &Value) -> Option<&str> {
    reply.get("reason").and_then(Value::as_str).filter(|text| {
        !text.is_empty()
            && text.chars().count() <= 200
            && !text.chars().any(|c| c < '\u{20}' || c == '\u{7f}')
    })
}

fn base_snapshot(profile: &ProfileAsk<'_>) -> Value {
    json!({
        "profileId": profile.profile_id,
        "identityKey": profile.identity_key,
        "credentialRevision": profile.credential_revision,
        "status": "unavailable",
        "email": profile.email,
        "fetchedAt": Value::Null,
        "sampledAt": Value::Null,
        "windows": [],
        "source": "native-consumer",
        "identityVerified": false,
        "identityValidation": "unavailable",
        "pools": [],
    })
}

pub(crate) fn snapshot(profile: &ProfileAsk<'_>, reply: Option<&Value>, now_ms: i64) -> Value {
    let mut snap = base_snapshot(profile);
    let Some(reply) = reply else {
        snap["message"] = json!(NO_AGENT_MESSAGE);
        return snap;
    };
    let reason = reply_reason(reply);
    match reply.get("status").and_then(Value::as_str) {
        Some("ok") => {
            let windows: Vec<Value> = reply
                .get("windows")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter(|window| window.is_object())
                        .take(64)
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            if windows.is_empty() {
                snap["message"] = json!(reason.unwrap_or(UNAVAILABLE_MESSAGE));
                return snap;
            }
            let stamp = aac_num::py::iso_seconds(now_ms.div_euclid(1000));
            snap["status"] = json!("fresh");
            snap["fetchedAt"] = stamp.clone().map_or(Value::Null, |s| json!(s));
            snap["sampledAt"] = snap["fetchedAt"].clone();
            snap["windows"] = Value::Array(windows);
            snap["identityVerified"] = json!(true);
            snap["identityValidation"] = json!("verified");
            snap["quotaMethod"] = json!(aac_agent::agy_usage::METHOD_AGY_USAGE);
            snap
        }
        Some("needs_sign_in") => {
            snap["status"] = json!("needs_sign_in");
            snap["identityValidation"] = json!("needs_sign_in");
            snap["message"] =
                json!(reason.unwrap_or("Sign in with Google to see Antigravity limits."));
            snap
        }
        Some("no_quota_plan") => {
            snap["status"] = json!("no_quota");
            snap
        }
        _ => {
            snap["message"] = json!(reason.unwrap_or(UNAVAILABLE_MESSAGE));
            snap
        }
    }
}

async fn ask_agents(
    agents: Arc<Agents>,
    collection: Arc<Collection>,
    verb: &'static Verb,
    args: Value,
    alone: bool,
) -> Result<Value, &'static str> {
    let owner = agents
        .usage_hosts()
        .await
        .into_iter()
        .find(|host| host.agent_available && host.id == OWNER_HOST_ID)
        .ok_or("unavailable")?;
    let (platform, alias) = (owner.platform, owner.alias.as_deref());
    if alone {
        collection
            .read_value_alone(agents.clone(), platform, alias, verb, &args)
            .await
    } else {
        collection
            .read_value(agents.clone(), platform, alias, verb, &args)
            .await
    }
}

fn asked(
    (agents, collection): (&Arc<Agents>, &Arc<Collection>),
    verb: &'static Verb,
    (profile_id, credential_bytes): (&str, &[u8]),
    mut args: Value,
    alone: bool,
) -> Result<Value, &'static str> {
    let handle = tokio::runtime::Handle::try_current().map_err(|_| "unavailable")?;
    args["profileId"] = json!(profile_id);
    args["credentialBase64"] = json!(STANDARD.encode(credential_bytes));
    let (agents, collection) = (agents.clone(), collection.clone());
    std::thread::spawn(move || handle.block_on(ask_agents(agents, collection, verb, args, alone)))
        .join()
        .unwrap_or(Err("internal"))
}

/// Ask the agent on the computer that holds the login for one verb's answer about one login, with
/// the verb's `own` fields and on a request nobody else shares. An error is the collection's own
/// word for a request without an answer.
pub(crate) fn ask_alone(
    agents: &Arc<Agents>,
    collection: &Arc<Collection>,
    verb: &'static Verb,
    login: (&str, &[u8]),
    own: Value,
) -> Result<Value, &'static str> {
    asked((agents, collection), verb, login, own, true)
}

/// Ask for one verb's answer about one login.
pub(crate) fn ask(
    agents: &Arc<Agents>,
    collection: &Arc<Collection>,
    verb: &'static Verb,
    profile_id: &str,
    credential_bytes: &[u8],
) -> Option<Value> {
    let login = (profile_id, credential_bytes);
    asked((agents, collection), verb, login, json!({}), false).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn profile() -> ProfileAsk<'static> {
        ProfileAsk {
            profile_id: "alpha",
            email: "alpha@example.com",
            identity_key: "identity-alpha",
            credential_revision: "revision-alpha",
        }
    }

    #[test]
    fn agent_windows_become_a_fresh_snapshot() {
        let reply = json!({
            "status": "ok",
            "quotaMethod": "agy-usage",
            "windows": [{
                "key": "gemini-5h",
                "label": "Gemini Models · 5-hour",
                "usedPercent": 29.68,
                "remainingPercent": 70.32,
                "resetAt": "2026-12-03T04:00:00Z",
                "windowMinutes": 300,
                "used": null,
                "limit": null,
                "unit": null,
                "kind": "rate_limit"
            }]
        });
        let snap = snapshot(&profile(), Some(&reply), 1_795_728_000_000);
        assert_eq!(snap["status"], "fresh");
        assert_eq!(snap["profileId"], "alpha");
        assert_eq!(snap["identityKey"], "identity-alpha");
        assert_eq!(snap["credentialRevision"], "revision-alpha");
        assert_eq!(snap["email"], "alpha@example.com");
        assert_eq!(snap["quotaMethod"], "agy-usage");
        assert_eq!(snap["identityVerified"], true);
        assert_eq!(snap["identityValidation"], "verified");
        assert_eq!(snap["windows"][0]["key"], "gemini-5h");
        assert!(snap["fetchedAt"].as_str().is_some_and(|s| !s.is_empty()));
    }

    #[test]
    fn no_agent_reply_is_unavailable_with_the_agy_reason() {
        let snap = snapshot(&profile(), None, 1_795_728_000_000);
        assert_eq!(snap["status"], "unavailable");
        assert_eq!(
            snap["message"],
            "Antigravity limits need agy on a computer with the AAC agent."
        );
        assert_eq!(snap["windows"], json!([]));
    }

    #[test]
    fn sign_in_and_update_replies_keep_their_status() {
        let sign_in = json!({"status":"needs_sign_in","reason":"Sign in with Google to see Antigravity limits."});
        let snap = snapshot(&profile(), Some(&sign_in), 1_795_728_000_000);
        assert_eq!(snap["status"], "needs_sign_in");
        assert_eq!(snap["identityValidation"], "needs_sign_in");

        let update = json!({"status":"update_antigravity","reason":"Update Antigravity to 1.5.22 or newer to see limits."});
        let snap = snapshot(&profile(), Some(&update), 1_795_728_000_000);
        assert_eq!(snap["status"], "unavailable");
        assert_eq!(
            snap["message"],
            "Update Antigravity to 1.5.22 or newer to see limits."
        );
    }

    #[test]
    fn a_no_quota_plan_reply_carries_its_own_status_without_plan_data() {
        let reply = json!({
            "status":"no_quota_plan",
            "reason":"This Antigravity plan does not include bundled coding quota."
        });
        let snap = snapshot(&profile(), Some(&reply), 1_795_728_000_000);
        assert_eq!(snap["status"], "no_quota");
        assert_eq!(snap["message"], Value::Null, "{snap}");
        assert_eq!(snap["windows"], json!([]));
        assert_eq!(snap["fetchedAt"], Value::Null);
        assert_eq!(snap["sampledAt"], Value::Null);
        assert_eq!(snap["identityVerified"], false);
        assert!(snap.get("quotaMethod").is_none(), "{snap}");
    }
}
