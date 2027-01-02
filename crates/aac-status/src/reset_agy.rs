use crate::reset::{Grant, Identity, ReadTicket, Result, Snapshot};
use crate::reset_rules::{Claim, End, Rules};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub const PROVIDER: &str = "antigravity";
pub const METHOD: &str = "antigravity.claim-banked-quota-reset";
pub const USAGE_BELOW_THRESHOLD: &str = "usage-below-threshold";
pub const PLAN_MANAGER_ONLY: &str = "plan-manager-only";
const SETTLES_AFTER_MS: i64 = 180_000;

pub struct Agy;

impl Rules for Agy {
    fn kind(&self, g: &Grant) -> Option<(&'static str, &'static str)> {
        (g.kind == "banked").then_some(("Banked reset", "Refills the limits Google names for this reset."))
    }

    fn label<'a>(&self, g: &'a Grant) -> Option<&'a str> {
        g.words.as_deref()
    }

    fn unusable_reason(&self, g: &Grant) -> &'static str {
        match g.variant.as_deref() {
            Some(USAGE_BELOW_THRESHOLD) => USAGE_BELOW_THRESHOLD,
            Some(PLAN_MANAGER_ONLY) => PLAN_MANAGER_ONLY,
            _ => "grant-unavailable",
        }
    }

    fn blocked(&self, _s: &Snapshot, _g: &Grant) -> Option<&'static str> {
        None
    }

    fn write(&self, _s: &Snapshot, g: &Grant, attempt: &str) -> Result<(&'static str, Value)> {
        let id = g.id.as_deref().ok_or("exact-grant-unavailable")?;
        Ok((
            METHOD,
            json!({"resetId":id,"left":g.left,"expiresAtMs":g.expires_at_ms,"requestId":attempt}),
        ))
    }

    fn same_account(&self, claimed: &Identity, read: &Identity) -> bool {
        claimed.lock_key().is_ok_and(|lock| read.lock_key() == Ok(lock))
    }

    fn end(&self, claim: &Claim<'_>, after: &Snapshot) -> End {
        let late = claim.waited_ms >= SETTLES_AFTER_MS;
        let Some(entry) = after.grants.iter().find(|n| n.id == claim.grant.id) else {
            return match claim.missed_at_ms {
                _ if claim.said_yes => End::Claimed { still_left: None },
                _ if !late => End::Open,
                None => End::Missed,
                Some(at) if claim.grant.expires_at_ms.is_some_and(|expiry| expiry <= at) => End::Expired,
                Some(_) => End::Used { still_left: None },
            };
        };
        let still_left = Some(entry.left);
        match (claim.grant.left.saturating_sub(entry.left), claim.said_yes) {
            (1, _) | (2.., true) => End::Claimed { still_left: None },
            _ if !late => End::Open,
            (0, true) => End::Claimed { still_left },
            (0, false) => End::NotApplied { still_left },
            (2.., false) => End::Used { still_left },
        }
    }
}

pub fn source_binding(credential: &str, identity: &Identity) -> Result<String> {
    let bound = serde_json::to_string(&json!([credential, identity])).map_err(|_| "shape")?;
    Ok(Sha256::digest(bound.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

pub fn window_key(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .take(64)
        .collect()
}

fn windows(answer: &Value) -> BTreeMap<String, f64> {
    answer["windows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|window| Some((window_key(window["key"].as_str()?), window["usedPercent"].as_f64()?)))
        .collect()
}

fn grant(reset: &Value, refills: impl Fn(&Value) -> String) -> Result<Grant> {
    let clears = reset["buckets"]
        .as_array()
        .ok_or("inventory-unavailable")?
        .iter()
        .map(|id| id.as_str().map(window_key).ok_or("inventory-unavailable"))
        .collect::<Result<Vec<_>>>()?;
    Ok(Grant {
        id: Some(reset["resetId"].as_str().ok_or("exact-grant-unavailable")?.to_owned()),
        kind: "banked".into(),
        clears,
        left: reset["remaining"]
            .as_u64()
            .and_then(|left| u32::try_from(left).ok())
            .ok_or("inventory-unavailable")?,
        expires_at_ms: reset["expiresAtMs"].as_i64(),
        usable: reset["claimable"] == json!(true),
        words: reset["label"].as_str().map(str::to_owned),
        variant: reset["reason"].as_str().map(str::to_owned),
        refills: Some(refills(reset)).filter(|words| !words.is_empty()),
    })
}

pub struct Read<'a> {
    pub answer: &'a Value,
    pub identity: Identity,
    pub credential: &'a str,
    pub account_label: String,
    pub ticket: ReadTicket,
    pub observed_at_ms: i64,
}

pub fn snapshot(read: Read<'_>, refills: impl Fn(&Value) -> String) -> Result<Snapshot> {
    let grants = match read.answer["status"].as_str() {
        Some("ok") => read.answer["resets"]
            .as_array()
            .ok_or("inventory-unavailable")?
            .iter()
            .map(|reset| grant(reset, &refills))
            .collect::<Result<Vec<_>>>()?,
        Some("no_list") => Vec::new(),
        _ if read.answer["reason"] == "busy" => return Err("already-running"),
        _ if read.answer["reason"] == "no-agy" => return Err("agy-too-old"),
        _ => return Err("inventory-unavailable"),
    };
    Ok(Snapshot {
        source_binding: source_binding(read.credential, &read.identity)?,
        identity: read.identity,
        read_ticket: Some(read.ticket),
        observed_at_ms: read.observed_at_ms,
        grants,
        windows: windows(read.answer),
        executor_ready: true,
        account_label: read.account_label,
        weekly_reset_at_ms: None,
    })
}
