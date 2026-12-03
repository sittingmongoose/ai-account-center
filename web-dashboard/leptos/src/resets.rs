//! Resets and balances in Details: the account's rate-limit resets as one fact group (caps head, the answer as one
//! sentence, a State / Refills / Expires table with Use reset on each row AAC can use), the confirm dialog, the result
//! in place, and the "Reset claims" history. The server contract is docs/reset-claims.md.
//!
//! The owner picks the exact grant: each row is one grant, and Use reset names that grant's opaque key and nothing
//! else. Opening the dialog calls only `prepare` (a fresh read; nothing is sent to the provider). Only "Use this
//! reset" sends the claim, with the one-shot confirmation prepare returned, inside its 120-second life. The dialog
//! names the account by the label prepare read fresh, never a cached card. After a claim the group reads the
//! inventory again: what it shows comes from the server's verification read, never from what was hoped. An
//! unconfirmed claim blocks every Use reset on the account until Check again settles it.
//!
//! Rows from the usage reading (no grant keys) show while the inventory loads, or when it can't be read, and can't
//! be used. Z.ai packs from a dashboard key use the inventory. Other Z.ai accounts link to Z.ai.

use crate::api::{FetchError, send};
use crate::dash::nullable;
use crate::ui::OverlayPortal;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::{Deserialize, Serialize};

#[path = "reset_state.rs"]
mod reset_state;
use reset_state::{AccountState, EARLIER_RESULTS, Evidence, NEEDS_READ, Unresolved};

// ---- the wire (reset-claim-routes.ts) ----------------------------------------------------------------------------

/// GET `/api/accounts/:id/reset-claims`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Inventory {
    #[serde(deserialize_with = "nullable")]
    pub status: String,
    #[serde(deserialize_with = "nullable")]
    pub reason: String,
    pub observed_at_ms: Option<f64>,
    #[serde(deserialize_with = "nullable")]
    pub grants: Vec<Grant>,
    #[serde(deserialize_with = "nullable")]
    pub history: Vec<HistoryEvent>,
    pub pending_attempt: Option<String>,
    pub canonical_account_key: Option<String>,
    pub binding_revision: Option<String>,
    pub evidence: Option<Box<Evidence>>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Grant {
    #[serde(deserialize_with = "nullable")]
    pub grant_key: String,
    #[serde(deserialize_with = "nullable")]
    pub kind: String,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    #[serde(deserialize_with = "nullable")]
    pub refills_text: String,
    pub provider_words: Option<String>,
    pub resets_left: u32,
    pub expires_at_ms: Option<f64>,
    pub claimable: bool,
    pub claim_blocked_reason: Option<String>,
}

/// POST `.../prepare`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Prepared {
    pub evidence: Option<Box<Evidence>>,
    pub account: AccountLabel,
    #[serde(deserialize_with = "nullable")]
    pub confirmation_token: String,
    pub confirmation_key: String,
    pub expires_at_ms: Option<f64>,
    pub grant: Grant,
    /// How much of each limit the grant targets is used in prepare's fresh read.
    #[serde(deserialize_with = "nullable")]
    pub usage: Vec<Refilled>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct AccountLabel {
    #[serde(deserialize_with = "nullable")]
    pub label: String,
}

/// POST root and `.../check`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct ClaimResult {
    pub attempt_order: String,
    pub pending: bool,
    pub evidence: Option<Box<Evidence>>,
    #[serde(deserialize_with = "nullable")]
    pub attempt_key: String,
    #[serde(deserialize_with = "nullable")]
    pub outcome: String,
    /// The allowlisted cause a proven no-send named; empty when the ledger proved none.
    #[serde(deserialize_with = "nullable")]
    pub refusal_reason: String,
    #[serde(deserialize_with = "nullable")]
    pub verification: String,
    pub provider_success: bool,
    pub weekly_reset_at_ms: Option<f64>,
    #[serde(deserialize_with = "nullable")]
    pub windows: Vec<Refilled>,
    #[serde(deserialize_with = "nullable")]
    pub unobserved_windows: Vec<String>,
    /// The target limits' usage in the read the claim was sent on (history, never current usage).
    #[serde(deserialize_with = "nullable")]
    pub sent_usage: Vec<Refilled>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Refilled {
    #[serde(deserialize_with = "nullable")]
    pub id: String,
    pub used_percent: Option<f64>,
}

/// A 409 (or 403) the route explains: an allowlisted native code, and whether the provider write was reached.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Refusal {
    pub evidence: Option<Box<Evidence>>,
    #[serde(deserialize_with = "nullable")]
    pub code: String,
    pub reason: Option<String>,
    pub sent: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct HistoryEvent {
    pub sequence: String,
    pub at_ms: f64,
    #[serde(deserialize_with = "nullable")]
    pub event: String,
    #[serde(deserialize_with = "nullable")]
    pub outcome: String,
    pub details: HistoryDetails,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct HistoryDetails {
    #[serde(deserialize_with = "nullable")]
    pub kind: String,
    #[serde(deserialize_with = "nullable")]
    pub idempotency_hash: String,
}

/// A reset row the usage reading lists (`resetRows` from view-model.mjs): no key, so it can't be used. The wire type
/// is `aac-api`'s, so the page parses exactly what the composer writes.
pub use aac_api::details::ResetRow as ReadingRow;

// ---- the view logic (pure: unit tested) ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Phase {
    Ready,
    /// OpenAI is redeeming this Codex credit now: it keeps its count until the refill finishes, and it is
    /// neither ready nor saved for later.
    Redeeming,
    NotYet,
    Used,
    Expired,
}

impl Phase {
    pub fn word(self) -> &'static str {
        match self {
            Phase::Ready => "Ready",
            Phase::Redeeming => "In progress",
            Phase::NotYet => "Not yet",
            Phase::Used => "Used",
            Phase::Expired => "Expired",
        }
    }
    pub fn spent(self) -> bool {
        matches!(self, Phase::Used | Phase::Expired)
    }
}

/// One table row: one grant (or, from the reading, one grant or card kind).
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// Stable within one list: the grant key, else the reading's key.
    pub key: String,
    /// The opaque key Use reset names; None for a row from the reading.
    pub grant_key: Option<String>,
    pub phase: Phase,
    /// What it refills, in a few words ("Weekly limit"); for an unknown kind, the provider's own words.
    pub refills: String,
    /// The second line under it: the full sentence, or why AAC can't use it.
    pub note: String,
    pub unknown: bool,
    /// Uses this row still has (one grant may hold more than one).
    pub left: u64,
    /// How many resets the row stands for (a used row counts what was used).
    pub count: u64,
    pub expires_at_ms: Option<f64>,
    pub claimable: bool,
    pub recorded: Phase,
    pub sampled_at_ms: Option<f64>,
    pub sampled: String,
}

pub const UNKNOWN_NOTE: &str =
    "AAC doesn't know what this refills yet; it can't be used from here.";

/// The few words for a known kind, as the Refills column says them.
pub fn refill_words(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "session" => "5-hour limit",
        "weekly" => "Weekly limit",
        "full" => "5-hour and weekly limits",
        "fable" => "Fable weekly usage",
        "banked" => "Codex limits OpenAI chooses",
        _ => return None,
    })
}

/// A Codex credit can be used at any usage; OpenAI decides what it refills.
pub const OPENAI_CHOOSES: &str =
    "OpenAI chooses which limits refill. If nothing refills, nothing is spent.";

/// What is used now on the limits a grant targets, from prepare's fresh read: "Weekly 60% used, 5-hour 2% used."
/// Weekly comes first; a limit without a known length keeps its position name. None when nothing was read.
pub fn used_now(usage: &[Refilled]) -> Option<String> {
    let name = |id: &str| match id {
        "seven_day" => Some((0, "Weekly")),
        "five_hour" => Some((1, "5-hour")),
        "primary" => Some((2, "Primary limit")),
        "secondary" => Some((3, "Secondary limit")),
        _ => None,
    };
    let mut parts: Vec<(u8, &str, f64)> = usage
        .iter()
        .filter_map(|w| {
            let (order, label) = name(&w.id)?;
            Some((order, label, w.used_percent.filter(|v| v.is_finite())?))
        })
        .collect();
    parts.sort_by_key(|(order, _, _)| *order);
    let words: Vec<String> = parts
        .into_iter()
        .enumerate()
        .map(|(i, (_, label, used))| {
            let label = if i == 0 {
                label.to_string()
            } else {
                label.to_lowercase()
            };
            format!("{label} {} used", crate::fmt::pct(used))
        })
        .collect();
    (!words.is_empty()).then(|| format!("{}.", words.join(", ")))
}

/// The reset's own name, for the dialog and the history.
pub fn kind_name(kind: &str) -> &'static str {
    match kind {
        "session" => "5-hour reset",
        "weekly" => "Weekly reset",
        "full" => "Full reset",
        "fable" => "Fable reset",
        "banked" => "Banked reset",
        _ => "Other reset",
    }
}

/// Why AAC can't use a reset that is still there, in one sentence.
pub fn why_not(reason: &str, provider: &str) -> String {
    match reason {
        "unknown-grant-kind" => UNKNOWN_NOTE.into(),
        "provider-read-only" if provider == "zai" => "Z.ai cards are used in Z.ai; AAC only lists them.".into(),
        "provider-read-only" => "AAC can't use resets for this provider.".into(),
        "exact-grant-unavailable" | "unsupported-grant-id" => {
            "The provider didn't name this exact reset, so AAC can't pick it safely.".into()
        }
        "credential-host-unavailable" if provider == "claude" => {
            "The computer with this account's verified Claude sign-in is unavailable right now.".into()
        }
        "credential-host-unavailable" => "AAC can't find this login's saved profile on this computer.".into(),
        "step3-reset-unavailable" => {
            "With Central Logins step 3 on, reset claims use this account's T3 Codex login, and no T3 instance on this computer is signed in to it.".into()
        }
        "step3-reset-renewal-due" => {
            "This account's T3 Codex login is due for renewal, and only T3 renews it. Use the account in T3, then check again.".into()
        }
        "account-changed-usage-unavailable" => "Account changed; usage unavailable. Earlier claim results stay with the previous account.".into(),
        "identity-unconfirmed" | "identity-changed" => {
            "AAC couldn't confirm which account this is, so it won't use this reset.".into()
        }
        "stale-inventory" => "AAC couldn't verify a fresh reset inventory for this account.".into(),
        "no-matching-code-login" => "AAC found no matching Claude Code login on Windows for this account.".into(),
        "ambiguous-code-login" => "AAC found several matching Claude Code logins on Windows and couldn't select one for this reset.".into(),
        "claim-unproven" => "AAC has yet to verify that this key can use a reset pack.".into(),
        "reset-inventory-unavailable" if provider == "zai" => "Z.ai reset pack inventory is unavailable.".into(),
        "reset-inventory-unavailable" => INVENTORY_UNREAD.into(),
        "grant-unavailable" => "The provider says this reset can't be used yet.".into(),
        "redeeming" => "OpenAI is using this reset now.".into(),
        "no-fable-usage" => "Fable usage is at 0%. There is no Fable usage to reset.".into(),
        "no-weekly-usage" => "Overall weekly usage is at 0%. AAC needs weekly usage to verify this reset.".into(),
        "refill-windows-unconfirmed" if provider == "codex" => {
            "AAC can't read this account's Codex limits right now, so it won't use this reset.".into()
        }
        "refill-windows-unconfirmed" if provider == "claude" => {
            "Use reset becomes available when Claude reports the usage AAC needs to verify this reset.".into()
        }
        "refill-windows-unconfirmed" => "AAC can't confirm which limit this refills right now.".into(),
        // Resets go through the Claude Desktop profile on Windows, or its Claude Code login when Desktop is signed out.
        "signed-out" if provider == "claude" => {
            "Resets need a working Claude sign-in for this account on Windows: Claude Desktop is signed out there and no working Claude Code login for this account was found. To sign in, use Open on Windows above: it opens this account's Claude Desktop, which shows its sign-in window.".into()
        }
        "signed-out" => "This login is signed out.".into(),
        "cooldown" => "The provider asked AAC to wait before another reset.".into(),
        "rate-limited" if provider == "claude" => "Claude is limiting reset requests. Try again later.".into(),
        "rate-limited" => "Too many reset tries in a short time; wait a minute.".into(),
        "claim-token-outstanding" => "A claim started on another page may still arrive. Check again before using another reset.".into(),
        "already-running" => "A reset read for this account is already running. Try again in a moment.".into(),
        "check-again-required" => "A reset claim on this account is still unconfirmed.".into(),
        _ => CANT_USE_NOW.into(),
    }
}

const CANT_USE_NOW: &str = "AAC can't use this reset from here right now.";
pub const INVENTORY_UNREAD: &str = "AAC couldn't read this account's reset inventory.";

/// The inventory as table rows, in the order that matters.
pub fn rows_from_inventory(inv: &Inventory, provider: &str, now_ms: f64) -> Vec<Row> {
    let mut rows: Vec<Row> = inv
        .grants
        .iter()
        .map(|g| {
            let unknown = g.kind == "unknown" || refill_words(&g.kind).is_none();
            let reason = g.claim_blocked_reason.clone().unwrap_or_default();
            let phase = if provider == "zai" && g.expires_at_ms.is_some_and(|e| e <= now_ms) {
                Phase::Expired
            } else if g.resets_left == 0 {
                Phase::Used
            } else if g.expires_at_ms.is_some_and(|e| e <= now_ms) {
                Phase::Expired
            } else if reason == "redeeming" {
                Phase::Redeeming
            } else if reason == "grant-unavailable" {
                Phase::NotYet
            } else {
                Phase::Ready
            };
            let refills = if unknown {
                match g
                    .provider_words
                    .as_deref()
                    .map(str::trim)
                    .filter(|w| !w.is_empty())
                {
                    Some(words) => format!("\u{201c}{words}\u{201d}"),
                    None => "A reset of another kind".into(),
                }
            } else if provider == "zai" {
                g.label.clone()
            } else {
                refill_words(&g.kind).unwrap_or_default().into()
            };
            let claimable =
                g.claimable && phase == Phase::Ready && !unknown && !g.grant_key.is_empty();
            let note = if unknown {
                UNKNOWN_NOTE.into()
            } else if phase.spent() || claimable {
                g.refills_text.clone()
            } else if provider == "zai" {
                format!("{} {}", g.refills_text, why_not(&reason, provider))
            } else {
                why_not(&reason, provider)
            };
            Row {
                key: g.grant_key.clone(),
                grant_key: (!g.grant_key.is_empty()).then(|| g.grant_key.clone()),
                phase,
                refills,
                note,
                unknown,
                left: u64::from(g.resets_left),
                count: u64::from(g.resets_left.max(1)),
                expires_at_ms: g.expires_at_ms,
                claimable,
                recorded: phase,
                sampled_at_ms: None,
                sampled: String::new(),
            }
        })
        .collect();
    sort_rows(&mut rows);
    rows
}

/// The reading's rows: never usable from here.
fn reading_phase(r: &ReadingRow, at_ms: Option<f64>) -> Phase {
    match r.state.as_str() {
        "used" => Phase::Used,
        "expired" => Phase::Expired,
        _ if r.left == 0 => Phase::Used,
        _ if r
            .expires_at_ms
            .zip(at_ms)
            .is_some_and(|(expires, at)| expires <= at) =>
        {
            Phase::Expired
        }
        "saved" => Phase::NotYet,
        _ => Phase::Ready,
    }
}

pub fn rows_from_reading(rows: &[ReadingRow], now_ms: f64) -> Vec<Row> {
    let mut out: Vec<Row> = rows
        .iter()
        .map(|r| {
            let phase = reading_phase(r, Some(now_ms));
            Row {
                key: r.key.clone(),
                grant_key: None,
                phase,
                refills: if r.refills.is_empty() {
                    "Not reported".into()
                } else {
                    r.refills.clone()
                },
                note: String::new(),
                unknown: false,
                left: r.left,
                count: r.count.max(r.left).max(1),
                expires_at_ms: r.expires_at_ms,
                claimable: false,
                recorded: reading_phase(r, r.sampled_at_ms),
                sampled_at_ms: r.sampled_at_ms,
                sampled: r.sampled.clone(),
            }
        })
        .collect();
    sort_rows(&mut out);
    out
}

/// Usable first, then a reset OpenAI is using right now, then not yet, unknown kinds, and used or expired rows at
/// the bottom.
pub fn sort_rows(rows: &mut [Row]) {
    let rank = |r: &Row| match r.phase {
        Phase::Ready if !r.unknown => 0,
        Phase::Redeeming => 1,
        Phase::NotYet if !r.unknown => 2,
        Phase::Ready | Phase::NotYet => 3,
        Phase::Used | Phase::Expired => 4,
    };
    rows.sort_by(|a, b| {
        rank(a).cmp(&rank(b)).then_with(|| {
            let (x, y) = (
                a.expires_at_ms.unwrap_or(f64::MAX),
                b.expires_at_ms.unwrap_or(f64::MAX),
            );
            if rank(a) == 4 {
                y.total_cmp(&x)
            } else {
                x.total_cmp(&y)
            }
        })
    });
}

/// What the counts add up to.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Counts {
    pub ready: u128,
    /// Codex credits OpenAI is redeeming now; never part of `not_yet` or `ready`.
    pub redeeming: u128,
    pub not_yet: u128,
    pub unknown: u128,
    pub used: u128,
}

pub fn counts(rows: &[Row]) -> Counts {
    counts_by(rows, |r| r.phase)
}

fn counts_by(rows: &[Row], phase_of: impl Fn(&Row) -> Phase) -> Counts {
    let mut c = Counts::default();
    for r in rows {
        match phase_of(r) {
            Phase::Ready | Phase::NotYet if r.unknown => c.unknown += u128::from(r.left),
            Phase::Ready => c.ready += u128::from(r.left),
            Phase::Redeeming => c.redeeming += u128::from(r.left),
            Phase::NotYet => c.not_yet += u128::from(r.left),
            Phase::Used => c.used += u128::from(r.count),
            Phase::Expired => {}
        }
    }
    c
}

fn plural(n: u128, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// A reset OpenAI is redeeming right now, in the owner's words: neither saved for later nor ready to use.
fn redeeming_words(n: u128) -> String {
    if n == 1 {
        "OpenAI is using this reset now.".into()
    } else {
        format!("OpenAI is using {n} resets now.")
    }
}

/// The group's answer as one sentence: the bold lead, then the rest. `day` words a time as "Dec 10".
pub fn summary(rows: &[Row], mode: &str, day: &dyn Fn(f64) -> String) -> (String, String) {
    if mode == "qwen" {
        return (
            "No resets on this plan.".into(),
            "Qwen's only top-up is a Credit Pack, bought in the Qwen console.".into(),
        );
    }
    let (one, many) = match mode {
        "zai" => ("reset card", "reset cards"),
        "zai-local" => ("reset pack", "reset packs"),
        _ => ("rate-limit reset", "rate-limit resets"),
    };
    let c = counts(rows);
    let lead = if c.ready > 0 {
        format!("{} ready.", plural(c.ready, one, many))
    } else if c.redeeming > 0 {
        redeeming_words(c.redeeming)
    } else if c.not_yet > 0 {
        format!("{} saved, not usable yet.", plural(c.not_yet, one, many))
    } else if c.unknown > 0 {
        format!("No {one} AAC can use.")
    } else if !rows.is_empty() {
        format!("No {many} left.")
    } else {
        format!("No {many} listed.")
    };
    let mut rest: Vec<String> = vec![];
    let soonest = rows
        .iter()
        .filter(|r| r.phase == Phase::Ready && !r.unknown)
        .filter_map(|r| r.expires_at_ms)
        .min_by(f64::total_cmp);
    if let Some(at) = soonest {
        rest.push(if c.ready == 1 {
            format!("It expires {}.", day(at))
        } else {
            format!("The first expires {}.", day(at))
        });
    }
    if c.ready > 0 && c.redeeming > 0 {
        rest.push(redeeming_words(c.redeeming));
    }
    if c.ready > 0 && c.not_yet > 0 {
        rest.push(format!(
            "{} more {} not usable yet.",
            c.not_yet,
            if c.not_yet == 1 { "is" } else { "are" }
        ));
    }
    if c.unknown > 0 {
        rest.push(format!(
            "{} of a kind AAC doesn't know yet, so it can't use {}.",
            plural(c.unknown, "more is", "more are"),
            if c.unknown == 1 { "it" } else { "them" }
        ));
    }
    if mode == "zai" && c.ready + c.not_yet > 0 {
        rest.push("Use them in Z.ai; AAC lists them but can't use them from here.".into());
    }
    (lead, rest.join(" "))
}

/// The head's end: "2 ready, 1 used" (the ready count bold); empty without rows.
pub fn head_end(rows: &[Row]) -> Option<(u128, String)> {
    if rows.is_empty() {
        return None;
    }
    let c = counts(rows);
    let mut tail = vec![];
    if c.redeeming > 0 {
        tail.push(format!("{} in progress", c.redeeming));
    }
    if c.not_yet > 0 {
        tail.push(format!("{} not yet", c.not_yet));
    }
    if c.used > 0 {
        tail.push(format!("{} used", c.used));
    }
    Some((
        c.ready,
        if tail.is_empty() {
            " ready".into()
        } else {
            format!(" ready, {}", tail.join(", "))
        },
    ))
}

/// "in 29 days", "in 5 h", "in 40 min"; empty for a time that has passed.
pub fn until_words(ms: f64) -> String {
    if !ms.is_finite() || ms <= 0.0 {
        return String::new();
    }
    let minutes = (ms / 60_000.0).floor() as i64;
    let hours = minutes / 60;
    let days = hours / 24;
    if days >= 2 {
        format!("in {days} days")
    } else if hours >= 1 {
        format!("in {hours} h")
    } else {
        format!("in {} min", minutes.max(1))
    }
}

/// How a result reads in place, and what it allows next.
#[derive(Clone, Debug, PartialEq)]
pub struct Said {
    pub text: String,
    /// Shown as a problem (crit) rather than plain.
    pub bad: bool,
    /// Check again is offered (a pending claim).
    pub check: bool,
}

pub fn result_said(r: &ClaimResult, provider: &str) -> Said {
    let mut said = result_words(r, provider);
    // Codex usage can move while the dialog is open; a sent claim says the numbers it was sent at.
    if provider == "codex"
        && matches!(
            r.outcome.as_str(),
            "claimed" | "claimed-unconfirmed" | "nothing-to-reset"
        )
        && let Some(sent) = used_now(&r.sent_usage)
    {
        said.text = format!("{} When sent: {sent}", said.text);
    }
    said
}

fn result_words(r: &ClaimResult, provider: &str) -> Said {
    let plain = |text: &str| Said {
        text: text.into(),
        bad: false,
        check: false,
    };
    let bad = |text: &str| Said {
        text: text.into(),
        bad: true,
        check: false,
    };
    match r.outcome.as_str() {
        "claimed" if !r.unobserved_windows.is_empty() => {
            let limits = r.unobserved_windows.iter().map(|id| match id.as_str() {
                "five_hour" => "5-hour limit",
                "seven_day" => "weekly limit",
                "seven_day_overage_included" => "Fable included usage",
                _ => id,
            }).collect::<Vec<_>>().join(", ");
            plain(&format!("Reset confirmed from the limits AAC could check. No comparable reading for {limits}."))
        }
        "claimed" if provider == "zai" => {
            let mut text = "Reset applied and confirmed.".to_string();
            if let Some(usage) = used_now(&r.windows) {
                text.push_str(&format!(" {usage}"));
            }
            if let Some(at) = r.weekly_reset_at_ms {
                text.push_str(&format!(" The new week ends {}.", when(at)));
            }
            plain(&text)
        }
        "claimed" => plain("Reset applied and confirmed."),
        "not-applied" => plain("The reset was not applied. The same pack is still available."),
        // A Codex claim is confirmed by the exact credit being spent, not by any limit falling.
        "claimed-unconfirmed" if r.provider_success && provider == "codex" => Said {
            text: "Reset was applied, but AAC hasn't seen the credit spent yet. Check again.".into(),
            bad: true,
            check: true,
        },
        "claimed-unconfirmed" if r.provider_success => Said {
            text: "Reset was applied, but AAC could not confirm the new limits. Check again.".into(),
            bad: true,
            check: true,
        },
        "claimed-unconfirmed" => Said {
            text: "AAC sent the reset but got no clear answer, so it may have been used. Check again before using another."
                .into(),
            bad: true,
            check: true,
        },
        "nothing-to-reset" => plain("Nothing to reset right now. Nothing was spent."),
        // A proven no-send names its allowlisted cause; the generic sentence stays the fallback.
        "not-sent" if !r.refusal_reason.is_empty() => bad(&format!(
            "{} Nothing was spent.",
            why_not(&r.refusal_reason, provider)
        )),
        "not-sent" => bad("AAC did not send this reset. Nothing was spent."),
        "no-credit" => bad("That reset is no longer there. Nothing was spent."),
        "already-used" => bad("That reset was already used."),
        "cooldown" => bad("The provider asked AAC to wait before another reset. Nothing was spent."),
        "rate-limited" if provider == "claude" => bad("Claude is limiting reset requests. Nothing was spent; try again later."),
        "rate-limited" => bad("Too many reset tries in a short time. Nothing was spent; wait a minute."),
        "signed-out" => bad("The provider says this login is signed out. Nothing was spent."),
        "identity-changed" => bad("The signed-in account changed. Nothing was spent."),
        _ => bad("The provider couldn't take the reset right now. Nothing was spent."),
    }
}

/// A refused prepare or claim.
pub fn refusal_said(r: &Refusal, provider: &str) -> Said {
    let bad = |text: String| Said {
        text,
        bad: true,
        check: false,
    };
    if r.code == "browser-session-required" {
        return bad(
            "Using a reset needs a signed-in dashboard session. Paired apps can only view resets."
                .into(),
        );
    }
    if r.sent != Some(false) {
        return Said {
            text: "AAC could not confirm whether this reset was sent. It may have been used; check again before using another.".into(),
            bad: true,
            check: true,
        };
    }
    match r.reason.as_deref() {
        Some("confirmation-invalid") => bad("Not used: this confirmation expired or was already used. Nothing was sent; open it again.".into()),
        Some("grant-changed") => bad("Not used: this grant changed since you opened it. Nothing was sent. Check the grants and try again.".into()),
        Some("stale-inventory") => bad("AAC's fresh read came back too old. Nothing was sent; try again.".into()),
        Some("claim-token-outstanding") => Said {
            text: "Not used: a claim started on another page may still arrive. Nothing was sent for this action; check again before using another reset.".into(),
            bad: true, check: true,
        },
        Some("check-again-required") => Said {
            text: "Not used: another reset claim on this account is still unconfirmed. Nothing was sent for this action; check it before using another.".into(),
            bad: true,
            check: true,
        },
        Some(reason) => bad(format!("Not used: {} Nothing was sent.", why_not(reason, provider))),
        None => bad("AAC couldn't use this reset right now. Nothing was sent.".into()),
    }
}

/// One claim in the history: when it started, which kind, how it ended (newest first).
#[derive(Clone, Debug, PartialEq)]
pub struct HistoryRow {
    pub at_ms: f64,
    pub kind: String,
    pub result: &'static str,
}

pub fn history_word(outcome: &str) -> &'static str {
    match outcome {
        "claimed" => "Used, confirmed",
        "claimed-unconfirmed" => "Unconfirmed",
        "not-applied" => "Not applied",
        "nothing-to-reset" => "Nothing to reset",
        "not-sent" => "Not sent",
        "no-credit" => "No reset left",
        "already-used" => "Already used",
        "cooldown" => "Asked to wait",
        "rate-limited" => "Too many tries",
        "signed-out" => "Signed out",
        "identity-changed" => "Account changed",
        _ => "Provider unavailable",
    }
}

/// Each claim attempt once, with its latest verification. Prepares that were never used are left out.
pub fn history_rows(events: &[HistoryEvent]) -> Vec<HistoryRow> {
    let mut rows: Vec<(String, HistoryRow)> = vec![];
    for e in events {
        if e.event != "attempt" && e.event != "verification" {
            continue;
        }
        let id = e.details.idempotency_hash.clone();
        match rows.iter_mut().find(|(k, _)| !id.is_empty() && *k == id) {
            Some((_, row)) => {
                if e.event == "verification" {
                    row.result = history_word(&e.outcome);
                }
            }
            None => rows.push((
                id,
                HistoryRow {
                    at_ms: e.at_ms,
                    kind: kind_name(&e.details.kind).into(),
                    result: history_word(&e.outcome),
                },
            )),
        }
    }
    let mut out: Vec<HistoryRow> = rows.into_iter().map(|(_, r)| r).collect();
    out.sort_by(|a, b| b.at_ms.total_cmp(&a.at_ms));
    out
}

fn history_summary(row: &HistoryRow, format_time: impl Fn(f64) -> String) -> String {
    format!(
        "Last claim at {}: {}. {}. Every claim on this account is kept.",
        format_time(row.at_ms),
        row.kind,
        row.result
    )
}

/// The client's own deadline for a confirmation: the server's 120 s counted from when prepare was sent (the server
/// starts later, so this is never later than its own), less the time a fresh read before the claim may take.
pub const CONFIRM_LIFE_MS: f64 = 120_000.0;
pub const CONFIRM_MARGIN_MS: f64 = 10_000.0;

pub fn confirm_deadline(
    sent_at_ms: f64,
    server_expires_at_ms: Option<f64>,
    server_now_guess_ms: f64,
) -> f64 {
    let local = sent_at_ms + CONFIRM_LIFE_MS - CONFIRM_MARGIN_MS;
    // A server whose clock agrees with ours may say it ends sooner; never later.
    match server_expires_at_ms {
        Some(at) if (at - server_now_guess_ms).abs() <= CONFIRM_LIFE_MS => {
            local.min(at - CONFIRM_MARGIN_MS)
        }
        _ => local,
    }
}

/// When "Open it again" may be pressed: not before the server has freed this dialog's own
/// confirmation token. The server frees it at `expiresAtMs`; the confirm deadline ends
/// `CONFIRM_MARGIN_MS` earlier to leave room for the claim's fresh read, so offering reopen at
/// that deadline met a server still holding the token. Reopen waits for the later of that expiry
/// and the confirm deadline plus the margin, and—like `confirm_deadline`—ignores a server expiry
/// whose clock skew exceeds one confirmation life, falling back to the client-side bound.
pub fn reopen_deadline(
    server_expires_at_ms: Option<f64>,
    confirm_deadline_ms: f64,
    server_now_guess_ms: f64,
) -> f64 {
    let local = confirm_deadline_ms + CONFIRM_MARGIN_MS;
    // The same clock-skew guard as confirm_deadline: trust a server expiry only when it agrees
    // with our clock within one confirmation life. Never offer reopen before the confirm deadline
    // plus the margin, so a skewed or absent expiry cannot re-expose the early-click refusal.
    match server_expires_at_ms {
        Some(at) if (at - server_now_guess_ms).abs() <= CONFIRM_LIFE_MS => local.max(at),
        _ => local,
    }
}

/// "1:05" left on the confirmation.
pub fn countdown(ms_left: f64) -> String {
    let s = (ms_left.max(0.0) / 1000.0).ceil() as i64;
    format!("{}:{:02}", s / 60, s % 60)
}

// ---- the lock on spending while a claim is unresolved ------------------------------------------------------------

/// Whether a row's Use reset can be pressed.
pub fn use_enabled(claimable: bool, lock: &Unresolved, dialog: &Dialog) -> bool {
    claimable && !lock.blocks() && *dialog == Dialog::Closed
}

// ---- the server calls -------------------------------------------------------------------------------------------

fn base(account: &str) -> String {
    format!(
        "/api/accounts/{}/reset-claims",
        String::from(js_sys::encode_uri_component(account))
    )
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PrepareBody<'a> {
    grant_key: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ClaimBody<'a> {
    grant_key: &'a str,
    confirmation_token: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CheckBody<'a> {
    attempt_key: &'a str,
}

/// What a call came back with.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer<T> {
    Ok(T),
    Refused(Refusal),
    /// No answer (dropped connection or timeout): for a claim, it may have been sent.
    Lost,
    Failed(String),
}

fn answer<T: for<'de> Deserialize<'de>>(result: Result<(u16, String), FetchError>) -> Answer<T> {
    match result {
        Ok((200, text)) => match serde_json::from_str::<T>(&text) {
            Ok(v) => Answer::Ok(v),
            Err(_) => Answer::Failed("The server's answer could not be read.".into()),
        },
        Ok((401, _)) => Answer::Failed("Signed out. Sign in again to use resets.".into()),
        Ok((403 | 409, text)) => Answer::Refused(serde_json::from_str(&text).unwrap_or_default()),
        Ok((status, _)) => Answer::Failed(format!("The server answered {status}.")),
        Err(FetchError::Offline) => Answer::Lost,
        Err(e) => Answer::Failed(e.sentence()),
    }
}

pub async fn load(account: &str) -> Answer<Inventory> {
    answer(send("GET", &base(account), None).await)
}

pub async fn prepare(account: &str, grant_key: &str) -> Answer<Prepared> {
    let body = serde_json::to_string(&PrepareBody { grant_key }).unwrap_or_default();
    answer(send("POST", &format!("{}/prepare", base(account)), Some(body)).await)
}

pub async fn claim(account: &str, grant_key: &str, token: &str) -> Answer<ClaimResult> {
    let body = serde_json::to_string(&ClaimBody {
        grant_key,
        confirmation_token: token,
    })
    .unwrap_or_default();
    answer(send("POST", &base(account), Some(body)).await)
}

pub async fn check(account: &str, attempt_key: &str) -> Answer<ClaimResult> {
    let body = serde_json::to_string(&CheckBody { attempt_key }).unwrap_or_default();
    answer(send("POST", &format!("{}/check", base(account)), Some(body)).await)
}

// ---- dates (the device's own time zone) ---------------------------------------------------------------------------

fn date_with(ms: f64, time: bool) -> String {
    let date = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(ms));
    if date.get_time().is_nan() {
        return String::new();
    }
    let options = js_sys::Object::new();
    let set = |k: &str, v: &str| {
        let _ = js_sys::Reflect::set(&options, &k.into(), &v.into());
    };
    set("month", "short");
    set("day", "numeric");
    if time {
        set("hour", "numeric");
        set("minute", "2-digit");
    }
    date.to_locale_string("en-US", &options).into()
}

/// "Dec 10, 5:00 PM".
pub fn when(ms: f64) -> String {
    date_with(ms, true)
}

/// "Dec 10".
pub fn day(ms: f64) -> String {
    date_with(ms, false)
}

// ---- the state one open Details keeps ----------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum Load {
    Idle,
    Loading,
    Ready(Inventory),
    Failed(String),
}

fn inventory_read_note(load: &Load, provider: &str) -> Option<(String, bool)> {
    match load {
        Load::Loading | Load::Idle => {
            Some(("Checking which resets AAC can use\u{2026}".into(), false))
        }
        Load::Failed(text) => Some((
            format!("{text} Resets can't be used from here until it can."),
            true,
        )),
        Load::Ready(inv) if inv.status != "ok" => {
            let why = why_not(&inv.reason, provider);
            let why = if why == CANT_USE_NOW && provider == "claude" {
                INVENTORY_UNREAD.to_string()
            } else {
                why
            };
            Some((format!("{why} Resets can't be used from here."), true))
        }
        Load::Ready(_) => None,
    }
}

const LIVE_READING: &str = "Live";

pub fn reading_is_live(state: &str) -> bool {
    state == LIVE_READING
}

fn reading_stands_in_for_inventory(load: &Load, mode: &str, reading_live: bool) -> bool {
    let provider_lists_only = matches!(load, Load::Ready(i) if i.reason == "provider-read-only");
    match mode {
        "claim" => true,
        "zai" => !(provider_lists_only && reading_live),
        _ => false,
    }
}

fn rows_for_load(
    load: &Load,
    provider: &str,
    mode: &str,
    reading_rows: &[ReadingRow],
    now: f64,
    reading_live: bool,
) -> (Vec<Row>, bool) {
    match load {
        Load::Ready(inventory) if inventory.status == "ok" || inventory.status == "unsupported" => {
            (rows_from_inventory(inventory, provider, now), false)
        }
        _ => {
            let rows = rows_from_reading(reading_rows, now);
            let last_reported =
                !rows.is_empty() && reading_stands_in_for_inventory(load, mode, reading_live);
            (rows, last_reported)
        }
    }
}

pub fn last_reported_words(reported_at: Option<&str>) -> String {
    match reported_at {
        Some(at) => format!("Last reported {at}"),
        None => "Last reported, time unknown".into(),
    }
}

pub const REPORTED_APART: &str = "Last reported at different times";

fn sample_of(row: &Row) -> Option<(f64, &str)> {
    row.sampled_at_ms
        .zip(Some(row.sampled.trim()))
        .filter(|(_, words)| !words.is_empty())
}

pub fn samples_differ(rows: &[Row]) -> bool {
    rows.windows(2)
        .any(|pair| sample_of(&pair[0]).map(|(at, _)| at) != sample_of(&pair[1]).map(|(at, _)| at))
}

pub fn last_reported_head(rows: &[Row]) -> String {
    if samples_differ(rows) {
        return REPORTED_APART.into();
    }
    last_reported_words(rows.first().and_then(sample_of).map(|(_, words)| words))
}

pub fn row_reported_words(row: &Row) -> String {
    match sample_of(row) {
        Some((_, words)) => format!("Reported {words}"),
        None => "Reported, time unknown".into(),
    }
}

pub fn last_reported_summary(rows: &[Row], mode: &str) -> String {
    let (one, many) = match mode {
        "zai" => ("reset card", "reset cards"),
        "zai-local" => ("reset pack", "reset packs"),
        _ => ("rate-limit reset", "rate-limit resets"),
    };
    let c = counts_by(rows, |r| r.recorded);
    if c.ready > 0 && c.not_yet > 0 {
        format!(
            "{} available and {} saved, not usable yet, when last reported.",
            plural(c.ready, one, many),
            c.not_yet
        )
    } else if c.ready > 0 {
        format!("{} left when last reported.", plural(c.ready, one, many))
    } else if c.not_yet > 0 {
        format!(
            "{} saved, not usable yet, when last reported.",
            plural(c.not_yet, one, many)
        )
    } else if c.unknown > 0 {
        format!("No {one} AAC can use when last reported.")
    } else if !rows.is_empty() {
        format!("No {many} left when last reported.")
    } else {
        format!("No {many} listed.")
    }
}

pub const ZAI_CARDS_LAST_REPORTED: &str =
    "Check them in Z.ai; AAC lists them but can't use them from here.";

pub fn last_reported_rest(rows: &[Row], mode: &str) -> String {
    let c = counts_by(rows, |r| r.recorded);
    if mode == "zai" && c.ready + c.not_yet > 0 {
        ZAI_CARDS_LAST_REPORTED.into()
    } else {
        String::new()
    }
}

pub fn row_word(phase: Phase, last_reported: bool) -> &'static str {
    match phase {
        Phase::Ready if last_reported => "Last reported",
        phase => phase.word(),
    }
}

#[cfg(test)]
mod inventory_read_note_tests {
    use super::*;

    #[test]
    fn code_login_refusals_explain_the_saved_login_problem() {
        assert!(
            why_not("no-matching-code-login", "claude").contains("no matching Claude Code login")
        );
        assert!(
            why_not("ambiguous-code-login", "claude")
                .contains("several matching Claude Code logins")
        );
    }

    #[test]
    fn step3_refusals_say_which_t3_login_is_missing_or_due_for_renewal() {
        assert!(why_not("step3-reset-unavailable", "codex").contains("no T3 instance"));
        assert!(why_not("step3-reset-renewal-due", "codex").contains("only T3 renews it"));
    }

    #[test]
    fn unconfirmed_or_stale_claude_inventory_keeps_last_reported_rows_list_only() {
        let reading = [ReadingRow {
            key: "fixture".into(),
            state: "ready".into(),
            left: 2,
            count: 2,
            ..Default::default()
        }];
        for (reason, expected) in [
            (
                "identity-unconfirmed",
                "AAC couldn't confirm which account this is",
            ),
            (
                "stale-inventory",
                "AAC couldn't verify a fresh reset inventory",
            ),
        ] {
            let load = Load::Ready(Inventory {
                status: "unavailable".into(),
                reason: reason.into(),
                ..Default::default()
            });
            let (text, bad) = inventory_read_note(&load, "claude").unwrap();
            assert!(bad && text.contains(expected));
            let (rows, last_reported) = rows_for_load(&load, "claude", "claim", &reading, 0., true);
            assert!(last_reported);
            assert_eq!(rows.len(), 1);
            assert!(!rows[0].claimable && rows[0].grant_key.is_none());
        }
    }

    #[test]
    fn every_reset_provider_marks_reading_rows_that_stand_in_for_its_inventory() {
        let reading = [
            ReadingRow {
                key: "ready".into(),
                state: "ready".into(),
                left: 2,
                count: 2,
                ..Default::default()
            },
            ReadingRow {
                key: "used".into(),
                state: "used".into(),
                left: 0,
                count: 1,
                ..Default::default()
            },
        ];
        let unavailable = |reason: &str| {
            Load::Ready(Inventory {
                status: "unavailable".into(),
                reason: reason.into(),
                ..Default::default()
            })
        };
        for reading_live in [true, false] {
            for (provider, mode, load) in [
                ("claude", "claim", unavailable("stale-inventory")),
                ("codex", "claim", unavailable("stale-inventory")),
                ("codex", "claim", Load::Failed("offline".into())),
                ("codex", "claim", Load::Loading),
                ("zai", "zai", unavailable("reset-inventory-unavailable")),
                ("zai", "zai", Load::Failed("offline".into())),
            ] {
                let (rows, last_reported) =
                    rows_for_load(&load, provider, mode, &reading, 0., reading_live);
                assert!(last_reported, "{provider} {load:?}");
                let words: Vec<_> = rows
                    .iter()
                    .map(|row| row_word(row.phase, last_reported))
                    .collect();
                assert_eq!(words, ["Last reported", "Used"], "{provider} {load:?}");
                let lead =
                    last_reported_summary(&rows, if mode == "zai" { "zai-local" } else { "" });
                assert!(!lead.to_lowercase().contains("ready"), "{lead}");
            }
        }
        for (provider, mode, load) in [
            ("zai", "zai", unavailable("provider-read-only")),
            ("qwen", "qwen", unavailable("x")),
            ("cursor", "", Load::Idle),
        ] {
            let (_, last_reported) = rows_for_load(&load, provider, mode, &reading, 0., true);
            assert!(!last_reported, "{provider} {load:?}");
        }
        let ok = Load::Ready(Inventory {
            status: "ok".into(),
            ..Default::default()
        });
        for reading_live in [true, false] {
            assert!(!rows_for_load(&ok, "codex", "claim", &reading, 0., reading_live).1);
            assert!(!rows_for_load(&ok, "zai", "zai", &reading, 0., reading_live).1);
            assert!(
                !rows_for_load(
                    &unavailable("stale-inventory"),
                    "codex",
                    "claim",
                    &[],
                    0.,
                    reading_live
                )
                .1
            );
        }
    }

    #[test]
    fn remote_zai_cards_follow_the_reading_freshness_and_keep_pointing_to_zai() {
        let reading = [
            ReadingRow {
                key: "zai:one|reset-packs-5h".into(),
                refills: "5-hour quota".into(),
                state: "ready".into(),
                left: 2,
                count: 2,
                sampled_at_ms: Some(1.0e12),
                sampled: "Dec 2, 11:53 AM, 2h ago".into(),
                ..Default::default()
            },
            ReadingRow {
                key: "zai:one|reset-packs-5h|used".into(),
                refills: "5-hour quota".into(),
                state: "used".into(),
                left: 0,
                count: 1,
                sampled_at_ms: Some(1.0e12),
                sampled: "Dec 2, 11:53 AM, 2h ago".into(),
                ..Default::default()
            },
        ];
        let read_only = Load::Ready(Inventory {
            status: "unavailable".into(),
            reason: "provider-read-only".into(),
            ..Default::default()
        });
        let now = 1.0e12 + 7.2e6;
        let (live_rows, live_last_reported) =
            rows_for_load(&read_only, "zai", "zai", &reading, now, true);
        assert!(!live_last_reported);
        assert_eq!(
            summary(&live_rows, "zai", &|_| String::new()).0,
            "2 reset cards ready."
        );
        assert_eq!(row_word(live_rows[0].phase, live_last_reported), "Ready");

        let (rows, last_reported) = rows_for_load(&read_only, "zai", "zai", &reading, now, false);
        assert!(last_reported);
        let words: Vec<_> = rows
            .iter()
            .map(|row| row_word(row.phase, last_reported))
            .collect();
        assert_eq!(words, ["Last reported", "Used"]);
        assert_eq!(
            last_reported_head(&rows),
            "Last reported Dec 2, 11:53 AM, 2h ago"
        );
        let lead = last_reported_summary(&rows, "zai");
        assert_eq!(lead, "2 reset cards left when last reported.");
        assert_eq!(last_reported_rest(&rows, "zai"), ZAI_CARDS_LAST_REPORTED);
        assert!(ZAI_CARDS_LAST_REPORTED.contains("Z.ai"));
        assert!(
            !format!("{lead} {ZAI_CARDS_LAST_REPORTED}")
                .to_lowercase()
                .contains("ready")
        );
        assert_eq!(last_reported_rest(&rows, "claim"), "");
        let none_left = rows_from_reading(&reading[1..], now);
        assert_eq!(last_reported_rest(&none_left, "zai"), "");
    }

    #[test]
    fn only_a_live_reading_status_counts_as_live() {
        assert!(reading_is_live("Live"));
        for state in [
            "Cached",
            "Refresh failed",
            "Sign-in needed",
            "Unavailable",
            "",
            "live",
        ] {
            assert!(!reading_is_live(state), "{state}");
        }
    }

    #[test]
    fn a_shown_reason_leaves_recovery_guidance_unred_and_claim_warnings_red() {
        let said = |text: &str| Said {
            text: text.into(),
            bad: true,
            check: true,
        };
        for text in [reset_state::EARLIER_RESULTS, reset_state::NEEDS_READ] {
            assert!(!claim_line_red(&said(text), true), "{text}");
            assert!(claim_line_red(&said(text), false), "{text}");
        }
        for text in [
            STILL_UNCONFIRMED_LINE,
            reset_state::TOKENS_OUTSTANDING,
            reset_state::UNANSWERED_SEND,
            reset_state::ACCOUNT_CHANGED_UNAVAILABLE,
        ] {
            assert!(claim_line_red(&said(text), true), "{text}");
        }
        let calm = Said {
            text: "Reset confirmed.".into(),
            bad: false,
            check: false,
        };
        assert!(!claim_line_red(&calm, true) && !claim_line_red(&calm, false));
    }

    #[test]
    fn last_reported_heads_use_each_grants_own_sample() {
        let grant = |key: &str, sampled_at_ms: Option<f64>, sampled: &str| ReadingRow {
            key: key.into(),
            state: "ready".into(),
            left: 1,
            count: 1,
            sampled_at_ms,
            sampled: sampled.into(),
            ..Default::default()
        };
        let older = "Dec 2, 11:53 AM, 2h ago";
        let newer = "Dec 2, 1:52 PM, 1m ago";
        let same = rows_from_reading(
            &[
                grant("a", Some(1.0e12), older),
                grant("b", Some(1.0e12), older),
            ],
            0.,
        );
        assert_eq!(
            last_reported_head(&same),
            "Last reported Dec 2, 11:53 AM, 2h ago"
        );
        assert!(!samples_differ(&same));
        let apart = rows_from_reading(
            &[
                grant("a", Some(1.0e12), older),
                grant("b", Some(1.0e12 + 7.2e6), newer),
                grant("c", None, ""),
            ],
            0.,
        );
        assert_eq!(last_reported_head(&apart), REPORTED_APART);
        let words: Vec<_> = apart.iter().map(row_reported_words).collect();
        assert!(words.contains(&format!("Reported {older}")), "{words:?}");
        assert!(words.contains(&format!("Reported {newer}")), "{words:?}");
        assert!(
            words.contains(&"Reported, time unknown".to_string()),
            "{words:?}"
        );
        let unknown = rows_from_reading(&[grant("a", None, ""), grant("b", None, "")], 0.);
        assert_eq!(last_reported_head(&unknown), "Last reported, time unknown");
        assert_eq!(last_reported_words(None), "Last reported, time unknown");
    }

    #[test]
    fn a_later_expiry_leaves_the_recorded_count_as_it_was_reported() {
        let sampled = 1.0e12;
        let hour = 3.6e6;
        let grant = |key: &str, expires_at_ms: f64| ReadingRow {
            key: key.into(),
            state: "ready".into(),
            left: 1,
            count: 1,
            expires_at_ms: Some(expires_at_ms),
            sampled_at_ms: Some(sampled),
            sampled: "Dec 2, 11:53 AM, 2h ago".into(),
            ..Default::default()
        };
        let rows = rows_from_reading(
            &[
                grant("soon", sampled + hour),
                grant("later", sampled + 30. * 24. * hour),
            ],
            sampled + 2. * hour,
        );
        assert_eq!(
            rows.iter().map(|r| r.phase).collect::<Vec<_>>(),
            [Phase::Ready, Phase::Expired]
        );
        assert_eq!(
            last_reported_summary(&rows, ""),
            "2 rate-limit resets left when last reported."
        );
        let expired_before = rows_from_reading(&[grant("gone", sampled - hour)], sampled + hour);
        assert_eq!(
            last_reported_summary(&expired_before, ""),
            "No rate-limit resets left when last reported."
        );
    }

    #[test]
    fn a_retained_reading_names_available_and_saved_resets_together() {
        let retained = |key: &str, state: &str, left: u64| ReadingRow {
            key: key.into(),
            state: state.into(),
            left,
            count: left,
            sampled_at_ms: Some(1.0e12),
            sampled: "Dec 2, 11:53 AM, 2h ago".into(),
            ..Default::default()
        };
        let rows = rows_from_reading(
            &[
                retained("available", "ready", 1),
                retained("saved", "saved", 2),
                retained("used", "used", 0),
            ],
            1.0e12 + 7.2e6,
        );
        assert_eq!(
            last_reported_summary(&rows, ""),
            "1 rate-limit reset available and 2 saved, not usable yet, when last reported."
        );
        let both = rows_from_reading(
            &[
                retained("available", "ready", 2),
                retained("saved", "saved", 1),
            ],
            1.0e12,
        );
        assert_eq!(
            last_reported_summary(&both, ""),
            "2 rate-limit resets available and 1 saved, not usable yet, when last reported."
        );
    }

    #[test]
    fn last_reported_summaries_count_without_calling_anything_ready() {
        let row = |phase, left| Row {
            key: format!("{phase:?}"),
            grant_key: None,
            phase,
            refills: String::new(),
            note: String::new(),
            unknown: false,
            left,
            count: left.max(1),
            expires_at_ms: None,
            claimable: false,
            recorded: phase,
            sampled_at_ms: None,
            sampled: String::new(),
        };
        assert_eq!(
            last_reported_summary(&[row(Phase::Ready, 2), row(Phase::Used, 0)], ""),
            "2 rate-limit resets left when last reported."
        );
        assert_eq!(
            last_reported_summary(&[row(Phase::Ready, 1)], "zai-local"),
            "1 reset pack left when last reported."
        );
        assert_eq!(
            last_reported_summary(&[row(Phase::NotYet, 1)], ""),
            "1 rate-limit reset saved, not usable yet, when last reported."
        );
        assert_eq!(
            last_reported_summary(&[row(Phase::Used, 0)], "zai-local"),
            "No reset packs left when last reported."
        );
        assert_eq!(row_word(Phase::Ready, false), "Ready");
        assert_eq!(row_word(Phase::Ready, true), "Last reported");
        assert_eq!(row_word(Phase::Used, true), "Used");
    }

    #[test]
    fn an_unread_claude_inventory_says_why_once() {
        for reason in ["reset-inventory-unavailable", "", "fixture-unknown"] {
            let load = Load::Ready(Inventory {
                status: "unavailable".into(),
                reason: reason.into(),
                ..Default::default()
            });
            let (text, bad) = inventory_read_note(&load, "claude").unwrap();
            assert!(bad);
            assert_eq!(
                text,
                format!("{INVENTORY_UNREAD} Resets can't be used from here."),
                "{reason}"
            );
            assert!(!text.to_lowercase().contains("usage"), "{text}");
        }
    }

    #[test]
    fn empty_unavailable_inventory_explains_the_claude_rate_limit() {
        let load = Load::Ready(Inventory {
            status: "unavailable".into(),
            reason: "rate-limited".into(),
            ..Default::default()
        });
        let (text, bad) = inventory_read_note(&load, "claude").unwrap();
        assert!(bad);
        assert!(text.contains("Claude is limiting reset requests"));
        assert!(!text.contains("Mac-only"));
        assert!(!text.contains("No resets"));
        // Resets go through the Claude Desktop profile and fall back to the account's Claude Code login on
        // Windows, so "signed-out" means neither works and the note names both.
        let signed_out = why_not("signed-out", "claude");
        assert!(
            signed_out
                .starts_with("Resets need a working Claude sign-in for this account on Windows"),
            "{signed_out}"
        );
        assert!(
            signed_out.contains("Claude Desktop is signed out"),
            "{signed_out}"
        );
        assert!(
            signed_out.contains("no working Claude Code login"),
            "{signed_out}"
        );
        assert!(signed_out.contains("use Open on Windows"), "{signed_out}");
        assert!(
            inventory_read_note(
                &Load::Ready(Inventory {
                    status: "ok".into(),
                    ..Default::default()
                }),
                "claude"
            )
            .is_none()
        );
    }
}

/// The dialog: asking prepare, then the confirmation (or its end), then sending.
#[derive(Clone, Debug, PartialEq)]
pub enum Dialog {
    Closed,
    Opening {
        grant_key: String,
    },
    Open {
        grant_key: String,
        prepared: Prepared,
        deadline_ms: f64,
        ready: u128,
    },
    Sending {
        grant_key: String,
        prepared: Prepared,
        ready: u128,
    },
}

/// One "Open it again" click starts exactly one read (cl-token-fence L4). The click closes the
/// expired dialog and calls `open`; a second click in the same JS task (`b.click(); b.click()`,
/// which a person cannot make because the button is gone on the next render) would otherwise run
/// a second `open`. While the first is `Opening` the second is ignored; no state is cleared here,
/// so the read already in flight keeps its guard.
pub fn reopen_expired(dialog: RwSignal<Dialog>, open: impl FnOnce()) {
    if matches!(dialog.get_untracked(), Dialog::Opening { .. }) {
        return;
    }
    dialog.set(Dialog::Closed);
    open();
}

#[derive(Clone, Copy)]
pub struct ResetCtx {
    pub account: RwSignal<String>,
    pub provider: RwSignal<String>,
    pub load: RwSignal<Load>,
    pub dialog: RwSignal<Dialog>,
    /// The shown account's current text: `AccountState::current`, a pure function of its admitted snapshot, its local
    /// action and its unanswered sends (plus a view notice).
    pub said: RwSignal<Option<Said>>,
    /// The shown account's lock, projected from server evidence and unanswered sends.
    pub unresolved: RwSignal<Unresolved>,
    pub token_until: RwSignal<Option<f64>>,
    /// The live Check again tickets, one per identity: `(identity, check id)`. Busy means the
    /// shown account's own ticket is live, never another account's, and a check on one account
    /// never drops another account's ticket.
    pub checking: RwSignal<Vec<(String, u64)>>,
    /// The last good inventory per account, with when its read started (a reopen within a minute reuses it).
    cache: StoredValue<Vec<(String, f64, Inventory)>>,
    /// Canonical account state survives navigation and saved-profile reassignment.
    states: StoredValue<Vec<(String, AccountState)>>,
    aliases: StoredValue<Vec<(String, String, u64)>>,
    read_epoch: StoredValue<u64>,
    action_id: StoredValue<u64>,
    check_id: StoredValue<u64>,
    notice: RwSignal<Option<Said>>,
    older: RwSignal<Vec<String>>,
    histories: StoredValue<Vec<(String, Vec<HistoryEvent>)>>,
}

const ACCOUNT_CHANGED: &str = "The account for this saved profile changed. Reset claims now shows the new account. Earlier claim results stay with the previous account.";

impl ResetCtx {
    pub fn new() -> Self {
        Self {
            account: RwSignal::new(String::new()),
            provider: RwSignal::new(String::new()),
            load: RwSignal::new(Load::Idle),
            dialog: RwSignal::new(Dialog::Closed),
            said: RwSignal::new(None),
            unresolved: RwSignal::new(Unresolved::default()),
            token_until: RwSignal::new(None),
            checking: RwSignal::new(vec![]),
            cache: StoredValue::new(vec![]),
            states: StoredValue::new(vec![]),
            aliases: StoredValue::new(vec![]),
            read_epoch: StoredValue::new(0),
            action_id: StoredValue::new(0),
            check_id: StoredValue::new(0),
            notice: RwSignal::new(None),
            older: RwSignal::new(vec![]),
            histories: StoredValue::new(vec![]),
        }
    }
    pub fn dialog_open(&self) -> bool {
        self.dialog
            .try_with_untracked(|d| *d != Dialog::Closed)
            .unwrap_or(false)
    }
    /// Whether `open` may start a fresh inventory read. A retained confirmation
    /// key still blocks spending (`Unresolved::blocks`); only an already-open
    /// dialog skips the read. The fresh lock after that read is the authority.
    pub fn may_read_for_open(&self) -> bool {
        !self.dialog_open()
    }
    /// Sign-out or frame disposal cleans up the owner and disposes these signals,
    /// but a `spawn_local` completion outlives it. A late answer is dropped:
    /// nothing may read or write a disposed value.
    /// Reads `account` rather than `states` so liveness stays true while `states` is write-locked.
    fn owner_alive(&self) -> bool {
        self.account.try_with_untracked(|_| ()).is_some()
    }
    pub fn show(&self, account: &str, provider: &str, fetch: bool) {
        if self.account.get_untracked() == account {
            return;
        }
        self.account.set(account.into());
        self.provider.set(provider.into());
        self.dialog.set(Dialog::Closed);
        self.notice.set(None);
        self.load.set(Load::Idle);
        self.project();
        if fetch && !account.is_empty() {
            self.refresh();
        }
    }
    fn lock_key(&self, account: &str) -> String {
        self.aliases
            .try_with_value(|a| {
                a.iter()
                    .find(|(route, _, _)| route == account)
                    .map(|(_, key, _)| key.clone())
            })
            .flatten()
            .unwrap_or_else(|| account.into())
    }
    /// Binding order is global, while attempt state stays with its immutable canonical account.
    fn bind_alias(&self, account: &str, canonical: &str, revision: u64) -> bool {
        let old = self
            .aliases
            .with_value(|a| a.iter().find(|(route, _, _)| route == account).cloned());
        if let Some((_, key, at)) = &old
            && (revision < *at || (revision == *at && key != canonical))
        {
            return false;
        }
        if old.is_none() && account != canonical {
            let mut previous = self.state_of(account);
            self.update_state(canonical, |s| s.inherit_sends(&mut previous));
            self.states
                .update_value(|s| s.retain(|(key, _)| key != account));
        }
        let changed = old.as_ref().is_some_and(|(_, key, _)| key != canonical);
        self.aliases.update_value(|a| {
            a.retain(|(route, _, _)| route != account);
            a.push((account.into(), canonical.into(), revision));
        });
        if changed {
            self.cache
                .update_value(|c| c.retain(|(route, _, _)| route != account));
            if self.account.get_untracked() == account {
                self.dialog.set(Dialog::Closed);
                self.notice.set(Some(Said {
                    text: ACCOUNT_CHANGED.into(),
                    bad: false,
                    check: false,
                }));
            }
        }
        self.project();
        true
    }
    fn state_of(&self, account: &str) -> AccountState {
        let key = self.lock_key(account);
        self.states
            .try_with_value(|s| s.iter().find(|(a, _)| *a == key).map(|(_, s)| s.clone()))
            .flatten()
            .unwrap_or_default()
    }
    fn lock_of(&self, account: &str) -> Unresolved {
        self.state_of(account).lock()
    }
    fn said_of(&self, account: &str) -> Option<Said> {
        self.state_of(account)
            .current(&self.provider.get_untracked())
    }
    fn update_state<R: Default>(
        &self,
        account: &str,
        change: impl FnOnce(&mut AccountState) -> R,
    ) -> R {
        if !self.owner_alive() {
            // Disposed owner: skip `change` completely so nothing runs, stores or projects.
            return R::default();
        }
        let key = self.lock_key(account);
        let mut state = self.state_of(&key);
        let out = change(&mut state);
        let _ = self.states.try_update_value(|s| {
            s.retain(|(a, _)| *a != key);
            s.push((key, state));
        });
        self.project();
        out
    }
    /// Both projections come from the same state; a callback cannot save a separate current result.
    fn project(&self) {
        let Some(account) = self.account.try_get_untracked() else {
            return;
        };
        let state = self.state_of(&account);
        let _ = self.unresolved.try_set(state.lock());
        let _ = self.token_until.try_set(state.token_deadline());
        let current = self.said_of(&account);
        let notice = self.notice.try_get_untracked().flatten();
        let said = match (notice, current) {
            (Some(mut n), Some(c)) => {
                n.text = format!("{} {}", n.text, c.text);
                n.bad |= c.bad;
                n.check |= c.check;
                Some(n)
            }
            (n, c) => n.or(c),
        };
        let _ = self.said.try_set(said);
        let _ = self.older.try_set(state.older_receipts());
    }
    fn merge_history(&self, canonical: &str, events: &[HistoryEvent]) {
        self.histories.update_value(|histories| {
            if !histories.iter().any(|(key, _)| key == canonical) {
                histories.push((canonical.into(), vec![]));
            }
            let entries = &mut histories
                .iter_mut()
                .find(|(key, _)| key == canonical)
                .unwrap()
                .1;
            for event in events {
                if !entries.contains(event) {
                    entries.push(event.clone());
                }
            }
            entries.sort_by_key(|e| e.sequence.parse::<u64>().unwrap_or(0));
        });
    }
    /// Whether this account can show claim evidence. A claim can only be sent to Claude and Codex; the Z.ai packs
    /// inventory carries claim evidence only when it read some. A balances-only account (Qwen's plan, Cursor credits,
    /// an app session) has nothing to recover, so it gets no "needs a current read" sentence and no Check again that
    /// could never clear it (AAC-FOLLOWUPS resets-Sol-7-L10).
    fn shows_claim_evidence(&self) -> bool {
        match self.provider.get().as_str() {
            "claude" | "codex" => true,
            "zai" => self
                .load
                .with(|load| matches!(load, Load::Ready(inv) if inv.evidence.is_some())),
            _ => false,
        }
    }
    fn history_of(&self, account: &str) -> Vec<HistoryEvent> {
        let canonical = self.lock_key(account);
        self.histories
            .try_with_value(|histories| {
                histories
                    .iter()
                    .find(|(key, _)| key == &canonical)
                    .map(|(_, events)| events.clone())
                    .unwrap_or_default()
            })
            .unwrap_or_default()
    }
    #[cfg(test)]
    fn take(&self, account: &str, inv: Inventory, started_ms: f64) {
        self.take_at(account, inv, started_ms, self.read_epoch.get_value());
    }
    fn take_at(&self, account: &str, mut inv: Inventory, started_ms: f64, epoch: u64) {
        let (Some(canonical), Some(binding), Some(evidence)) = (
            &inv.canonical_account_key,
            &inv.binding_revision,
            &inv.evidence,
        ) else {
            self.update_state(account, |s| s.unknown(started_ms));
            if self.account.get_untracked() == account {
                self.load.set(Load::Ready(inv));
            }
            return;
        };
        let Ok(binding) = binding.parse::<u64>() else {
            self.update_state(account, |s| s.unknown(started_ms));
            return;
        };
        if evidence.canonical_account_key != *canonical {
            self.update_state(account, |s| s.unknown(started_ms));
            return;
        }
        self.merge_history(canonical, &inv.history);
        let current = epoch == self.read_epoch.get_value();
        let accepted = self.update_state(canonical, |s| {
            let unproved = s.needs_refresh();
            let readable = inv.status == "ok";
            let accepted = s.observe(evidence, readable.then_some(started_ms));
            if accepted && !readable {
                s.unavailable(inv.reason == "account-changed-usage-unavailable");
            } else if accepted && current {
                s.refreshed();
            } else if !current && unproved {
                s.invalidate();
            }
            accepted
        });
        if !accepted || !self.bind_alias(account, canonical, binding) {
            return;
        }
        inv.history = self.histories.with_value(|h| {
            h.iter()
                .find(|(key, _)| key == canonical)
                .map(|(_, e)| e.clone())
                .unwrap_or_default()
        });
        self.cache.update_value(|c| {
            c.retain(|(a, _, _)| a != account);
            c.push((account.into(), started_ms, inv.clone()));
        });
        if self.account.get_untracked() == account {
            self.load.set(Load::Ready(inv));
        }
    }
    /// Hints invalidate cached views and confirmation permission before starting recovery.
    fn invalidate(&self) {
        self.read_epoch.update_value(|epoch| *epoch += 1);
        self.cache.set_value(vec![]);
        self.states.update_value(|states| {
            for (_, state) in states {
                state.invalidate();
            }
        });
        let account = self.account.get_untracked();
        self.update_state(&account, |s| s.invalidate());
    }
    async fn read_current(&self, account: &str) -> bool {
        // A hint or a later response can overtake this read. Retry reads until the
        // current generation has proof; no claim/prepare is retried here.
        loop {
            let epoch = self.read_epoch.get_value();
            let started = js_sys::Date::now();
            let got = load(account).await;
            if self.account.try_get_untracked().is_none() {
                return false;
            }
            if let Answer::Ok(inv) = got {
                let readable = inv.status == "ok"
                    && inv.evidence.as_ref().is_some_and(|e| {
                        e.valid()
                            && inv.canonical_account_key.as_ref() == Some(&e.canonical_account_key)
                    })
                    && inv
                        .binding_revision
                        .as_ref()
                        .is_some_and(|r| r.parse::<u64>().is_ok());
                self.take_at(account, inv, started, epoch);
                if readable
                    && epoch == self.read_epoch.get_value()
                    && !self.state_of(account).needs_refresh()
                {
                    return true;
                }
                if !readable || self.account.get_untracked() != account {
                    return false;
                }
                continue;
            }
            self.update_state(account, |s| s.invalidate());
            if self.account.try_get_untracked().as_deref() == Some(account) {
                let text = match got {
                    Answer::Refused(r) if r.code == "browser-session-required" => {
                        "Resets can be used only from a signed-in dashboard session.".into()
                    }
                    Answer::Failed(text) => text,
                    _ => "AAC couldn't read which resets it can use right now.".into(),
                };
                self.load.set(Load::Failed(text));
            }
            return false;
        }
    }
    pub fn refresh(&self) {
        let me = *self;
        let account = self.account.get_untracked();
        if account.is_empty() {
            return;
        }
        if !matches!(self.load.get_untracked(), Load::Ready(_)) {
            self.load.set(Load::Loading);
        }
        spawn_local(async move {
            me.read_current(&account).await;
        });
    }
    pub fn watch_changes(&self) {
        let me = *self;
        let subscription = crate::hints::subscribe(crate::hints::RESETS, move || {
            if me.account.try_get_untracked().is_some() {
                me.invalidate();
                me.refresh();
            }
        });
        crate::owned::on_owner_cleanup(move || drop(subscription));
    }
    fn action_not_sent(&self, identity: &str, action: u64, text: String) {
        self.update_state(identity, |s| s.action_not_sent(action, text));
    }
    /// A claim or check answer for the canonical account it names. `send` is the claim's own action id: its receipt
    /// records provenance even when a newer snapshot is already admitted (see `reset_state`).
    fn receive(&self, identity: &str, result: &ClaimResult, send: Option<u64>) -> bool {
        if !self.owner_alive() {
            return false;
        }
        if result
            .evidence
            .as_ref()
            .is_none_or(|e| e.canonical_account_key != identity)
        {
            return false;
        }
        self.update_state(identity, |s| s.receipt(result, None, send))
    }
    /// This is the sole claim completion path, including refusals without a server attempt.
    fn claim_answer(
        &self,
        identity: &str,
        send: u64,
        answer: Answer<ClaimResult>,
        received_ms: f64,
    ) {
        if !self.owner_alive() {
            return;
        }
        match answer {
            Answer::Ok(result) => {
                self.receive(identity, &result, Some(send));
            }
            Answer::Refused(r) => {
                self.refused(identity, &r, Some(send), received_ms);
            }
            Answer::Failed(text) => {
                self.update_state(identity, |s| s.action_unanswered(send, Some(text)));
            }
            Answer::Lost => {
                self.update_state(identity, |s| s.action_unanswered(send, None));
            }
        }
    }
    fn refused(
        &self,
        identity: &str,
        refusal: &Refusal,
        send: Option<u64>,
        received_ms: f64,
    ) -> bool {
        if !self.owner_alive() {
            return false;
        }
        let ordered = refusal
            .evidence
            .as_ref()
            .filter(|e| e.canonical_account_key == identity);
        if let Some(evidence) = ordered {
            return self.update_state(identity, |s| {
                let accepted = s.observe(evidence, None);
                if accepted
                    && refusal.sent == Some(false)
                    && let Some(id) = send
                {
                    s.not_sent(id);
                }
                if let Some(id) = send {
                    s.action_refused(id, refusal);
                }
                accepted
            });
        } else if send.is_some() || refusal.reason.as_deref() == Some("check-again-required") {
            self.update_state(identity, |s| {
                if refusal.sent == Some(false)
                    && let Some(id) = send
                {
                    s.not_sent(id);
                }
                s.unknown(received_ms);
                if let Some(id) = send {
                    s.action_refused(id, refusal);
                }
            });
        }
        true
    }
    pub fn open(&self, grant_key: String, ready: u128) {
        if !self.may_read_for_open() {
            return;
        }
        let me = *self;
        let account = self.account.get_untracked();
        let identity = self.lock_key(&account);
        self.notice.set(None);
        self.project();
        let action = self.begin_action(&identity);
        self.invalidate();
        self.dialog.set(Dialog::Opening {
            grant_key: grant_key.clone(),
        });
        let sent_at = js_sys::Date::now();
        spawn_local(async move {
            let fresh = me.read_current(&account).await;
            if me.account.try_get_untracked().as_deref() != Some(account.as_str()) {
                return;
            }
            if !me.state_of(&identity).is_current_action(action) {
                return;
            }
            if !fresh || me.lock_key(&account) != identity || me.lock_of(&identity).blocks() {
                me.action_not_sent(&identity, action, "Not used: AAC could not confirm that this account is ready. Nothing was sent; check again.".into());
                me.dialog.set(Dialog::Closed);
                return;
            }
            let got = prepare(&account, &grant_key).await;
            if me.account.try_get_untracked().is_none() {
                return;
            }
            let accepted = if let Answer::Ok(p) = &got {
                p.evidence.as_ref().is_some_and(|e| {
                    e.canonical_account_key == identity
                        && (me.update_state(&identity, |s| s.observe(e, None))
                            || me.lock_of(&identity).owns_confirmation(&p.confirmation_key))
                })
            } else {
                false
            };
            let stale_refusal = if let Answer::Refused(r) = &got {
                !me.refused(&identity, r, Some(action), js_sys::Date::now())
            } else {
                false
            };
            if accepted {
                crate::hints::publish();
            }
            let still = me.account.try_get_untracked().as_deref() == Some(account.as_str())
                && me.lock_key(&account) == identity
                && me.state_of(&identity).is_current_action(action)
                && me.dialog.try_with_untracked(
                    |d| matches!(d,Dialog::Opening{grant_key:k} if *k==grant_key),
                ) == Some(true);
            if !still {
                return;
            }
            match got {
                Answer::Ok(prepared)
                    if accepted
                        && me
                            .lock_of(&identity)
                            .owns_confirmation(&prepared.confirmation_key)
                        && !prepared.confirmation_token.is_empty()
                        && !prepared.account.label.is_empty() =>
                {
                    let deadline_ms =
                        confirm_deadline(sent_at, prepared.expires_at_ms, js_sys::Date::now());
                    me.dialog.set(Dialog::Open {
                        grant_key,
                        prepared,
                        deadline_ms,
                        ready,
                    });
                }
                other => {
                    me.dialog.set(Dialog::Closed);
                    let obsolete = match &other {
                        Answer::Ok(p) => {
                            p.evidence.is_some()
                                && (!accepted
                                    || !me.lock_of(&identity).can_confirm(&p.confirmation_key))
                        }
                        Answer::Refused(r) => {
                            stale_refusal
                                || (r.evidence.is_some()
                                    && r.reason.as_deref() == Some("check-again-required"))
                        }
                        _ => false,
                    };
                    if obsolete {
                        me.project();
                        me.refresh();
                        return;
                    }
                    let text = match other {
                        Answer::Refused(_) => None,
                        Answer::Failed(text) => Some(format!("Not used: {text} Nothing was sent.")),
                        _ => Some(
                            "Not used: the server's answer could not be read. Nothing was sent."
                                .into(),
                        ),
                    };
                    if let Some(text) = text {
                        me.action_not_sent(&identity, action, text);
                    }
                    me.refresh();
                }
            }
        });
    }
    pub fn close(&self) {
        if self
            .dialog
            .with_untracked(|d| matches!(d, Dialog::Sending { .. }))
        {
            return;
        }
        self.dialog.set(Dialog::Closed);
    }
    fn begin_action(&self, identity: &str) -> u64 {
        let id = self.action_id.get_value() + 1;
        self.action_id.set_value(id);
        self.update_state(identity, |s| s.begin_action(id));
        id
    }
    fn begin_send(&self, identity: &str, sent_at: f64) -> u64 {
        let id = self.begin_action(identity);
        self.update_state(identity, |s| s.begin_send(id, sent_at + CONFIRM_LIFE_MS));
        id
    }
    pub fn confirm(&self) {
        let Dialog::Open {
            grant_key,
            prepared,
            deadline_ms,
            ready,
        } = self.dialog.get_untracked()
        else {
            return;
        };
        if js_sys::Date::now() >= deadline_ms
            || !self
                .unresolved
                .with_untracked(|lock| lock.can_confirm(&prepared.confirmation_key))
        {
            return;
        }
        let me = *self;
        let account = self.account.get_untracked();
        let identity = self.lock_key(&account);
        self.notice.set(None);
        self.dialog.set(Dialog::Sending {
            grant_key: grant_key.clone(),
            prepared: prepared.clone(),
            ready,
        });
        self.cache
            .update_value(|c| c.retain(|(a, _, _)| *a != account));
        // This obligation exists before transport starts, including across aliases and navigation.
        let id = self.begin_send(&identity, js_sys::Date::now());
        crate::hints::publish();
        spawn_local(async move {
            let got = claim(&account, &grant_key, &prepared.confirmation_token).await;
            crate::hints::publish();
            me.claim_answer(&identity, id, got, js_sys::Date::now());
            if me.account.try_get_untracked().as_deref() != Some(account.as_str())
                || me.lock_key(&account) != identity
                || !me.state_of(&identity).is_current_action(id)
            {
                return;
            }
            me.dialog.set(Dialog::Closed);
            me.refresh();
        });
    }
    /// Start a check for `identity`: store its monotonic ticket before the read spawns, replacing
    /// only this identity's entry so another account's live ticket is left alone.
    fn begin_check(&self, identity: &str) -> u64 {
        let id = self.check_id.get_value() + 1;
        self.check_id.set_value(id);
        let _ = self.checking.try_update(|tickets| {
            tickets.retain(|(who, _)| who != identity);
            tickets.push((identity.into(), id));
        });
        id
    }
    /// Retire this check's ticket on every completion path, before any navigation early-return.
    /// Only this identity's still-current ticket goes: a stale answer must not clear a newer check,
    /// and a disposed owner is never touched.
    fn retire_check(&self, identity: &str, id: u64) {
        let _ = self.checking.try_update(|tickets| {
            tickets.retain(|(who, n)| !(who == identity && *n == id));
        });
    }
    /// The live ticket when it names the shown account's identity; `None` for every other account.
    pub fn check_ticket(&self) -> Option<(String, u64)> {
        let identity = self.lock_key(&self.account.get_untracked());
        self.checking
            .try_get_untracked()
            .and_then(|tickets| tickets.into_iter().find(|(who, _)| *who == identity))
    }
    /// Reactive busy read for the button and the pending line: this account's own ticket is live.
    pub fn check_busy(&self) -> bool {
        let identity = self.lock_key(&self.account.get());
        self.checking.get().iter().any(|(who, _)| *who == identity)
    }
    pub fn check_again(&self) {
        let account = self.account.get_untracked();
        let identity = self.lock_key(&account);
        if self.check_ticket().is_some() {
            return;
        }
        let Some(attempt) = self.unresolved.with_untracked(|u| u.key.clone()) else {
            self.refresh();
            return;
        };
        let me = *self;
        let id = self.begin_check(&identity);
        spawn_local(async move {
            match check(&account, &attempt).await {
                Answer::Ok(result) if result.attempt_key == attempt => {
                    me.receive(&identity, &result, None);
                }
                Answer::Refused(r) => {
                    me.refused(&identity, &r, None, js_sys::Date::now());
                }
                _ => {}
            }
            // Every completion path retires this request's own ticket, even when navigation
            // moved the page on: the busy state belongs to the request, not the page.
            me.retire_check(&identity, id);
            if me.account.try_get_untracked().as_deref() != Some(account.as_str())
                || me.lock_key(&account) != identity
            {
                return;
            }
            me.refresh();
        });
    }
}

impl Default for ResetCtx {
    fn default() -> Self {
        Self::new()
    }
}

pub const STILL_UNCONFIRMED_LINE: &str = "A reset claim on this account is still unconfirmed. AAC won't use another until it confirms this one.";

pub fn claim_line_red(said: &Said, reason_covers_it: bool) -> bool {
    let recovery_guidance = matches!(said.text.as_str(), EARLIER_RESULTS | NEEDS_READ);
    said.bad && !(reason_covers_it && recovery_guidance)
}

pub fn claim_line(said: Option<Said>, lock: &Unresolved) -> Option<Said> {
    said.or_else(|| {
        (lock.blocks() && lock.has_claim_evidence()).then(|| Said {
            text: STILL_UNCONFIRMED_LINE.into(),
            bad: true,
            check: true,
        })
    })
}

// ---- the views ----------------------------------------------------------------------------------------------------

/// The "Resets and balances" fact group.
#[component]
pub fn ResetsGroup(
    rc: ResetCtx,
    mode: String,
    reading_rows: Vec<ReadingRow>,
    reading_live: bool,
    balances: Vec<aac_api::home::AmountView>,
) -> impl IntoView {
    let mode_c = mode.clone();
    let mode_r = mode.clone();
    let no_reading_rows = reading_rows.is_empty();
    let rows = Memo::new(move |_| {
        let now = js_sys::Date::now();
        let provider = rc.provider.get();
        rc.load
            .with(|load| rows_for_load(load, &provider, &mode_r, &reading_rows, now, reading_live))
    });
    let has_rows = move || rows.with(|(rows, _)| !rows.is_empty());
    let mode_s = StoredValue::new(mode.clone());
    let zai_external = move || {
        mode_s.get_value() == "zai"
            && rc
                .load
                .with(|load| matches!(load, Load::Ready(i) if i.reason == "provider-read-only"))
    };
    let summary_v = move || {
        let mode = mode_s.get_value();
        let (lead, rest) = rows.with(|(r, last_reported)| {
            if mode != "zai" || zai_external() {
                if *last_reported {
                    return (
                        last_reported_summary(r, &mode),
                        last_reported_rest(r, &mode),
                    );
                }
                return summary(r, &mode, &day);
            }
            if r.is_empty()
                && !rc
                    .load
                    .with(|l| matches!(l, Load::Ready(i) if i.status == "ok"))
            {
                return ("Z.ai reset packs.".into(), String::new());
            }
            if *last_reported {
                return (last_reported_summary(r, "zai-local"), String::new());
            }
            summary(r, "zai-local", &day)
        });
        view! { <p class="fg-sum"><b>{lead}</b>{(!rest.is_empty()).then(|| format!(" {rest}"))}</p> }
    };
    let head = move || {
        rows.with(|(r, last_reported)| {
            if *last_reported {
                return (!r.is_empty()).then(|| {
                    view! { <span class="end tnum">{last_reported_head(r)}</span> }.into_any()
                });
            }
            head_end(r).map(|(ready, tail)| {
                view! { <span class="end"><b>{ready}</b>{tail}</span> }.into_any()
            })
        })
    };
    // Why there are no buttons, when the rows came from the reading.
    let why = move || {
        let mode = mode_s.get_value();
        let provider = rc.provider.get();
        if mode == "zai" {
            if zai_external() {
                return None;
            }
            return rc.load.with(|l| match l {
                Load::Loading | Load::Idle => {
                    Some(("Checking for Z.ai reset packs…".into(), false))
                }
                Load::Ready(i) if i.status == "ok" => None,
                _ => Some(("Z.ai reset pack inventory is unavailable.".into(), true)),
            });
        }
        if mode == "claim" {
            return rc.load.with(|l| inventory_read_note(l, &provider));
        }
        None
    };
    let pending_line = move || {
        if !rc.shows_claim_evidence() {
            return None;
        }
        let pending = rc.unresolved.with(Unresolved::blocks);
        let said = rc.unresolved.with(|lock| claim_line(rc.said.get(), lock));
        let reason_covers_it = why().is_some_and(|(_, bad)| bad) && rc.token_until.get().is_none();
        said.map(|s| {
            let show_check = s.check || pending;
            let red = claim_line_red(&s, reason_covers_it);
            view! {
                <div class="fg-line fg-said" class:w-crit=red role="status" data-probe="reset-result">
                    <span>{s.text.clone()}{move || rc.token_until.get().map(|until| format!(" Unconsumed claim tokens expire by {}. Check again then.", when(until)))}</span>
                    {show_check.then(|| view! {
                        <button type="button" class="btn sm" data-probe="resets-check"
                            disabled=move || rc.check_busy()
                            on:click=move |e: web_sys::MouseEvent| { e.stop_propagation(); rc.check_again(); }>
                            {move || if rc.check_busy() { "Checking\u{2026}" } else { "Check again" }}
                        </button>
                    })}
                </div>
            }
        })
    };
    let ready_total = Memo::new(move |_| rows.with(|(r, _)| counts(r).ready));
    let n_bal = balances.len();
    // An account with balances but no resets of any kind (Cursor credits, say) gets a plain balances group.
    let resets = !mode.is_empty() || !no_reading_rows;
    let title = if resets {
        "Resets and balances"
    } else {
        "Balances, packs and credits"
    };
    view! {
        <section class="fg" data-probe="resets">
            <div class="fg-cap"><h3 class="cap">{title}</h3>{resets.then_some(head)}</div>
            {resets.then_some(summary_v)}
            {move || (mode_c != "qwen" && has_rows()).then(|| view! {
                <table class="ft resets-table">
                    <thead><tr><th class="cap">"State"</th><th class="cap">"Refills"</th><th class="cap r">"Expires"</th></tr></thead>
                    <tbody>
                        {move || {
                            let (rows, last_reported) = rows.get();
                            let apart = last_reported && samples_differ(&rows);
                            rows.into_iter().map(|row| {
                                let reported = apart.then(|| row_reported_words(&row));
                                view! {
                                    <ResetRow rc=rc row=row ready_total=ready_total last_reported=last_reported reported=reported/>
                                }
                            }).collect_view()
                        }}
                    </tbody>
                </table>
            })}
            {move || why().map(|(text, bad)| view! { <p class="fg-line" class:w-crit=bad>{text}</p> })}
            {pending_line}
            {move || zai_external().then(|| view! {
                <p class="fg-line"><a class="btn sm ghost" href="https://z.ai/manage-apikey/subscription" target="_blank" rel="noopener noreferrer">"Use in Z.ai \u{2197}"</a></p>
            })}
            {(n_bal > 0).then(|| view! {
                <dl class="fp num">
                    {balances.into_iter().map(|a| view! {
                        <dt>{a.label.clone()}{(!a.sub.is_empty()).then(|| view! { <small>{a.sub.clone()}</small> })}</dt>
                        <dd class:w-crit=a.spent>{a.value.clone()}{(!a.unit.is_empty()).then(|| view! { " "<span>{a.unit.clone()}</span> })}</dd>
                    }).collect_view()}
                </dl>
            })}
        </section>
    }
}

#[component]
fn ResetRow(
    rc: ResetCtx,
    row: Row,
    ready_total: Memo<u128>,
    last_reported: bool,
    reported: Option<String>,
) -> impl IntoView {
    let spent = row.phase.spent();
    let now = js_sys::Date::now();
    let expires = row.expires_at_ms.map(when).filter(|s| !s.is_empty());
    let until = row
        .expires_at_ms
        .filter(|_| !spent)
        .map(|at| until_words(at - now))
        .filter(|s| !s.is_empty());
    let grant_key = row.grant_key.clone().filter(|_| row.claimable);
    let probe = format!(
        "reset-row:{}",
        if row.unknown {
            "unknown"
        } else {
            row.phase.word()
        }
    );
    let left = (row.left > 1).then(|| format!("{} left", row.left));
    view! {
        <tr class:spent=spent class:unknown=row.unknown data-probe=probe>
            <td class="w">{row_word(row.phase, last_reported)}{left.map(|t| view! { <small>{t}</small> })}</td>
            <td>{row.refills.clone()}{(!row.note.is_empty()).then(|| view! { <small>{row.note.clone()}</small> })}
                {reported.map(|words| view! { <small class="tnum" data-probe="reset-row-reported">{words}</small> })}</td>
            <td class="r nw">
                {match expires { Some(t) => view! { <span>{t}</span> }.into_any(), None => view! { <span class="q3">"No expiry given"</span> }.into_any() }}
                {until.map(|t| view! { <small>{t}</small> })}
                {grant_key.map(|gk| {
                    let gk2 = gk.clone();
                    view! {
                        <button type="button" class="btn sm ft-act" data-probe="reset-use"
                            disabled=move || rc.unresolved.with(|u| rc.dialog.with(|d| !use_enabled(true, u, d)))
                            on:click=move |e: web_sys::MouseEvent| { e.stop_propagation(); rc.open(gk.clone(), ready_total.get_untracked()); }>
                            {move || if rc.dialog.with(|d| matches!(d, Dialog::Opening { grant_key } if *grant_key == gk2)) { "Opening\u{2026}" } else { "Use reset" }}
                        </button>
                    }
                })}
            </td>
        </tr>
    }
}

/// The confirmation, over the panel: the account as prepare read it, the exact grant, what it refills, its expiry,
/// the cost. Cancel and Escape close it; nothing is sent until Use this reset. It is a modal overlay of its own above
/// Details: the shared overlay owner portals it, traps Tab, takes the first focus, locks the page scroll, routes
/// Escape to the top overlay and returns focus when it closes or its page retires.
#[component]
pub fn ResetDialog(rc: ResetCtx) -> impl IntoView {
    let open = Memo::new(move |_| {
        rc.dialog
            .with(|d| matches!(d, Dialog::Open { .. } | Dialog::Sending { .. }))
    });
    let close = Callback::new(move |_| rc.close());
    view! {
        <Show when=move || open.get()>
            <OverlayPortal on_close=close>
                <ResetConfirm rc=rc/>
            </OverlayPortal>
        </Show>
    }
}

#[component]
fn ResetConfirm(rc: ResetCtx) -> impl IntoView {
    let now = RwSignal::new(js_sys::Date::now());
    let tick = wasm_bindgen::closure::Closure::<dyn Fn()>::new(move || {
        let _ = now.try_set(js_sys::Date::now());
    });
    let timer = window()
        .set_interval_with_callback_and_timeout_and_arguments_0(
            wasm_bindgen::JsCast::unchecked_ref(tick.as_ref()),
            500,
        )
        .ok();
    tick.forget();
    on_cleanup(move || {
        if let Some(id) = timer {
            window().clear_interval_with_handle(id);
        }
    });
    move || {
        let (grant_key, prepared, deadline, ready, sending) = match rc.dialog.get() {
            Dialog::Open {
                grant_key,
                prepared,
                deadline_ms,
                ready,
            } => (grant_key, prepared, deadline_ms, ready, false),
            Dialog::Sending {
                grant_key,
                prepared,
                ready,
            } => (grant_key, prepared, f64::MAX, ready, true),
            _ => return None,
        };
        let g = prepared.grant.clone();
        let name = if g.label.is_empty() {
            kind_name(&g.kind).to_string()
        } else {
            g.label.clone()
        };
        let expires = g.expires_at_ms.map(|at| {
            let rel = until_words(at - js_sys::Date::now());
            if rel.is_empty() {
                when(at)
            } else {
                format!("{}, {rel}", when(at))
            }
        });
        let have = ready.max(u128::from(g.resets_left)).max(1);
        let cost = format!(
            "You have {}; this spends one and can't be undone.",
            plural(have, "reset", "resets")
        );
        // A Codex credit can be used at any usage: say what is used now and that OpenAI picks what refills.
        let banked = g.kind == "banked";
        let zai = rc.provider.get() == "zai";
        let used = (banked || zai).then(|| used_now(&prepared.usage)).flatten();
        let expired = move || !sending && now.get() >= deadline;
        let reopen_at = reopen_deadline(prepared.expires_at_ms, deadline, js_sys::Date::now());
        let reopen = grant_key.clone();
        let confirmation_key = prepared.confirmation_key.clone();
        Some(view! {
            <div class="ascrim reset-scrim" on:click=move |_| rc.close()>
                <div class="adialog reset-dialog" role="dialog" aria-modal="true" aria-labelledby="rdialog-title" data-probe="reset-dialog"
                    on:click=|ev| ev.stop_propagation()>
                    <h2 id="rdialog-title">{format!("Use one {name}?")}</h2>
                    <dl class="fp top">
                        <dt>"Account"</dt><dd data-probe="reset-dialog-account">{prepared.account.label.clone()}</dd>
                        <dt>"Reset"</dt><dd>{name.clone()}</dd>
                        <dt>"Refills"</dt><dd>{g.refills_text.clone()}</dd>
                        {used.map(|used| view! { <dt>"Used now"</dt><dd data-probe="reset-dialog-usage">{used}</dd> })}
                        <dt>"Expires"</dt><dd>{expires.unwrap_or_else(|| "No expiry given".into())}</dd>
                    </dl>
                    {banked.then(|| view! { <p class="a-warn" data-probe="reset-dialog-openai">{OPENAI_CHOOSES}</p> })}
                    <p class="a-warn">{cost}</p>
                    {move || if sending {
                        view! { <p class="a-status" role="status">"Using the reset and reading the account again\u{2026}"</p> }.into_any()
                    } else if expired() {
                        view! { <p class="a-status w-crit" role="status" data-probe="reset-dialog-expired">"This confirmation expired, open it again."</p> }.into_any()
                    } else {
                        view! { <p class="a-exp tnum">{move || format!("This confirmation is good for {}.", countdown(deadline - now.get()))}</p> }.into_any()
                    }}
                    <div class="a-btns">
                        <button class="btn" aria-disabled=sending.to_string() data-probe="reset-dialog-cancel"
                            on:click=move |_| rc.close()>"Cancel"</button>
                        {move || if expired() {
                            let k = reopen.clone();
                            let wait = reopen_at - now.get();
                            if wait > 0.0 {
                                let secs = (wait / 1000.0).ceil() as i64;
                                view! {
                                    <button class="btn primary" disabled=true aria-disabled="true" data-probe="reset-dialog-reopen">
                                        {format!("Open it again (available in {secs} s)")}
                                    </button>
                                }.into_any()
                            } else {
                                view! {
                                    <button class="btn primary" data-probe="reset-dialog-reopen"
                                        on:click=move |_| { reopen_expired(rc.dialog, { let k = k.clone(); let rc = rc; move || rc.open(k.clone(), ready) }); }>"Open it again"</button>
                                }.into_any()
                            }
                        } else {
                            let confirmation_key = confirmation_key.clone();
                            view! {
                                <button class="btn primary" disabled=move || sending || !rc.unresolved.with(|lock| lock.can_confirm(&confirmation_key)) aria-disabled=sending.to_string() data-probe="reset-dialog-use"
                                    on:click=move |_| { if !sending { crate::ui::reconcile_overlay_focus(|| rc.confirm()); } }>"Use this reset"</button>
                            }.into_any()
                        }}
                    </div>
                </div>
            </div>
        })
    }
}

/// The "Reset claims" fact group: every claim on this account, newest first, kept forever.
#[component]
pub fn ResetHistory(rc: ResetCtx) -> impl IntoView {
    let all = RwSignal::new(false);
    let rows = Memo::new(move |_| {
        let account = rc.account.get();
        rc.load.track();
        history_rows(&rc.history_of(&account))
    });
    move || {
        if !rc.shows_claim_evidence() {
            return None;
        }
        let list = rows.get();
        let older = rc.older.get();
        if list.is_empty() && older.is_empty() {
            return None;
        }
        let n = list.len();
        let awaiting_history = list.is_empty() && !older.is_empty();
        let last = list.first().cloned();
        let shown: Vec<HistoryRow> = if all.get() {
            list
        } else {
            list.into_iter().take(6).collect()
        };
        Some(view! {
            <section class="fg" data-probe="reset-history">
                <div class="fg-cap"><h3 class="cap">"Reset claims"</h3><span class="end"><b>{n}</b>{if n == 1 { " claim" } else { " claims" }}</span></div>
                {last.map(|last| view! { <p class="fg-sum">{history_summary(&last,when)}</p> })}
                {awaiting_history.then(|| view! { <p class="fg-line">"Earlier claim receipts are available. Check again to load their dated history."</p> })}
                <table class="ft">
                    <thead><tr><th class="cap">"When"</th><th class="cap">"Reset"</th><th class="cap r">"Result"</th></tr></thead>
                    <tbody>
                        {shown.into_iter().map(|h| view! {
                            <tr><td class="nw">{when(h.at_ms)}</td><td>{h.kind.clone()}</td><td class="r">{h.result}</td></tr>
                        }).collect_view()}
                    </tbody>
                </table>
                {(n > 6).then(|| view! {
                    <p class="fg-line">
                        {move || (!all.get()).then(|| format!("and {} more", n - 6))}
                        <button type="button" class="btn sm ghost" on:click=move |e: web_sys::MouseEvent| { e.stop_propagation(); all.update(|v| *v = !*v); }>
                            {move || if all.get() { "Show fewer" } else { "Show" }}
                        </button>
                    </p>
                })}
            </section>
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: f64 = 1_700_000_000_000.0;
    const DAY: f64 = 86_400_000.0;

    fn fake_day(ms: f64) -> String {
        format!("day+{}", ((ms - NOW) / DAY).round() as i64)
    }

    fn inv(json: &str) -> Inventory {
        serde_json::from_str(json).unwrap()
    }

    fn grant(
        kind: &str,
        left: u32,
        days: Option<f64>,
        claimable: bool,
        reason: Option<&str>,
    ) -> serde_json::Value {
        serde_json::json!({
            "grantKey": format!("{kind}{left}{}", days.unwrap_or(-1.0)), "kind": kind, "label": kind_name(kind),
            "refillsText": "Refills your weekly allowance.", "providerWords": null, "resetsLeft": left,
            "expiresAtMs": days.map(|d| NOW + d * DAY), "claimable": claimable, "claimBlockedReason": reason
        })
    }

    fn inventory(grants: Vec<serde_json::Value>) -> Inventory {
        inv(
            &serde_json::json!({"status":"ok","grants":grants,"history":[],"pendingAttempt":null})
                .to_string(),
        )
    }

    #[test]
    fn reading_rows_show_large_counts_and_exact_totals() {
        let answer = r#"[
            {"key":"first","state":"ready","left":5000000000,"count":5000000000},
            {"key":"second","state":"ready","left":2,"count":2}
        ]"#;
        let reading: Vec<ReadingRow> = serde_json::from_str(answer).expect("reading rows");
        let rows = rows_from_reading(&reading, NOW);
        assert_eq!(rows[0].left, 5_000_000_000);
        assert_eq!(counts(&rows).ready, 5_000_000_002);
        assert_eq!(head_end(&rows), Some((5_000_000_002, " ready".into())));
        assert_eq!(
            summary(&rows, "claim", &fake_day).0,
            "5000000002 rate-limit resets ready."
        );
    }

    #[test]
    fn claimable_rows_need_a_key_a_known_kind_and_the_server_saying_so() {
        let i = inventory(vec![
            grant("weekly", 1, Some(29.0), true, None),
            grant(
                "weekly",
                1,
                Some(34.0),
                false,
                Some("credential-host-unavailable"),
            ),
            grant("fable", 0, Some(-3.0), false, Some("grant-unavailable")),
            grant("session", 1, Some(2.0), false, Some("grant-unavailable")),
        ]);
        let rows = rows_from_inventory(&i, "claude", NOW);
        let claimable: Vec<bool> = rows.iter().map(|r| r.claimable).collect();
        assert_eq!(claimable, vec![true, false, false, false]);
        // the blocked ready grant says why, in words, not the code
        assert_eq!(rows[1].phase, Phase::Ready);
        assert!(
            rows[1]
                .note
                .contains("verified Claude sign-in is unavailable right now"),
            "{}",
            rows[1].note
        );
        // a provider-unusable grant is "Not yet", the used one sinks to the bottom
        assert_eq!(rows[2].phase, Phase::NotYet);
        assert_eq!(rows[3].phase, Phase::Used);
        assert!(rows[3].phase.spent());
        // a grant the server says is claimable is still refused here once it has expired
        let late = inventory(vec![grant("weekly", 1, Some(-0.5), true, None)]);
        let r = rows_from_inventory(&late, "claude", NOW);
        assert_eq!((r[0].phase, r[0].claimable), (Phase::Expired, false));
        // and a row with no key can never be used
        let mut nokey = inventory(vec![grant("weekly", 1, Some(3.0), true, None)]);
        nokey.grants[0].grant_key.clear();
        assert!(!rows_from_inventory(&nokey, "claude", NOW)[0].claimable);
    }

    #[test]
    fn unknown_kinds_show_the_providers_words_and_cannot_be_used() {
        let mut g = grant("unknown", 1, Some(5.0), true, Some("unknown-grant-kind"));
        g["label"] = "Other reset".into();
        g["providerWords"] = "seven_day_opus".into();
        let mut unnamed = grant("unknown", 2, None, false, Some("unknown-grant-kind"));
        unnamed["grantKey"] = "x".into();
        let rows = rows_from_inventory(
            &inventory(vec![g, unnamed, grant("weekly", 1, Some(9.0), true, None)]),
            "claude",
            NOW,
        );
        assert_eq!(rows[0].refills, "Weekly limit");
        assert!(rows[1].unknown && rows[2].unknown);
        assert_eq!(rows[1].refills, "\u{201c}seven_day_opus\u{201d}");
        assert_eq!(rows[2].refills, "A reset of another kind");
        for r in &rows[1..] {
            assert!(!r.claimable);
            assert_eq!(
                r.note,
                "AAC doesn't know what this refills yet; it can't be used from here."
            );
        }
        // never added to a known kind's count
        let c = counts(&rows);
        assert_eq!((c.ready, c.unknown), (1, 3));
        let (lead, rest) = summary(&rows, "claim", &fake_day);
        assert_eq!(lead, "1 rate-limit reset ready.");
        assert_eq!(
            rest,
            "It expires day+9. 3 more are of a kind AAC doesn't know yet, so it can't use them."
        );
    }

    #[test]
    fn state_words_are_plain() {
        assert_eq!(Phase::Ready.word(), "Ready");
        assert_eq!(Phase::NotYet.word(), "Not yet");
        assert_eq!(Phase::Used.word(), "Used");
        assert_eq!(Phase::Expired.word(), "Expired");
        let reading = vec![
            ReadingRow {
                key: "a".into(),
                refills: "Weekly, Fable included usage".into(),
                state: "ready".into(),
                left: 1,
                count: 1,
                expires_at_ms: Some(NOW + 29.0 * DAY),
                ..Default::default()
            },
            ReadingRow {
                key: "b".into(),
                refills: "".into(),
                state: "saved".into(),
                left: 1,
                count: 1,
                expires_at_ms: None,
                ..Default::default()
            },
            ReadingRow {
                key: "c".into(),
                refills: "Fable included usage".into(),
                state: "used".into(),
                left: 0,
                count: 1,
                expires_at_ms: Some(NOW + 100.0 * DAY),
                ..Default::default()
            },
            ReadingRow {
                key: "d".into(),
                refills: "Weekly".into(),
                state: "ready".into(),
                left: 1,
                count: 1,
                expires_at_ms: Some(NOW - 1.0),
                ..Default::default()
            },
        ];
        let rows = rows_from_reading(&reading, NOW);
        let words: Vec<&str> = rows.iter().map(|r| r.phase.word()).collect();
        assert_eq!(words, vec!["Ready", "Not yet", "Used", "Expired"]);
        assert_eq!(rows[1].refills, "Not reported");
        assert!(rows.iter().all(|r| !r.claimable && r.grant_key.is_none()));
    }

    #[test]
    fn the_summary_sentence_answers_first() {
        let two = rows_from_inventory(
            &inventory(vec![
                grant("weekly", 1, Some(34.0), true, None),
                grant("weekly", 1, Some(29.0), true, None),
                grant("fable", 0, Some(100.0), false, None),
            ]),
            "claude",
            NOW,
        );
        assert_eq!(
            summary(&two, "claim", &fake_day),
            (
                "2 rate-limit resets ready.".into(),
                "The first expires day+29.".into()
            )
        );
        assert_eq!(head_end(&two), Some((2, " ready, 1 used".into())));
        // soonest first, used last
        assert_eq!(two[0].expires_at_ms, Some(NOW + 29.0 * DAY));
        assert!(two[2].phase.spent());

        let none_left = rows_from_inventory(
            &inventory(vec![grant("weekly", 0, None, false, None)]),
            "claude",
            NOW,
        );
        assert_eq!(
            summary(&none_left, "claim", &fake_day).0,
            "No rate-limit resets left."
        );
        assert_eq!(
            summary(&[], "claim", &fake_day).0,
            "No rate-limit resets listed."
        );
        let saved = rows_from_inventory(
            &inventory(vec![grant(
                "session",
                1,
                None,
                false,
                Some("grant-unavailable"),
            )]),
            "claude",
            NOW,
        );
        assert_eq!(
            summary(&saved, "claim", &fake_day),
            (
                "1 rate-limit reset saved, not usable yet.".into(),
                String::new()
            )
        );
        assert_eq!(
            summary(&[], "qwen", &fake_day),
            (
                "No resets on this plan.".into(),
                "Qwen's only top-up is a Credit Pack, bought in the Qwen console.".into()
            )
        );
        let cards = rows_from_reading(
            &[ReadingRow {
                key: "z".into(),
                refills: "5-hour quota".into(),
                state: "ready".into(),
                left: 3,
                count: 3,
                expires_at_ms: Some(NOW + 2.0 * DAY),
                ..Default::default()
            }],
            NOW,
        );
        assert_eq!(
            summary(&cards, "zai", &fake_day),
            ("3 reset cards ready.".into(), "The first expires day+2. Use them in Z.ai; AAC lists them but can't use them from here.".into())
        );
    }

    #[test]
    fn a_redeeming_credit_has_its_own_state_and_is_never_saved_or_ready() {
        // Only APIs that exist on the base too, so this case is red there by its words and states, not by a compile
        // error: base says "1 ... saved, not usable yet" (or counts it ready) for a credit OpenAI is redeeming.
        let both = rows_from_inventory(
            &inventory(vec![
                grant("banked", 1, Some(2.0), true, None),
                grant("banked", 1, Some(3.0), false, Some("redeeming")),
            ]),
            "codex",
            NOW,
        );
        assert_eq!(
            both.iter().map(|r| r.phase.word()).collect::<Vec<_>>(),
            vec!["Ready", "In progress"]
        );
        assert_eq!(both[1].note, "OpenAI is using this reset now.");
        assert!(!both[1].claimable);
        assert_eq!(
            both[1].left, 1,
            "the credit keeps its count while redeeming"
        );
        assert_eq!(
            summary(&both, "claim", &fake_day),
            (
                "1 rate-limit reset ready.".into(),
                "It expires day+2. OpenAI is using this reset now.".into()
            )
        );
        assert_eq!(head_end(&both), Some((1, " ready, 1 in progress".into())));
        // Alone, the group answers with what OpenAI is doing, never a saved total.
        let alone = rows_from_inventory(
            &inventory(vec![grant(
                "banked",
                1,
                Some(3.0),
                false,
                Some("redeeming"),
            )]),
            "codex",
            NOW,
        );
        assert_eq!(
            summary(&alone, "claim", &fake_day),
            ("OpenAI is using this reset now.".into(), String::new())
        );
        assert_eq!(head_end(&alone), Some((0, " ready, 1 in progress".into())));
        // A Claude grant that is merely not usable yet keeps the generic saved wording.
        let claude = rows_from_inventory(
            &inventory(vec![grant(
                "session",
                1,
                None,
                false,
                Some("grant-unavailable"),
            )]),
            "claude",
            NOW,
        );
        assert_eq!(claude[0].phase.word(), "Not yet");
        assert_eq!(
            summary(&claude, "claim", &fake_day).0,
            "1 rate-limit reset saved, not usable yet."
        );
    }

    #[test]
    fn results_say_what_the_verification_read_saw() {
        let ok: ClaimResult = serde_json::from_str(
            r#"{"attemptKey":"a","outcome":"claimed","verification":"confirmed","providerSuccess":true,"windows":[{"id":"seven_day","usedPercent":0.4}]}"#,
        )
        .unwrap();
        assert_eq!(
            result_said(&ok, "claude").text,
            "Reset applied and confirmed."
        );
        let unconfirmed = ClaimResult {
            outcome: "claimed-unconfirmed".into(),
            provider_success: true,
            ..Default::default()
        };
        let s = result_said(&unconfirmed, "claude");
        assert_eq!(
            s.text,
            "Reset was applied, but AAC could not confirm the new limits. Check again."
        );
        assert!(s.check && s.bad);
        let lost = ClaimResult {
            outcome: "claimed-unconfirmed".into(),
            ..Default::default()
        };
        assert!(result_said(&lost, "codex").check);
        let nothing = ClaimResult {
            outcome: "nothing-to-reset".into(),
            ..Default::default()
        };
        assert!(
            result_said(&nothing, "codex")
                .text
                .starts_with("Nothing to reset right now")
        );
        let used = ClaimResult {
            outcome: "already-used".into(),
            ..Default::default()
        };
        assert_eq!(
            result_said(&used, "claude").text,
            "That reset was already used."
        );
        assert!(!result_said(&used, "claude").check);
    }

    #[test]
    fn a_not_sent_receipt_names_its_proven_reason() {
        // claude-reset rows: a not-sent receipt with an allowlisted refusalReason says the
        // per-reason sentence instead of the generic one; without a reason it stays generic.
        let refused: ClaimResult = serde_json::from_str(
            r#"{"attemptKey":"a","outcome":"not-sent","refusalReason":"identity-unconfirmed"}"#,
        )
        .unwrap();
        let said = result_said(&refused, "claude");
        assert_eq!(
            said.text,
            "AAC couldn't confirm which account this is, so it won't use this reset. Nothing was spent."
        );
        assert!(said.bad && !said.check);
        let throttled: ClaimResult = serde_json::from_str(
            r#"{"attemptKey":"a","outcome":"not-sent","refusalReason":"rate-limited"}"#,
        )
        .unwrap();
        assert_eq!(
            result_said(&throttled, "claude").text,
            "Claude is limiting reset requests. Try again later. Nothing was spent."
        );
        let bare: ClaimResult =
            serde_json::from_str(r#"{"attemptKey":"a","outcome":"not-sent"}"#).unwrap();
        assert_eq!(
            result_said(&bare, "claude").text,
            "AAC did not send this reset. Nothing was spent."
        );
    }

    #[test]
    fn a_codex_credit_is_usable_at_any_usage_and_never_promises_a_refill() {
        // The server, not the page, decides claimability; a part-used Codex account's credit is a Use reset row.
        let mut g = grant("banked", 1, Some(18.0), true, None);
        g["refillsText"] = "Refills the eligible Codex usage windows.".into();
        let rows = rows_from_inventory(&inventory(vec![g]), "codex", NOW);
        assert!(rows[0].claimable);
        assert_eq!(rows[0].refills, "Codex limits OpenAI chooses");
        assert!(!rows[0].refills.contains("used up"));
        // The dead "nothing to refill" sentence is gone; a Codex account whose limits can't be read says that.
        let none = why_not("refill-windows-unconfirmed", "codex");
        assert!(
            !none.contains("used up") && !none.contains("nothing to refill"),
            "{none}"
        );
        assert!(none.contains("can't read"), "{none}");
        assert_eq!(
            why_not("refill-windows-unconfirmed", "claude"),
            "Use reset becomes available when Claude reports the usage AAC needs to verify this reset."
        );
    }

    #[test]
    fn empty_weekly_usage_explains_the_missing_button_and_the_no_send_refusal() {
        let why = "Overall weekly usage is at 0%. AAC needs weekly usage to verify this reset.";
        assert_eq!(why_not("no-weekly-usage", "claude"), why);
        let refusal = Refusal {
            reason: Some("no-weekly-usage".into()),
            sent: Some(false),
            ..Default::default()
        };
        let result = refusal_said(&refusal, "claude");
        assert_eq!(result.text, format!("Not used: {why} Nothing was sent."));
        assert!(!result.check);
    }

    #[test]
    fn a_confirmed_claude_reset_names_unobserved_limits() {
        let result: ClaimResult = serde_json::from_value(serde_json::json!({
            "outcome": "claimed",
            "unobservedWindows": ["seven_day_overage_included"]
        }))
        .unwrap();
        let said = result_said(&result, "claude");
        assert_eq!(
            said.text,
            "Reset confirmed from the limits AAC could check. No comparable reading for Fable included usage."
        );
        assert!(!said.bad && !said.check);
    }

    #[test]
    fn the_codex_confirmation_says_what_is_used_now() {
        let prepared: Prepared = serde_json::from_str(
            r#"{"account":{"label":"a"},"confirmationToken":"t","confirmationKey":"k","expiresAtMs":1,
                "grant":{"grantKey":"g","kind":"banked","resetsLeft":1,"claimable":true},
                "usage":[{"id":"five_hour","usedPercent":2},{"id":"seven_day","usedPercent":60}]}"#,
        )
        .unwrap();
        assert_eq!(
            used_now(&prepared.usage).as_deref(),
            Some("Weekly 60% used, 5-hour 2% used.")
        );
        // At 0% the line still reads plainly; positions without a known length keep their names.
        let zero = [
            Refilled {
                id: "primary".into(),
                used_percent: Some(0.0),
            },
            Refilled {
                id: "secondary".into(),
                used_percent: Some(50.0),
            },
        ];
        assert_eq!(
            used_now(&zero).as_deref(),
            Some("Primary limit 0% used, secondary limit 50% used.")
        );
        // Nothing read, an unknown id or a missing value says nothing rather than inventing a number.
        assert_eq!(used_now(&[]), None);
        assert_eq!(
            used_now(&[
                Refilled {
                    id: "seven_day_opus".into(),
                    used_percent: Some(9.0)
                },
                Refilled {
                    id: "five_hour".into(),
                    used_percent: None
                },
            ]),
            None
        );
        // A Codex spend AAC can't confirm yet names the credit, not the limits, and still offers Check again.
        let lagging = ClaimResult {
            outcome: "claimed-unconfirmed".into(),
            provider_success: true,
            ..Default::default()
        };
        let said = result_said(&lagging, "codex");
        assert_eq!(
            said.text,
            "Reset was applied, but AAC hasn't seen the credit spent yet. Check again."
        );
        assert!(said.check && said.bad);
        // An older server without the field still parses.
        let old: Prepared =
            serde_json::from_str(r#"{"grant":{"kind":"banked"},"usage":null}"#).unwrap();
        assert!(old.usage.is_empty());
        assert_eq!(
            OPENAI_CHOOSES,
            "OpenAI chooses which limits refill. If nothing refills, nothing is spent."
        );
    }

    #[test]
    fn a_sent_codex_claim_says_the_usage_it_was_sent_at() {
        // Usage moved while the dialog was open: the result names the numbers the claim was sent at.
        let sent = r#"[{"id":"five_hour","usedPercent":3},{"id":"seven_day","usedPercent":52}]"#;
        let result = |outcome: &str| -> ClaimResult {
            serde_json::from_str(&format!(
                r#"{{"attemptKey":"a","outcome":"{outcome}","providerSuccess":true,"sentUsage":{sent}}}"#
            ))
            .unwrap()
        };
        assert_eq!(
            result_said(&result("claimed"), "codex").text,
            "Reset applied and confirmed. When sent: Weekly 52% used, 5-hour 3% used."
        );
        assert_eq!(
            result_said(&result("nothing-to-reset"), "codex").text,
            "Nothing to reset right now. Nothing was spent. When sent: Weekly 52% used, 5-hour 3% used."
        );
        let unconfirmed = result_said(&result("claimed-unconfirmed"), "codex");
        assert!(
            unconfirmed
                .text
                .ends_with("Check again. When sent: Weekly 52% used, 5-hour 3% used.")
        );
        assert!(unconfirmed.check && unconfirmed.bad);
        // Outcomes that didn't act on usage, Claude, and results without the field keep their words.
        assert_eq!(
            result_said(&result("no-credit"), "codex").text,
            "That reset is no longer there. Nothing was spent."
        );
        assert_eq!(
            result_said(&result("claimed"), "claude").text,
            "Reset applied and confirmed."
        );
        let old: ClaimResult =
            serde_json::from_str(r#"{"attemptKey":"a","outcome":"claimed","sentUsage":null}"#)
                .unwrap();
        assert_eq!(
            result_said(&old, "codex").text,
            "Reset applied and confirmed."
        );
    }

    #[test]
    fn refusals_word_the_allowlisted_code_and_a_lost_write_blocks_another() {
        let r = |reason: Option<&str>, sent: bool| Refusal {
            code: "reset-state-unavailable".into(),
            reason: reason.map(Into::into),
            sent: Some(sent),
            ..Default::default()
        };
        assert_eq!(
            refusal_said(&r(Some("confirmation-invalid"), false), "claude").text,
            "Not used: this confirmation expired or was already used. Nothing was sent; open it again."
        );
        assert!(refusal_said(&r(Some("check-again-required"), false), "claude").check);
        assert!(refusal_said(&r(None, true), "claude").check);
        assert!(!refusal_said(&r(None, false), "claude").check);
        assert!(
            refusal_said(&r(Some("cooldown"), false), "codex")
                .text
                .ends_with("Nothing was sent.")
        );
        let device = Refusal {
            code: "browser-session-required".into(),
            ..Default::default()
        };
        assert!(
            refusal_said(&device, "claude")
                .text
                .contains("Paired apps can only view resets")
        );
    }

    #[test]
    fn the_confirmation_ends_no_later_than_the_server_says() {
        let sent = NOW;
        assert_eq!(confirm_deadline(sent, None, NOW), NOW + 110_000.0);
        // the server's own end, when its clock agrees, can only shorten it
        assert_eq!(
            confirm_deadline(sent, Some(NOW + 60_000.0), NOW),
            NOW + 50_000.0
        );
        assert_eq!(
            confirm_deadline(sent, Some(NOW + 500_000.0), NOW),
            NOW + 110_000.0
        );
        assert_eq!(countdown(65_100.0), "1:06");
        assert_eq!(countdown(-5.0), "0:00");
        assert_eq!(until_words(29.2 * DAY), "in 29 days");
        assert_eq!(until_words(5.5 * 3_600_000.0), "in 5 h");
        assert_eq!(until_words(30_000.0), "in 1 min");
        assert_eq!(until_words(-1.0), "");
    }

    #[test]
    fn open_it_again_waits_until_the_server_frees_the_token() {
        let sent = NOW;
        let expiry = NOW + 120_000.0;
        let deadline = confirm_deadline(sent, Some(expiry), NOW);
        let reopen = reopen_deadline(Some(expiry), deadline, NOW);
        // At the client deadline the button is disabled: the server still holds the token.
        assert!(
            deadline < reopen,
            "reopen offered at {deadline}, the server frees the token at {expiry}"
        );
        // It enables exactly at the token's expiry, never before.
        assert_eq!(reopen, expiry);
        // No server expiry: the client's full life past the confirm deadline.
        assert_eq!(
            reopen_deadline(None, deadline, NOW),
            deadline + CONFIRM_MARGIN_MS
        );
    }

    /// A balances-only account gets no claim recovery: the "needs a current account read" sentence and its Check
    /// again belong to the providers a claim can be sent to (Claude, Codex) and to Z.ai packs that read evidence.
    /// Qwen's plan, Cursor credits and an app session have no claim to recover, and the line they used to show could
    /// never be cleared by the Check again beside it.
    #[test]
    fn a_balances_only_account_shows_no_claim_recovery_and_a_claim_provider_does() {
        Owner::new().with(|| {
            let rc = ResetCtx::new();
            for (row, provider, shows) in [
                ("qwen:one", "qwen", false),
                ("cursor:one", "cursor", false),
                ("muse:one", "muse", false),
                ("zai:one", "zai", false),
                ("claude:one", "claude", true),
                ("codex:one", "codex", true),
            ] {
                rc.show(row, provider, false);
                assert_eq!(rc.shows_claim_evidence(), shows, "{provider}");
            }
        });
    }

    #[test]
    fn an_unread_inventory_without_claims_adds_no_usage_sentence() {
        Owner::new().with(|| {
            let rc = ResetCtx::new();
            rc.show("claude:one", "claude", false);
            let unread = inv(
                &r#"{"status":"unavailable","reason":"reset-inventory-unavailable","grants":[],
                "canonicalAccountKey":"KEY","bindingRevision":"1",
                "evidence":{"canonicalAccountKey":"KEY","revision":"1","latestAttempt":null,
                "pendingAttempts":[],"claimTokens":{"untilMs":null,"tokenKeys":[]}}}"#
                    .replace("KEY", &"7".repeat(64)),
            );
            rc.take("claude:one", unread, 1.);
            assert_eq!(rc.said.get_untracked(), None);
            let lock = rc.unresolved.get_untracked();
            assert!(lock.blocks());
            assert!(!lock.has_claim_evidence());
            assert_eq!(claim_line(rc.said.get_untracked(), &lock), None);
            let mut pending = lock.clone();
            pending.key = Some("attempt".into());
            assert_eq!(
                claim_line(None, &pending).map(|said| said.text),
                Some(STILL_UNCONFIRMED_LINE.to_string())
            );
            let (text, _) = rc
                .load
                .with_untracked(|l| inventory_read_note(l, "claude"))
                .unwrap();
            assert_eq!(text.matches("Resets can't be used from here.").count(), 1);
            assert!(!text.contains("Usage is unavailable"));
        });
    }

    #[test]
    fn an_unread_inventory_with_claim_history_has_one_red_reason() {
        Owner::new().with(|| {
            let rc = ResetCtx::new();
            rc.show("claude:one", "claude", false);
            let unread = inv(
                &r#"{"status":"unavailable","reason":"reset-inventory-unavailable","grants":[],
                "canonicalAccountKey":"KEY","bindingRevision":"1",
                "evidence":{"canonicalAccountKey":"KEY","revision":"2","latestAttempt":{
                "attemptKey":"ATTEMPT","attemptOrder":"1","pending":false,"providerSuccess":true,
                "outcome":"claimed","verification":"confirmed","windows":[]},
                "pendingAttempts":[],"claimTokens":{"untilMs":null,"tokenKeys":[]}}}"#
                    .replace("KEY", &"7".repeat(64))
                    .replace("ATTEMPT", &"9".repeat(64)),
            );
            rc.take("claude:one", unread, 1.);
            let lock = rc.unresolved.get_untracked();
            let said = claim_line(rc.said.get_untracked(), &lock).unwrap();
            assert_eq!(said.text, reset_state::EARLIER_RESULTS);
            assert!(said.check);
            let (reason, reason_red) = rc
                .load
                .with_untracked(|l| inventory_read_note(l, "claude"))
                .unwrap();
            assert!(reason_red);
            assert_eq!(reason.matches("Resets can't be used from here.").count(), 1);
            assert!(!claim_line_red(&said, reason_red));
        });
    }

    #[test]
    fn reopen_deadline_ignores_a_skewed_server_expiry() {
        // Server clock far ahead: confirm_deadline falls back to the client life, and reopen must
        // too, instead of staying disabled for the skewed 500 s.
        let skewed = NOW + 500_000.0;
        let deadline = confirm_deadline(NOW, Some(skewed), NOW);
        let reopen = reopen_deadline(Some(skewed), deadline, NOW);
        assert_eq!(reopen, deadline + CONFIRM_MARGIN_MS);
        assert!(reopen <= NOW + 120_000.0);
        // A server expiry earlier than the confirm deadline must never enable reopen before it.
        let early = NOW + 50_000.0;
        let deadline2 = confirm_deadline(NOW, Some(early), NOW);
        assert!(reopen_deadline(Some(early), deadline2, NOW) >= deadline2 + CONFIRM_MARGIN_MS);
        // Clocks agree: reopen waits for the server's own expiry.
        let expiry = NOW + 120_000.0;
        let deadline3 = confirm_deadline(NOW, Some(expiry), NOW);
        assert_eq!(reopen_deadline(Some(expiry), deadline3, NOW), expiry);
    }

    #[test]
    fn history_lists_each_claim_once_with_its_latest_result() {
        let events: Vec<HistoryEvent> = serde_json::from_str(
            r#"[
              {"atMs":1,"event":"prepare","outcome":"prepared","details":{"kind":"weekly"}},
              {"atMs":2,"event":"attempt","outcome":"claimed-unconfirmed","details":{"kind":"weekly","idempotencyHash":"h1"}},
              {"atMs":3,"event":"verification","outcome":"claimed-unconfirmed","details":{"kind":"weekly","idempotencyHash":"h1"}},
              {"atMs":9,"event":"verification","outcome":"claimed","details":{"kind":"weekly","idempotencyHash":"h1"}},
              {"atMs":20,"event":"attempt","outcome":"claimed-unconfirmed","details":{"kind":"banked","idempotencyHash":"h2"}}
            ]"#,
        )
        .unwrap();
        let rows = history_rows(&events);
        assert_eq!(rows.len(), 2);
        assert_eq!(
            (rows[0].kind.as_str(), rows[0].result),
            ("Banked reset", "Unconfirmed")
        );
        assert_eq!(
            (rows[1].kind.as_str(), rows[1].result, rows[1].at_ms),
            ("Weekly reset", "Used, confirmed", 2.0)
        );
    }

    #[test]
    fn nulls_and_missing_fields_read_safely() {
        let i = inv(
            r#"{"status":"unavailable","reason":null,"grants":null,"history":null,"pendingAttempt":null}"#,
        );
        assert!(i.grants.is_empty() && i.pending_attempt.is_none());
        let p: Prepared = serde_json::from_str(r#"{"account":{"label":"a@example.test"},"confirmationToken":"t","expiresAtMs":5,"grant":{"kind":"weekly"},"costText":"x"}"#).unwrap();
        assert_eq!(p.account.label, "a@example.test");
    }
}

#[cfg(test)]
#[path = "reset_order_tests.rs"]
mod order_tests;

#[cfg(test)]
#[path = "reset_action_tests.rs"]
mod action_tests;

#[cfg(test)]
#[path = "reset_receipt_tests.rs"]
mod receipt_tests;

#[cfg(test)]
#[path = "reset_projection_tests.rs"]
mod projection_tests;
