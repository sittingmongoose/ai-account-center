use crate::reset::{Grant, Identity, Result, Snapshot};
use serde_json::{Value, json};

pub struct Claim<'a> {
    pub before: &'a Snapshot,
    pub grant: &'a Grant,
    pub said_yes: bool,
    pub waited_ms: i64,
    pub missed_at_ms: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Open,
    Missed,
    Claimed { still_left: Option<u32> },
    NotApplied { still_left: Option<u32> },
    Used { still_left: Option<u32> },
    Expired,
}

pub trait Rules: Sync {
    fn kind(&self, g: &Grant) -> Option<(&'static str, &'static str)>;
    fn grant_id_refusal(&self, _g: &Grant) -> Option<&'static str> {
        None
    }
    fn identity_refusal(&self, _s: &Snapshot) -> Option<&'static str> {
        None
    }
    fn label<'a>(&self, _g: &'a Grant) -> Option<&'a str> {
        None
    }
    fn unusable_reason(&self, _g: &Grant) -> &'static str {
        "grant-unavailable"
    }
    fn blocked(&self, s: &Snapshot, g: &Grant) -> Option<&'static str>;
    fn write(&self, s: &Snapshot, g: &Grant, attempt: &str) -> Result<(&'static str, Value)>;
    fn same_account(&self, claimed: &Identity, read: &Identity) -> bool {
        claimed == read
    }
    fn end(&self, claim: &Claim<'_>, after: &Snapshot) -> End {
        if self.verify(claim.before, claim.grant, after, claim.said_yes) {
            End::Claimed { still_left: None }
        } else if !claim.said_yes && self.unspent(claim.before, claim.grant, after, claim.waited_ms) {
            End::NotApplied { still_left: None }
        } else {
            End::Open
        }
    }
    fn verify(&self, _before: &Snapshot, _g: &Grant, _after: &Snapshot, _provider_said_spent: bool) -> bool {
        false
    }
    fn unspent(&self, _before: &Snapshot, _g: &Grant, _after: &Snapshot, _since_send_ms: i64) -> bool {
        false
    }
}

pub fn claude_blocked(kind: &str, clears: &[String], window: impl Fn(&str) -> Option<f64>) -> Option<&'static str> {
    let permits_unobserved = matches!(kind, "full" | "fable");
    if (permits_unobserved || kind == "weekly") && window("seven_day") == Some(0.0) {
        return Some("no-weekly-usage");
    }
    if kind == "fable" && window("seven_day_overage_included") == Some(0.0) {
        return Some("no-fable-usage");
    }
    let missing_required_window = if permits_unobserved {
        window("seven_day").is_none()
    } else {
        clears.iter().any(|key| window(key).is_none())
    };
    if clears.is_empty() || missing_required_window {
        return Some("refill-windows-unconfirmed");
    }
    None
}

pub fn rules(provider: &str) -> Option<&'static dyn Rules> {
    match provider {
        "claude" => Some(&Claude),
        "codex" => Some(&Codex),
        "zai" => Some(&crate::reset_zai::Zai),
        crate::reset_agy::PROVIDER => Some(&crate::reset_agy::Agy),
        _ => None,
    }
}

struct Claude;
impl Rules for Claude {
    fn kind(&self, g: &Grant) -> Option<(&'static str, &'static str)> {
        match g.kind.as_str() {
            "session" => Some(("5-hour reset", "Refills your 5-hour allowance.")),
            "weekly" => Some(("Weekly reset", "Refills your weekly allowance.")),
            "full" => Some(("Full reset", "Refills your 5-hour and weekly allowances.")),
            "fable" => Some((
                "Fable reset",
                "Refills the Fable limit and restores the portion of your weekly allowance used by Fable.",
            )),
            _ => None,
        }
    }
    fn grant_id_refusal(&self, g: &Grant) -> Option<&'static str> {
        if g.id.as_ref().is_some_and(|id| {
            id.len() > 40
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        }) {
            return Some("unsupported-grant-id");
        }
        None
    }
    fn identity_refusal(&self, s: &Snapshot) -> Option<&'static str> {
        s.identity.organization.is_empty().then_some("identity-unconfirmed")
    }
    fn blocked(&self, s: &Snapshot, g: &Grant) -> Option<&'static str> {
        claude_blocked(&g.kind, &g.clears, |key| s.windows.get(key).copied())
    }
    fn write(&self, _s: &Snapshot, g: &Grant, key: &str) -> Result<(&'static str, Value)> {
        let id = g.id.as_deref().ok_or("exact-grant-unavailable")?;
        if id.len() > 40
            || !id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        {
            return Err("exact-grant-unavailable");
        }
        Ok((
            "claude.reset_rate_limits",
            json!({"program":"cedar_ember","grant_id":id,"request_id":key}),
        ))
    }
    fn verify(&self, before: &Snapshot, g: &Grant, after: &Snapshot, _provider_said_spent: bool) -> bool {
        let Some(new) = after.grants.iter().find(|n| n.id == g.id) else {
            return false;
        };
        let spent = new.left.checked_add(1) == Some(g.left);
        if matches!(g.kind.as_str(), "full" | "fable") {
            let readings = |key: &str| before.windows.get(key).zip(after.windows.get(key));
            if !spent || !readings("seven_day").is_some_and(|(b, a)| a < b) {
                return false;
            }
            if g.kind == "fable" {
                return readings("seven_day_overage_included").is_none_or(|(b, a)| a < b);
            }
            return g
                .clears
                .iter()
                .all(|key| readings(key).is_none_or(|(b, a)| a < b || *b == 0.0 && *a == 0.0));
        }
        spent
            && !g.clears.is_empty()
            && g.clears
                .iter()
                .all(|k| match (before.windows.get(k), after.windows.get(k)) {
                    (Some(b), Some(a)) => a <= b,
                    _ => false,
                })
            && g.clears
                .iter()
                .any(|k| match (before.windows.get(k), after.windows.get(k)) {
                    (Some(b), Some(a)) => a < b,
                    _ => false,
                })
    }
}

struct Codex;
impl Rules for Codex {
    fn kind(&self, g: &Grant) -> Option<(&'static str, &'static str)> {
        (g.kind == "banked").then_some(("Banked reset", "Refills the eligible Codex usage windows."))
    }
    fn unusable_reason(&self, _g: &Grant) -> &'static str {
        "redeeming"
    }
    fn blocked(&self, s: &Snapshot, g: &Grant) -> Option<&'static str> {
        (g.clears.is_empty() || g.clears.iter().any(|k| !s.windows.contains_key(k)))
            .then_some("refill-windows-unconfirmed")
    }
    fn write(&self, _s: &Snapshot, g: &Grant, key: &str) -> Result<(&'static str, Value)> {
        let id = g.id.as_deref().ok_or("exact-grant-unavailable")?;
        Ok((
            "account/rateLimitResetCredit/consume",
            json!({"creditId":id,"idempotencyKey":key}),
        ))
    }
    fn verify(&self, _before: &Snapshot, g: &Grant, after: &Snapshot, provider_said_spent: bool) -> bool {
        let Some(new) = after.grants.iter().find(|n| n.id == g.id) else {
            return provider_said_spent;
        };
        let spent = new.left.checked_add(1) == Some(g.left);
        let redeeming = new.left == g.left && !new.usable;
        spent || (provider_said_spent && redeeming)
    }
}
