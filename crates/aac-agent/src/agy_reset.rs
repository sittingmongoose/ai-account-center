//! Claiming one Antigravity banked quota reset through agy's own local CLI server.
//!
//! One request is one server and at most one claim: the server reads the list, the exact entry is
//! held against the one that was confirmed, the claim is sent, the server is stopped. What this
//! answers is only what happened to the request. Whether a reset was spent is decided by the
//! dashboard's ledger from the next read, which has a server of its own: a server answers a second
//! question from its memory.
use crate::agy_banked::{
    Asked, BankedOutcome, CallFailure, asked, live, now_ms, parse_summary, staged_alone,
};
use crate::agy_usage::validate_agy_binary;
use aac_core::{Cause, Failure};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// The write the Antigravity screen itself sends to claim a banked reset.
pub const CLAIM_METHOD: &str = "ClaimBankedQuotaReset";
/// The agent verb that sends one claim.
pub const VERB: &str = "agy-banked-claim";
const CALL_BUDGET: Duration = Duration::from_secs(10);
const REPLY_MARGIN: Duration = Duration::from_millis(1_500);

/// The entry that was confirmed, and the one request id of its claim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Confirmed {
    /// Google's own id of the entry.
    pub reset_id: String,
    /// How many were left when it was confirmed.
    pub left: u64,
    /// When it expires, as it was confirmed.
    pub expires_at_ms: Option<i64>,
    /// The id this claim carries, never used for another one.
    pub request_id: String,
}

/// What happened to one claim request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimOutcome {
    /// Google accepted it.
    Accepted,
    /// Google refused it and spent nothing.
    Refused(&'static str),
    /// It was never sent.
    NotSent(&'static str),
    /// It was sent and nobody can say what became of it.
    Unanswered,
}

/// The refusals after which nothing was spent. Every other word may hide a claim that arrived.
fn refusal(code: &str) -> Option<&'static str> {
    match code {
        "not_found" => Some("gone"),
        "invalid_argument" | "failed_precondition" | "permission_denied" => Some("refused"),
        "resource_exhausted" => Some("rate-limited"),
        "unauthenticated" => Some("signed-out"),
        _ => None,
    }
}

/// What the server's own answer to the claim says. A server that does not know the call answers a
/// 404 without a word of Google's in it, or `unimplemented`: it sent nothing on.
fn answered(status: u16, body: &[u8]) -> ClaimOutcome {
    let answer = serde_json::from_slice::<Value>(body).ok();
    let code = answer.as_ref().and_then(|answer| answer["code"].as_str());
    match (status, code) {
        (200..=299, None) if answer.as_ref().is_some_and(Value::is_object) => {
            ClaimOutcome::Accepted
        }
        (404, None) | (_, Some("unimplemented")) => ClaimOutcome::NotSent("unsupported"),
        (400..=499, Some(code)) => {
            refusal(code).map_or(ClaimOutcome::Unanswered, ClaimOutcome::Refused)
        }
        _ => ClaimOutcome::Unanswered,
    }
}

/// Why the confirmed entry may not be claimed from this fresh list, if it may not.
fn objection(list: &BankedOutcome, confirmed: &Confirmed) -> Option<&'static str> {
    let resets = match list {
        BankedOutcome::Ok { resets, .. } => resets,
        BankedOutcome::NoList { .. } => return Some("gone"),
        BankedOutcome::Failed { code } => return Some(code),
    };
    let Some(entry) = resets
        .iter()
        .find(|entry| entry["resetId"] == json!(confirmed.reset_id))
    else {
        return Some("gone");
    };
    if entry["remaining"].as_u64() != Some(confirmed.left)
        || entry["expiresAtMs"].as_i64() != confirmed.expires_at_ms
    {
        return Some("changed");
    }
    (entry["claimable"] != json!(true) || confirmed.left == 0).then_some("not-claimable")
}

/// Send one claim for exactly the confirmed entry, or say why it was not sent. `clock` is the
/// computer's wall clock: it also runs while the computer sleeps, so a claim that slept past its
/// budget between its last read and its send stays unsent.
pub async fn claim_once(
    asked: &Asked,
    confirmed: &Confirmed,
    budget: Duration,
    clock: impl Fn() -> i64,
) -> ClaimOutcome {
    let arrived = clock();
    let in_time = || {
        u128::try_from(clock().saturating_sub(arrived)).is_ok_and(|past| past <= budget.as_millis())
    };
    if !validate_agy_binary(&asked.binary) {
        return ClaimOutcome::NotSent("unsafe-binary");
    }
    let deadline = Instant::now() + budget;
    let not_sent = |failed: BankedOutcome| {
        ClaimOutcome::NotSent(match failed {
            BankedOutcome::Failed { code } => code,
            _ => "read",
        })
    };
    let (_slot, staged) = match staged_alone(
        &asked.home,
        asked.runtime_dir.as_deref(),
        &asked.token,
        deadline,
    )
    .await
    {
        Ok(taken) => taken,
        Err(failed) => return not_sent(failed),
    };
    let server = match live(&asked.binary, &staged, deadline).await {
        Ok(server) => server,
        Err(failed) => return not_sent(failed),
    };
    let list = match server.summary().await {
        Ok(summary) => parse_summary(&summary, now_ms()),
        Err(failed) => failed,
    };
    let outcome = match objection(&list, confirmed) {
        Some(code) => ClaimOutcome::NotSent(code),
        None if !in_time() => ClaimOutcome::NotSent("late"),
        None => {
            let body = json!({
                "resetId": confirmed.reset_id,
                "requestId": confirmed.request_id
            });
            match server.call(CLAIM_METHOD, &body, CALL_BUDGET).await {
                Ok((status, body)) => answered(status, &body),
                Err(CallFailure::NotHandedOver(code)) => ClaimOutcome::NotSent(code),
                Err(CallFailure::Unanswered(_)) => ClaimOutcome::Unanswered,
            }
        }
    };
    server.stop();
    outcome
}

fn confirmed(args: &Value) -> Option<Confirmed> {
    let word = |field: &str| {
        args[field]
            .as_str()
            .filter(|text| {
                (1..=256).contains(&text.len())
                    && text
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            })
            .map(str::to_owned)
    };
    Some(Confirmed {
        reset_id: word("resetId")?,
        left: args["left"].as_u64()?,
        expires_at_ms: match &args["expiresAtMs"] {
            Value::Null => None,
            at => Some(at.as_i64()?),
        },
        request_id: word("requestId")?,
    })
}

fn reply(outcome: ClaimOutcome) -> Value {
    match outcome {
        ClaimOutcome::Accepted => json!({"outcome": "accepted"}),
        ClaimOutcome::Refused(code) => json!({"outcome": "refused", "reason": code}),
        ClaimOutcome::NotSent(code) => json!({"outcome": "not-sent", "reason": code}),
        ClaimOutcome::Unanswered => json!({"outcome": "unanswered"}),
    }
}

/// Run one `agy-banked-claim` agent verb request. A refused request was never sent.
pub async fn run_verb(args: &Value, deadline_ms: u64) -> Result<Value, Failure> {
    let asked = match asked(args, &["resetId", "left", "expiresAtMs", "requestId"])? {
        Ok(asked) => asked,
        Err(code) => return Ok(reply(ClaimOutcome::NotSent(code))),
    };
    let confirmed =
        confirmed(args).ok_or_else(|| Failure::new(Cause::Refused, "no exact reset to claim"))?;
    let budget = Duration::from_millis(deadline_ms).saturating_sub(REPLY_MARGIN);
    Ok(reply(claim_once(&asked, &confirmed, budget, now_ms).await))
}
