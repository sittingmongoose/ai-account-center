//! Saved Antigravity profile quotas through an agent-side `agy usage --json` read.

use crate::agent_transport::Agents;
use crate::collection::Collection;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::sync::Arc;

const NO_AGENT_MESSAGE: &str = "Antigravity limits need agy on a computer with the AAC agent.";
const UNAVAILABLE_MESSAGE: &str = "Could not read Antigravity limits.";

/// The saved profile fields one agent quota ask is attributed to.
pub(crate) struct ProfileAsk<'a> {
    /// Saved profile id.
    pub(crate) profile_id: &'a str,
    /// Saved account email from the profile record.
    pub(crate) email: &'a str,
    /// Stable identity key from the profile record.
    pub(crate) identity_key: &'a str,
    /// Fingerprint of the credential bytes being sent.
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

/// Build the quota snapshot for one agent reply; `None` means no agent could answer.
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
        _ => {
            snap["message"] = json!(reason.unwrap_or(UNAVAILABLE_MESSAGE));
            snap
        }
    }
}

fn definitive(reply: &Value) -> bool {
    matches!(
        reply.get("status").and_then(Value::as_str),
        Some("ok" | "needs_sign_in" | "update_antigravity" | "no_quota_plan")
    )
}

async fn ask_agents(
    agents: Arc<Agents>,
    collection: Arc<Collection>,
    args: Value,
) -> Option<Value> {
    let hosts = agents.usage_hosts().await;
    let mut fallback: Option<Value> = None;
    for host in hosts
        .into_iter()
        .filter(|host| host.agent_available && host.platform == "ubuntu")
    {
        match collection
            .read_value(
                agents.clone(),
                host.platform,
                host.alias.as_deref(),
                "agy-usage",
                &args,
            )
            .await
        {
            Ok(value) if definitive(&value) => return Some(value),
            Ok(value) => {
                if fallback.is_none() {
                    fallback = Some(value);
                }
            }
            Err(_) => {}
        }
    }
    fallback
}

/// Ask discovered agents for this profile's windows and build its snapshot.
pub(crate) fn collect(
    agents: &Arc<Agents>,
    collection: &Arc<Collection>,
    profile: &ProfileAsk<'_>,
    credential_bytes: &[u8],
    now_ms: i64,
) -> Value {
    let args = json!({
        "profileId": profile.profile_id,
        "credentialBase64": STANDARD.encode(credential_bytes),
    });
    let reply = tokio::runtime::Handle::try_current()
        .ok()
        .and_then(|handle| {
            let agents = agents.clone();
            let collection = collection.clone();
            std::thread::spawn(move || handle.block_on(ask_agents(agents, collection, args)))
                .join()
                .ok()
                .flatten()
        });
    snapshot(profile, reply.as_ref(), now_ms)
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
}
