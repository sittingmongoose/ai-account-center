use super::{Entry, Holder, Registry};
use aac_api::login_delivery::DeliveryReceipt;
use aac_files::credential::Kind as CredentialKind;
use aac_store::logins::{self, Fact, Kind, Record, Transition};
use std::collections::BTreeSet;

fn fact(entry: &Entry, holder: &Holder) -> Option<Fact> {
    let fingerprint = holder.fingerprint.as_ref()?;
    let expires_at = (entry.fingerprint.as_ref() == Some(fingerprint))
        .then(|| entry.expires_at.clone())
        .flatten();
    let fact = Fact {
        login_id: entry.login_id.clone(),
        kind: match entry.kind {
            CredentialKind::ClaudeToken => Kind::ClaudeToken,
            CredentialKind::ApiKey => Kind::ApiKey,
        },
        account: logins::account_key(&entry.account),
        computer: holder.computer.clone(),
        fingerprint: fingerprint.clone(),
        expires_at,
    };
    fact.valid().then_some(fact)
}

pub(super) fn receipt_records(
    prior: Option<&Entry>,
    registry: &Registry,
    receipt: &DeliveryReceipt,
    operation: &str,
    now: i64,
) -> Vec<Record> {
    let Ok(observed_at_ms) = u64::try_from(now) else {
        return Vec::new();
    };
    let current = registry.entry(&receipt.login_id);
    let mut applied_computers = BTreeSet::new();
    receipt
        .results
        .iter()
        .filter_map(|result| {
            let (transition, entry, computer) = match result.state.as_str() {
                "delivered" => (Transition::Delivered, current?, result.computer.as_str()),
                "removed" => (Transition::Removed, prior?, result.computer.as_str()),
                "applied" => {
                    let (computer, _) = result.computer.split_once(':')?;
                    if !applied_computers.insert(computer) {
                        return None;
                    }
                    (Transition::Applied, current?, computer)
                }
                _ => return None,
            };
            let fact = fact(entry, entry.holder(computer)?)?;
            Some(Record {
                transition,
                observed_at_ms,
                operation: Some(operation.to_owned()),
                fact,
            })
        })
        .collect()
}

pub(super) fn expiry_records(registry: &Registry, now: i64) -> Vec<Record> {
    let Ok(observed_at_ms) = u64::try_from(now) else {
        return Vec::new();
    };
    registry
        .logins
        .iter()
        .filter(|entry| logins::ending_soon(entry.expires_at.as_deref(), now))
        .flat_map(|entry| {
            entry
                .holders
                .iter()
                .filter(|holder| holder.seen == "seen")
                .filter_map(|holder| fact(entry, holder))
        })
        .filter(|fact| fact.expires_at.is_some())
        .map(|fact| Record {
            transition: Transition::Expiring,
            observed_at_ms,
            operation: None,
            fact,
        })
        .collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LoginAttention {
    pub(crate) ending_soon: usize,
    pub(crate) unapplied: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub(crate) ended: usize,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) unavailable: bool,
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}

impl LoginAttention {
    pub(crate) fn unavailable() -> Self {
        Self {
            unavailable: true,
            ..Self::default()
        }
    }
}

fn ended_while_held(entry: &Entry, now: i64) -> bool {
    logins::ended(entry.expires_at.as_deref(), now)
        && entry.holders.iter().any(|holder| {
            holder.seen == "seen"
                && holder.fingerprint.is_some()
                && holder.fingerprint == entry.fingerprint
        })
}

impl LoginAttention {
    pub(crate) fn is_empty(self) -> bool {
        self == Self::default()
    }
}

pub(super) fn attention(registry: &Registry, now: i64) -> LoginAttention {
    LoginAttention {
        ending_soon: registry
            .logins
            .iter()
            .filter(|entry| logins::ending_soon(entry.expires_at.as_deref(), now))
            .count(),
        unapplied: registry
            .logins
            .iter()
            .filter(|entry| entry.kind == CredentialKind::ClaudeToken)
            .flat_map(|entry| &entry.holders)
            .filter(|holder| {
                holder.seen == "seen"
                    && holder.fingerprint.is_some()
                    && holder.profiles.as_ref().is_some_and(|profiles| {
                        profiles.iter().all(|profile| {
                            matches!(profile.state.as_str(), "not-applied" | "other-token")
                        })
                    })
            })
            .count(),
        ended: registry
            .logins
            .iter()
            .filter(|entry| ended_while_held(entry, now))
            .count(),
        unavailable: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn login_attention_counts_only_verified_unused_claude_copies() {
        let registry = json!({
            "version": 1,
            "checkedAt": null,
            "logins": [{
                "loginId": "01234567",
                "kind": "claude-token",
                "provider": "claude",
                "account": "claude:fixture",
                "fingerprint": "sha256:0000000000000000",
                "expiresAt": null,
                "createdAt": "2026-12-02T00:00:00Z",
                "holders": [{
                    "computer": "ubuntu",
                    "fingerprint": "sha256:0000000000000000",
                    "deliveredAt": "2026-12-02T00:00:00Z",
                    "seen": "seen"
                }]
            }]
        });
        let warnings = |registry: &serde_json::Value| {
            let parsed =
                Registry::parse(registry.to_string().as_bytes()).expect("fixture registry");
            attention(&parsed, 1_796_169_600_000).unapplied
        };
        assert_eq!(warnings(&registry), 0);
        for (state, expected) in [
            ("not-applied", 1),
            ("other-token", 1),
            ("applied", 0),
            ("unreadable", 0),
        ] {
            let mut checked = registry.clone();
            checked["logins"][0]["holders"][0]["profiles"] =
                json!([{"name": "fixture", "state": state}]);
            assert_eq!(warnings(&checked), expected);
        }
        let mut empty = registry;
        empty["logins"][0]["holders"][0]["profiles"] = json!([]);
        assert_eq!(warnings(&empty), 1);
        empty["logins"][0]["holders"][0]["seen"] = json!("wrong-computer");
        assert_eq!(warnings(&empty), 0);
    }
}
