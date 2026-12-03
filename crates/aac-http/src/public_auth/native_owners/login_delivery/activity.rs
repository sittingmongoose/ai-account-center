use super::{Entry, Holder, Registry};
use aac_api::login_delivery::DeliveryReceipt;
use aac_files::credential::Kind as CredentialKind;
use aac_store::logins::{self, Fact, Kind, Record, Transition};
use std::collections::BTreeSet;

fn holder_expires_at(holder: &Holder) -> Option<&str> {
    holder
        .end_seen
        .then_some(holder.expires_at.as_deref())
        .flatten()
}

fn fact(entry: &Entry, holder: &Holder) -> Option<Fact> {
    let fingerprint = holder.fingerprint.as_ref()?;
    let expires_at = holder_expires_at(holder).map(str::to_owned);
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
        .flat_map(|entry| {
            entry
                .holders
                .iter()
                .filter(|holder| {
                    holder.seen == "seen" && logins::ending_soon(holder_expires_at(holder), now)
                })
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
    entry.holders.iter().any(|holder| {
        holder.seen == "seen"
            && holder.fingerprint.is_some()
            && logins::ended(holder_expires_at(holder), now)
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
            .filter(|entry| {
                entry.holders.iter().any(|holder| {
                    holder.seen == "seen"
                        && holder.fingerprint.is_some()
                        && logins::ending_soon(holder_expires_at(holder), now)
                })
            })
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

    #[test]
    fn l1_activity_uses_per_holder_end_and_end_seen() {
        let now = aac_num::ecma::parse_instant("2026-11-01T00:00:00Z").expect("valid timestamp");
        let split_far_entry = json!({
            "version": 1,
            "checkedAt": "2026-11-01T00:00:00Z",
            "logins": [{
                "loginId": "01234567",
                "kind": "claude-token",
                "provider": "claude",
                "account": "claude:fixture",
                "fingerprint": "sha256:0000000000000000",
                "expiresAt": "2027-06-01T00:00:00Z",
                "createdAt": "2026-10-01T00:00:00Z",
                "holders": [
                    {
                        "computer": "ubuntu",
                        "fingerprint": "sha256:0000000000000000",
                        "deliveredAt": "2026-10-01T00:00:00Z",
                        "seen": "seen",
                        "expiresAt": "2027-06-01T00:00:00Z",
                        "endSeen": true
                    },
                    {
                        "computer": "nas1",
                        "fingerprint": "sha256:0000000000000000",
                        "deliveredAt": "2026-10-01T00:00:00Z",
                        "seen": "seen",
                        "expiresAt": "2026-11-19T00:00:00Z",
                        "endSeen": true
                    }
                ]
            }]
        });
        let reg =
            Registry::parse(split_far_entry.to_string().as_bytes()).expect("fixture registry");
        assert_eq!(attention(&reg, now).ending_soon, 1);
        let records = expiry_records(&reg, now);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].fact.computer, "nas1");
        assert_eq!(
            records[0].fact.expires_at.as_deref(),
            Some("2026-11-19T00:00:00Z")
        );

        let split_soon_entry = json!({
            "version": 1,
            "checkedAt": "2026-11-01T00:00:00Z",
            "logins": [{
                "loginId": "01234567",
                "kind": "claude-token",
                "provider": "claude",
                "account": "claude:fixture",
                "fingerprint": "sha256:0000000000000000",
                "expiresAt": "2026-11-19T00:00:00Z",
                "createdAt": "2026-10-01T00:00:00Z",
                "holders": [
                    {
                        "computer": "ubuntu",
                        "fingerprint": "sha256:0000000000000000",
                        "deliveredAt": "2026-10-01T00:00:00Z",
                        "seen": "seen",
                        "expiresAt": "2026-11-19T00:00:00Z",
                        "endSeen": true
                    },
                    {
                        "computer": "nas1",
                        "fingerprint": "sha256:0000000000000000",
                        "deliveredAt": "2026-10-01T00:00:00Z",
                        "seen": "seen",
                        "expiresAt": "2027-06-01T00:00:00Z",
                        "endSeen": true
                    },
                    {
                        "computer": "mac",
                        "fingerprint": "sha256:0000000000000000",
                        "deliveredAt": "2026-10-01T00:00:00Z",
                        "seen": "seen",
                        "expiresAt": null,
                        "endSeen": false
                    }
                ]
            }]
        });
        let reg2 =
            Registry::parse(split_soon_entry.to_string().as_bytes()).expect("fixture registry");
        assert_eq!(attention(&reg2, now).ending_soon, 1);
        let records2 = expiry_records(&reg2, now);
        assert_eq!(records2.len(), 1);
        assert_eq!(records2[0].fact.computer, "ubuntu");
        assert_eq!(
            records2[0].fact.expires_at.as_deref(),
            Some("2026-11-19T00:00:00Z")
        );

        let only_unchecked = json!({
            "version": 1,
            "checkedAt": "2026-11-01T00:00:00Z",
            "logins": [{
                "loginId": "01234567",
                "kind": "claude-token",
                "provider": "claude",
                "account": "claude:fixture",
                "fingerprint": "sha256:0000000000000000",
                "expiresAt": "2026-11-19T00:00:00Z",
                "createdAt": "2026-10-01T00:00:00Z",
                "holders": [{
                    "computer": "mac",
                    "fingerprint": "sha256:0000000000000000",
                    "deliveredAt": "2026-10-01T00:00:00Z",
                    "seen": "seen",
                    "expiresAt": null,
                    "endSeen": false
                }]
            }]
        });
        let reg3 =
            Registry::parse(only_unchecked.to_string().as_bytes()).expect("fixture registry");
        assert_eq!(attention(&reg3, now).ending_soon, 0);
        assert!(expiry_records(&reg3, now).is_empty());
        let unchecked = fact(&reg3.logins[0], &reg3.logins[0].holders[0]).expect("fixture fact");
        assert_eq!(unchecked.expires_at, None);

        let ended_after =
            aac_num::ecma::parse_instant("2026-11-25T00:00:00Z").expect("valid timestamp");
        assert_eq!(attention(&reg, ended_after).ended, 1);
        assert_eq!(attention(&reg3, ended_after).ended, 0);
    }
}
