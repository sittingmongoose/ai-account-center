use crate::reset::{Grant, Identity, Result, Snapshot};
use crate::reset_inventory::provider_words;
use crate::reset_rules::Rules;
use aac_num::ecma::parse_instant;
use aac_num::zai_windows::{ResetPackKind, is_weekly_reset_pack, is_weekly_window};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

const UNAVAILABLE: &str = "inventory-unavailable";
pub const CLAIM_PROVEN: bool = true;
pub const METHOD: &str = "zai.customer-package-reset.use";

fn code(data: &Value) -> bool {
    matches!(&data["code"], Value::Null) || [json!(0), json!(200), json!("0"), json!("200")].contains(&data["code"])
}

fn stamp(value: &Value) -> Option<i64> {
    if let Some(n) = value.as_i64().filter(|n| *n > 0) {
        return Some(if n < 100_000_000_000 { n * 1000 } else { n });
    }
    let s = value.as_str()?;
    if s.len() == 19 && s.is_ascii() && s.as_bytes()[10] == b' ' {
        return parse_instant(&format!("{}T{}+08:00", &s[..10], &s[11..]));
    }
    parse_instant(s)
}

fn identifier(value: &Value) -> Option<String> {
    if let Some(n) = value.as_u64() {
        return Some(n.to_string());
    }
    value
        .as_str()
        .filter(|s| {
            !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        })
        .map(str::to_owned)
}

fn variant(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| {
        !s.is_empty()
            && s.len() <= 48
            && s.bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    })
}

pub struct PackList {
    customer: String,
    pub organization: String,
    pub project: String,
    grants: Vec<Grant>,
}

impl PackList {
    pub fn parse(response: &Value) -> Result<Self> {
        if response["success"] != true || !code(response) {
            return Err(UNAVAILABLE);
        }
        let data = &response["data"];
        if data["targetType"] != "PERSONAL" {
            return Err(UNAVAILABLE);
        }
        let mut ids = HashSet::new();
        let mut grants = Vec::new();
        for (field, weekly) in [("weekResets", true), ("fiveHourResets", false)] {
            let rows = data[field]
                .as_array()
                .filter(|rows| rows.len() <= 100)
                .ok_or(UNAVAILABLE)?;
            for row in rows {
                let id = row["recordId"]
                    .as_u64()
                    .filter(|id| ids.insert(*id))
                    .ok_or(UNAVAILABLE)?;
                let available = row["available"].as_bool().ok_or(UNAVAILABLE)?;
                let expiry = &row["expireTime"];
                let expires_at_ms = if expiry.is_null() {
                    None
                } else {
                    Some(stamp(expiry).ok_or(UNAVAILABLE)?)
                };
                let ty = row["resetType"].as_str();
                let known = weekly && (row["resetType"].is_null() || ty == Some("WEEK"));
                grants.push(Grant {
                    id: Some(id.to_string()),
                    kind: if known { "weekly" } else { "unknown" }.into(),
                    clears: if known {
                        vec!["seven_day".into(), "five_hour".into()]
                    } else {
                        vec![]
                    },
                    left: u32::from(available),
                    expires_at_ms,
                    usable: available,
                    words: (!known).then(|| {
                        ty.and_then(provider_words).unwrap_or_else(|| {
                            if weekly {
                                "Weekly reset pack"
                            } else {
                                "5-hour reset pack"
                            }
                            .into()
                        })
                    }),
                    variant: variant(&row["grantType"]).map(str::to_owned),
                    refills: None,
                });
            }
        }
        Ok(Self {
            customer: identifier(&data["customerId"]).ok_or(UNAVAILABLE)?,
            organization: identifier(&data["organizationId"]).ok_or(UNAVAILABLE)?,
            project: identifier(&data["projectId"]).ok_or(UNAVAILABLE)?,
            grants,
        })
    }

    pub fn snapshot(self, key_id: &str, host: &str, source_binding: String, started_at_ms: i64) -> Snapshot {
        let mut grants = self.grants;
        for g in &mut grants {
            if g.expires_at_ms.is_some_and(|expiry| expiry <= started_at_ms) {
                g.left = 0;
                g.usable = false;
            }
        }
        Snapshot {
            identity: Identity {
                provider: "zai".into(),
                account: self.customer,
                organization: self.organization,
                profile: key_id.into(),
                host: host.into(),
            },
            read_ticket: None,
            observed_at_ms: started_at_ms,
            grants,
            windows: BTreeMap::new(),
            executor_ready: true,
            source_binding,
            account_label: "Z.ai".into(),
            weekly_reset_at_ms: None,
        }
    }
}

pub fn apply_quota(snapshot: &mut Snapshot, response: &Value) -> Result<()> {
    if !matches!(&response["success"], Value::Bool(true) | Value::Null) || !code(response) {
        return Err(UNAVAILABLE);
    }
    let items = response["data"]["limits"].as_array().ok_or(UNAVAILABLE)?;
    for item in items {
        let key = match (item["type"].as_str(), item["unit"].as_u64(), item["number"].as_u64()) {
            (Some("TOKENS_LIMIT"), Some(3), Some(5)) => "five_hour",
            (Some("TOKENS_LIMIT"), Some(6), Some(1)) => "seven_day",
            (Some("TIME_LIMIT"), _, _) => "monthly_time",
            _ => continue,
        };
        let usage = item["currentValue"]
            .as_f64()
            .zip(item["usage"].as_f64().filter(|n| *n > 0.0))
            .map(|(used, limit)| 100.0 * used / limit)
            .or_else(|| item["percentage"].as_f64())
            .filter(|n| n.is_finite() && *n >= 0.0)
            .ok_or(UNAVAILABLE)?;
        if snapshot.windows.insert(key.into(), usage.min(100.0)).is_some() {
            return Err(UNAVAILABLE);
        }
        if key == "seven_day" {
            snapshot.weekly_reset_at_ms = stamp(&item["nextResetTime"]);
        }
    }
    Ok(())
}

pub const CLOCK_SLACK_MS: i64 = 5_000;
const WEEK_MS: i64 = 7 * 86_400_000;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AmbientWindow {
    pub key: String,
    pub used_pct: Option<f64>,
    pub reset_at_ms: Option<i64>,
    pub expires_at_ms: Option<i64>,
    pub remaining: Option<f64>,
    pub limit: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AmbientReading {
    pub sampled_at_ms: i64,
    pub plan: Option<String>,
    pub windows: Vec<AmbientWindow>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeenUse {
    pub used_at_ms: i64,
    pub before_ms: i64,
    pub after_ms: i64,
}

fn ambient_window(reading: &AmbientReading, matches: fn(&str) -> bool) -> Option<&AmbientWindow> {
    reading.windows.iter().find(|window| matches(&window.key))
}

fn weekly_window(reading: &AmbientReading) -> Option<&AmbientWindow> {
    ambient_window(reading, is_weekly_window)
}

fn weekly_packs(reading: &AmbientReading) -> Option<&AmbientWindow> {
    ambient_window(reading, is_weekly_reset_pack)
}

pub(crate) struct ReadingFields<'a> {
    pub(crate) plan: &'a str,
    pub(crate) weekly_used: f64,
    pub(crate) weekly_reset_ms: i64,
    pub(crate) pack_left: f64,
    pub(crate) pack_total: f64,
    pub(crate) pack_expiry_ms: Option<i64>,
}

pub(crate) fn fields(reading: &AmbientReading) -> Option<ReadingFields<'_>> {
    let plan = reading.plan.as_deref().filter(|plan| !plan.is_empty())?;
    let week = weekly_window(reading)?;
    let packs = weekly_packs(reading)?;
    Some(ReadingFields {
        plan,
        weekly_used: week.used_pct?,
        weekly_reset_ms: week.reset_at_ms?,
        pack_left: packs.remaining?,
        pack_total: packs.limit?,
        pack_expiry_ms: packs.expires_at_ms,
    })
}

pub(crate) fn from_fields(
    sampled_at_ms: i64,
    plan: &str,
    weekly_used: f64,
    weekly_reset_ms: i64,
    pack_left: f64,
    pack_total: f64,
    pack_expiry_ms: Option<i64>,
) -> AmbientReading {
    AmbientReading {
        sampled_at_ms,
        plan: Some(plan.to_owned()),
        windows: vec![
            AmbientWindow {
                key: aac_num::zai_windows::weekly_window_key(),
                used_pct: Some(weekly_used),
                reset_at_ms: Some(weekly_reset_ms),
                expires_at_ms: None,
                remaining: None,
                limit: None,
            },
            AmbientWindow {
                key: ResetPackKind::Weekly.key(),
                used_pct: None,
                reset_at_ms: None,
                expires_at_ms: pack_expiry_ms,
                remaining: Some(pack_left),
                limit: Some(pack_total),
            },
        ],
    }
}

pub fn complete_reading(reading: &AmbientReading) -> bool {
    fields(reading).is_some()
}

pub fn seen_use(previous: &AmbientReading, current: &AmbientReading) -> Option<SeenUse> {
    if current.sampled_at_ms <= previous.sampled_at_ms {
        return None;
    }
    let before = fields(previous)?;
    let after = fields(current)?;
    if before.plan != after.plan {
        return None;
    }
    let used_at_ms = after.weekly_reset_ms.checked_sub(WEEK_MS)?;
    if used_at_ms >= before.weekly_reset_ms {
        return None;
    }
    if used_at_ms < previous.sampled_at_ms.saturating_sub(CLOCK_SLACK_MS)
        || used_at_ms > current.sampled_at_ms.saturating_add(CLOCK_SLACK_MS)
    {
        return None;
    }
    if before.pack_left < 1.0 {
        return None;
    }
    if after.pack_left + 1.0 != before.pack_left && after.pack_left != 0.0 {
        return None;
    }
    let expiry = before.pack_expiry_ms?;
    if expiry <= current.sampled_at_ms {
        return None;
    }
    Some(SeenUse {
        used_at_ms,
        before_ms: previous.sampled_at_ms,
        after_ms: current.sampled_at_ms,
    })
}

pub(crate) enum Step {
    Ignore,
    Keep,
    Store(Option<SeenUse>),
}

pub(crate) fn step(previous: Option<&AmbientReading>, current: &AmbientReading) -> Step {
    if !complete_reading(current) {
        return Step::Ignore;
    }
    let Some(previous) = previous else {
        return Step::Store(None);
    };
    if current.sampled_at_ms <= previous.sampled_at_ms {
        return Step::Ignore;
    }
    let (Some(before), Some(after)) = (fields(previous), fields(current)) else {
        return Step::Store(None);
    };
    if before.plan != after.plan {
        return Step::Store(None);
    }
    let within_week = current.sampled_at_ms < after.weekly_reset_ms;
    if after.weekly_reset_ms == before.weekly_reset_ms {
        if after.pack_left < before.pack_left && before.pack_left >= 1.0 && within_week {
            return Step::Keep;
        }
        return Step::Store(None);
    }
    if let Some(seen) = seen_use(previous, current) {
        return Step::Store(Some(seen));
    }
    let possible_press = after
        .weekly_reset_ms
        .checked_sub(WEEK_MS)
        .is_some_and(|press| press < before.weekly_reset_ms);
    if possible_press && before.pack_left >= 1.0 && after.pack_left == before.pack_left && within_week {
        return Step::Keep;
    }
    Step::Store(None)
}

pub(super) struct Zai;

impl Rules for Zai {
    fn kind(&self, g: &Grant) -> Option<(&'static str, &'static str)> {
        (g.kind == "weekly").then_some((
            "Weekly reset pack",
            "Starts a new 7-day week and clears the 5-hour window. The monthly limit stays as it is.",
        ))
    }

    fn blocked(&self, s: &Snapshot, g: &Grant) -> Option<&'static str> {
        match s.windows.get("seven_day") {
            None => return Some("refill-windows-unconfirmed"),
            Some(&0.0) => return Some("no-weekly-usage"),
            _ => {}
        }
        if g.variant.is_none() || g.id.as_deref().and_then(|id| id.parse::<u64>().ok()).is_none() {
            return Some("exact-grant-unavailable");
        }
        (!CLAIM_PROVEN).then_some("claim-unproven")
    }

    fn write(&self, _s: &Snapshot, g: &Grant, attempt: &str) -> Result<(&'static str, Value)> {
        if g.kind != "weekly" {
            return Err("unknown-grant-kind");
        }
        let id =
            g.id.as_deref()
                .and_then(|id| id.parse::<u64>().ok())
                .ok_or("exact-grant-unavailable")?;
        let grant_type = g.variant.as_deref().ok_or("exact-grant-unavailable")?;
        if attempt.len() != 64 || !attempt.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("entropy");
        }
        let rest = u8::from_str_radix(&attempt[16..17], 16).map_err(|_| "entropy")?;
        let request = format!(
            "{}-{}-4{}-{:x}{}-{}",
            &attempt[..8],
            &attempt[8..12],
            &attempt[13..16],
            (rest & 3) | 8,
            &attempt[17..20],
            &attempt[20..32]
        );
        Ok((
            METHOD,
            json!({"targetType":"PERSONAL","resetType":"WEEK","recordId":id,
            "grantType":grant_type,"requestId":request}),
        ))
    }

    fn verify(&self, before: &Snapshot, g: &Grant, after: &Snapshot, _provider_said_spent: bool) -> bool {
        before.source_binding == after.source_binding
            && g.kind == "weekly"
            && g.expires_at_ms.is_none_or(|at| at > after.observed_at_ms)
            && after
                .grants
                .iter()
                .find(|n| n.id == g.id)
                .is_none_or(|n| n.kind == g.kind && n.variant == g.variant && !n.usable && n.left == 0)
            && before
                .windows
                .get("seven_day")
                .zip(after.windows.get("seven_day"))
                .is_some_and(|(b, a)| a < b)
    }

    fn unspent(&self, before: &Snapshot, g: &Grant, after: &Snapshot, since_send_ms: i64) -> bool {
        since_send_ms >= 120_000
            && before.source_binding == after.source_binding
            && g.kind == "weekly"
            && before.weekly_reset_at_ms.is_some()
            && before.weekly_reset_at_ms == after.weekly_reset_at_ms
            && after.grants.iter().any(|n| n == g && n.usable && n.left > 0)
    }
}
