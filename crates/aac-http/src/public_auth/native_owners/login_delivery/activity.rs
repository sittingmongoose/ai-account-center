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
        unapplied: 0,
    }
}
