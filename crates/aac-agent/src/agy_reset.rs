//! Claiming one Antigravity banked quota reset through agy's own local CLI server.
//!
//! One claim is two servers, each in its own staged home: the first reads the list, checks the exact
//! entry and sends the one claim; it is stopped; a second one reads the list again as the proof. The
//! claim's own answer is never the proof, and no server is asked twice: a second call is answered
//! from its memory.
use crate::agy_banked::{BankedOutcome, exclusive, live, parse_summary};
use crate::agy_usage::{StagedAgyHome, validate_agy_binary};
use serde_json::{Value, json};
use std::{
    path::Path,
    time::{Duration, Instant},
};

/// The write the Antigravity screen itself sends to claim a banked reset.
pub const CLAIM_METHOD: &str = "ClaimBankedQuotaReset";
/// The agent verb that claims one reset.
pub const VERB: &str = "agy-banked-claim";
/// The quota method recorded for rows that came from this claim.
pub const METHOD: &str = "agy-banked-claim";
/// How long one whole claim may take, both servers included.
pub const CLAIM_BUDGET: Duration = Duration::from_secs(60);
const STAGE_BUDGET: Duration = Duration::from_secs(30);
const CALL_BUDGET: Duration = Duration::from_secs(15);

/// What one claim did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaimOutcome {
    /// The provider answered, and a fresh server found the exact entry one lower or gone.
    Sent {
        /// How many are left after the claim, zero when the entry is gone.
        left: u64,
    },
    /// The provider itself refused the write, so nothing was spent. Its own words are kept.
    Refused {
        /// The provider's own code word.
        code: String,
        /// The provider's own sentence, sanitised.
        words: String,
    },
    /// Our own guard refused before anything was sent.
    NotSent {
        /// The fixed word naming why.
        code: &'static str,
        /// The list's own reason for an entry that cannot be claimed.
        reason: Option<String>,
    },
    /// The claim was sent and no answer came back: it may have been spent, so it stays unconfirmed
    /// until a later fresh read settles it.
    Lost {
        /// The fixed word naming how the answer was lost.
        code: &'static str,
    },
    /// The claim was answered and the fresh read does not show the entry moved.
    Unconfirmed,
    /// Nothing was sent because the machine refused: staging, a taken slot, a server that never
    /// spoke.
    Failed {
        /// The fixed word naming why.
        code: &'static str,
    },
}

fn raw_entry<'a>(summary: &'a Value, reset_id: &str) -> Option<&'a Value> {
    let body = summary.get("response").unwrap_or(summary);
    let body = body.get("quotaSummary").unwrap_or(body);
    let rows = body
        .get("bankedResets")
        .or_else(|| body.get("banked_resets"))?
        .as_array()?;
    rows.iter().find(|row| {
        row.get("resetId")
            .or_else(|| row.get("reset_id"))
            .and_then(Value::as_str)
            == Some(reset_id)
    })
}

fn expires_at_ms(entry: &Value) -> Option<i64> {
    let text = entry
        .get("expireTime")
        .or_else(|| entry.get("expire_time"))
        .and_then(Value::as_str)?;
    chrono::DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|at| at.timestamp_millis())
}

fn left_of(summary: &Value, reset_id: &str) -> Option<u64> {
    let BankedOutcome::Ok { resets, .. } = parse_summary(summary, 0) else {
        return None;
    };
    resets
        .iter()
        .find(|row| row.get("resetId").and_then(Value::as_str) == Some(reset_id))
        .and_then(|row| row.get("remaining").and_then(Value::as_u64))
}

fn words(text: &str) -> String {
    aac_status::reset_inventory::provider_words(text).unwrap_or_else(|| "refused".to_owned())
}

fn staged(
    home: &Path,
    runtime_dir: Option<&Path>,
    token_bytes: &[u8],
) -> Result<StagedAgyHome, ClaimOutcome> {
    StagedAgyHome::create(home, runtime_dir, token_bytes)
        .map_err(|_| ClaimOutcome::Failed { code: "staging" })
}

/// Claim one banked reset by its exact id, proving it with a second server. `now_ms` decides whether
/// the entry the caller saw has expired in between.
#[allow(clippy::too_many_arguments)]
pub async fn claim_once_within(
    binary: &Path,
    home: &Path,
    runtime_dir: Option<&Path>,
    token_bytes: &[u8],
    reset_id: &str,
    request_id: &str,
    now_ms: i64,
    budget: Duration,
) -> ClaimOutcome {
    if reset_id.is_empty() || request_id.is_empty() {
        return ClaimOutcome::NotSent {
            code: "no-target",
            reason: None,
        };
    }
    if !validate_agy_binary(binary) {
        return ClaimOutcome::Failed {
            code: "unsafe-binary",
        };
    }
    let deadline = Instant::now() + budget;
    let slot = {
        let home = home.to_path_buf();
        let runtime_dir = runtime_dir.map(Path::to_path_buf);
        match tokio::task::spawn_blocking(move || exclusive(&home, runtime_dir.as_deref())).await {
            Ok(Ok(slot)) => slot,
            Ok(Err(BankedOutcome::Failed { code })) => return ClaimOutcome::Failed { code },
            Ok(Err(_)) => {
                return ClaimOutcome::Failed { code: "lock" };
            }
            Err(_) => {
                return ClaimOutcome::Failed { code: "lock" };
            }
        }
    };
    let first = match send_one(
        binary,
        home,
        runtime_dir,
        token_bytes,
        reset_id,
        request_id,
        now_ms,
        deadline,
    )
    .await
    {
        Ok(first) => first,
        Err(outcome) => return outcome,
    };
    let Some(before) = first else {
        return ClaimOutcome::Unconfirmed;
    };
    drop(slot);
    prove(
        binary,
        home,
        runtime_dir,
        token_bytes,
        reset_id,
        before,
        deadline,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn send_one(
    binary: &Path,
    home: &Path,
    runtime_dir: Option<&Path>,
    token_bytes: &[u8],
    reset_id: &str,
    request_id: &str,
    now_ms: i64,
    deadline: Instant,
) -> Result<Option<u64>, ClaimOutcome> {
    let home_staged = staged(home, runtime_dir, token_bytes)?;
    let left = deadline.saturating_duration_since(Instant::now());
    let live = match live(binary, &home_staged, left.min(STAGE_BUDGET)).await {
        Ok(live) => live,
        Err(BankedOutcome::Failed { code }) => return Err(ClaimOutcome::Failed { code }),
        Err(_) => {
            return Err(ClaimOutcome::Failed { code: "start" });
        }
    };
    let read = live.summary().await;
    let summary = match read {
        Ok(summary) => summary,
        Err(BankedOutcome::Failed { code }) => {
            live.stop();
            return Err(ClaimOutcome::Failed { code });
        }
        Err(_) => {
            live.stop();
            return Err(ClaimOutcome::Failed { code: "read" });
        }
    };
    let Some(entry) = raw_entry(&summary, reset_id) else {
        live.stop();
        return Err(ClaimOutcome::NotSent {
            code: "unknown-reset",
            reason: None,
        });
    };
    if expires_at_ms(entry).is_some_and(|at| at <= now_ms) {
        live.stop();
        return Err(ClaimOutcome::NotSent {
            code: "expired",
            reason: None,
        });
    }
    let claimable = entry
        .get("claimable")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !claimable {
        let reason = entry
            .get("ineligibleReason")
            .or_else(|| entry.get("ineligible_reason"))
            .and_then(Value::as_str)
            .and_then(|text| {
                let lowered = text.to_ascii_lowercase();
                if lowered.ends_with("usage_below_threshold") {
                    Some("usage-below-threshold".to_owned())
                } else if lowered.ends_with("plan_manager_only") {
                    Some("plan-manager-only".to_owned())
                } else {
                    aac_status::reset_inventory::provider_words(text)
                }
            });
        live.stop();
        return Err(ClaimOutcome::NotSent {
            code: "not-claimable",
            reason,
        });
    }
    let before = left_of(&summary, reset_id);
    let body = json!({"resetId": reset_id, "requestId": request_id});
    let answer = live.call(CLAIM_METHOD, &body, CALL_BUDGET).await;
    live.stop();
    match answer {
        Ok((status, value)) if (200..300).contains(&status) => {
            let _ = value;
            Ok(Some(before.unwrap_or(0)))
        }
        Ok((status, value)) if status == 400 || status == 404 => Err(ClaimOutcome::Refused {
            code: value
                .get("code")
                .and_then(Value::as_str)
                .map_or_else(|| "refused".to_owned(), str::to_owned),
            words: value
                .get("message")
                .and_then(Value::as_str)
                .map_or_else(|| "refused".to_owned(), words),
        }),
        Ok(_) => Err(ClaimOutcome::Failed { code: "status" }),
        Err(BankedOutcome::Failed { code }) => Err(ClaimOutcome::Lost { code }),
        Err(_) => Err(ClaimOutcome::Lost { code: "lost" }),
    }
}

#[allow(clippy::too_many_arguments)]
async fn prove(
    binary: &Path,
    home: &Path,
    runtime_dir: Option<&Path>,
    token_bytes: &[u8],
    reset_id: &str,
    before: u64,
    deadline: Instant,
) -> ClaimOutcome {
    let Ok(home_staged) = staged(home, runtime_dir, token_bytes) else {
        return ClaimOutcome::Unconfirmed;
    };
    let left = deadline.saturating_duration_since(Instant::now());
    let Ok(second) = (live(binary, &home_staged, left.min(STAGE_BUDGET))).await else {
        return ClaimOutcome::Unconfirmed;
    };
    let read = second.summary().await;
    second.stop();
    let Ok(summary) = read else {
        return ClaimOutcome::Unconfirmed;
    };
    match left_of(&summary, reset_id) {
        None => ClaimOutcome::Sent { left: 0 },
        Some(left) if left < before => ClaimOutcome::Sent { left },
        Some(_) => ClaimOutcome::Unconfirmed,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn summary(rows: Value) -> Value {
        json!({"response": {"bankedResets": rows}})
    }

    #[test]
    fn an_entry_is_found_by_its_exact_id_and_read_plainly() {
        let answer = summary(json!([
            {"resetId": "reset-one", "remainingCount": 2, "claimable": true,
             "expireTime": "2027-01-05T00:00:00Z"},
            {"resetId": "reset-two", "remainingCount": 1, "claimable": false,
             "ineligibleReason": "QUOTA_SUMMARY_BANKED_RESET_INELIGIBLE_REASON_USAGE_BELOW_THRESHOLD"}
        ]));
        assert_eq!(left_of(&answer, "reset-one"), Some(2));
        assert_eq!(left_of(&answer, "reset-two"), Some(1));
        assert_eq!(left_of(&answer, "reset-three"), None);
        assert!(expires_at_ms(raw_entry(&answer, "reset-one").unwrap()) > Some(1_798_300_000_000));
        assert!(raw_entry(&answer, "reset-two").is_some_and(|entry| {
            entry.get("claimable").and_then(Value::as_bool) == Some(false)
        }));
    }

    #[test]
    fn a_summary_without_the_entries_is_no_count_not_zero() {
        let answer = json!({"response": {}});
        assert_eq!(left_of(&answer, "reset-one"), None);
        assert!(raw_entry(&answer, "reset-one").is_none());
    }

    #[test]
    fn a_provider_sentence_keeps_only_its_own_words() {
        let said =
            words("invalid_argument: request failed (code 400): invented: reset is not claimable");
        assert!(!said.contains("invalid_argument"));
        assert!(!said.contains("code 400"));
        assert!(!said.is_empty());
    }

    #[test]
    fn the_method_and_the_verb_are_named_once() {
        assert_eq!(CLAIM_METHOD, "ClaimBankedQuotaReset");
        assert!(VERB.starts_with("agy-"));
    }

    #[test]
    fn a_claim_without_a_target_or_a_request_id_is_not_sent() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let outcome = runtime.block_on(claim_once_within(
            Path::new("/nonexistent/agy"),
            Path::new("/nonexistent/home"),
            None,
            b"{}",
            "",
            "request-one",
            0,
            CLAIM_BUDGET,
        ));
        assert_eq!(
            outcome,
            ClaimOutcome::NotSent {
                code: "no-target",
                reason: None
            }
        );
    }

    #[test]
    fn an_untrusted_binary_never_starts_a_server() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let outcome = runtime.block_on(claim_once_within(
            Path::new("/nonexistent/agy"),
            Path::new("/nonexistent/home"),
            None,
            b"{}",
            "reset-one",
            "request-one",
            0,
            CLAIM_BUDGET,
        ));
        assert_eq!(
            outcome,
            ClaimOutcome::Failed {
                code: "unsafe-binary"
            }
        );
    }
}
