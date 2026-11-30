mod support;
use aac_status::reset::*;
use serde_json::json;
use support::ReadFixtures;
const NOW: i64 = 1_000_000;
fn entropy(n: u8) -> String {
    format!("{n:064x}")
}
fn caller() -> String {
    format!("session:{}", entropy(20))
}
fn snapshot(provider: &str) -> Snapshot {
    Snapshot {
        read_ticket: None,
        identity: Identity {
            provider: provider.into(),
            account: "synthetic-account".into(),
            organization: "synthetic-org".into(),
            profile: "synthetic-profile".into(),
            host: "windows".into(),
        },
        observed_at_ms: NOW,
        grants: vec![
            Grant {
                id: Some("grant_a".into()),
                kind: if provider == "codex" { "banked" } else { "weekly" }.into(),
                clears: vec!["seven_day".into()],
                left: 2,
                expires_at_ms: None,
                usable: true,
                variant: None,
                words: None,
            },
            Grant {
                id: Some("grant_b".into()),
                kind: if provider == "codex" { "banked" } else { "weekly" }.into(),
                clears: vec!["seven_day".into()],
                left: 1,
                expires_at_ms: None,
                usable: true,
                variant: None,
                words: None,
            },
        ],
        windows: std::collections::BTreeMap::from([("seven_day".into(), 100.0)]),
        executor_ready: true,
        source_binding: "synthetic-binding".into(),
        weekly_reset_at_ms: None,
        account_label: "synthetic-principal".into(),
    }
}
fn inventory(s: &mut Store, snap: &Snapshot) -> String {
    static NONCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1000);
    let nonce = NONCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    s.read_inventory("route-account", snap, NOW, &format!("{nonce:064x}"))
        .unwrap()["grants"][1]["grantKey"]
        .as_str()
        .unwrap()
        .into()
}
fn prepare(s: &mut Store, k: &str, snap: &Snapshot) -> String {
    s.prepare("route-account", k, &caller(), snap, NOW, &entropy(2))
        .unwrap()["confirmationToken"]
        .as_str()
        .unwrap()
        .into()
}
fn open() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let s = Store::open(&dir.path().join("reset.sqlite")).unwrap();
    (dir, s)
}
fn begin(s: &mut Store, snap: &Snapshot) -> (String, String) {
    let k = inventory(s, snap);
    let t = prepare(s, &k, snap);
    let mut fresh = snap.clone();
    fresh.read_ticket = Some(s.captured_ticket("route-account").unwrap());
    s.begin("route-account", &k, &caller(), &t, &fresh, NOW, &entropy(3))
        .unwrap();
    (k, entropy(3))
}
#[test]
fn exact_selected_grant_and_transport() {
    for provider in ["claude", "codex"] {
        let (_d, mut s) = open();
        let snap = snapshot(provider);
        let k = inventory(&mut s, &snap);
        let t = prepare(&mut s, &k, &snap);
        let w = s
            .begin("route-account", &k, &caller(), &t, &snap, NOW, &entropy(3))
            .unwrap();
        assert_eq!(
            w.body[if provider == "claude" { "grant_id" } else { "creditId" }],
            "grant_b"
        );
        assert_eq!(w.identity, snap.identity);
        assert!(
            s.begin("route-account", &k, &caller(), &t, &snap, NOW, &entropy(4))
                .is_err()
        );
    }
}
#[test]
fn public_inventory_and_audit_have_no_private_identity() {
    let (_d, mut s) = open();
    let snap = snapshot("claude");
    let out = s
        .read_inventory("route-account", &snap, NOW, &entropy(1))
        .unwrap()
        .to_string();
    for secret in [
        "synthetic-account",
        "synthetic-org",
        "synthetic-profile",
        "windows",
        "grant_a",
        "grant_b",
    ] {
        assert!(!out.contains(secret));
    }
    begin(&mut s, &snap);
    let h = s.history("route-account").unwrap().to_string();
    assert!(!h.contains("grant_b"));
    assert!(!h.contains("synthetic"));
}
#[test]
fn wrong_caller_burns_confirmation() {
    let (_d, mut s) = open();
    let snap = snapshot("claude");
    let k = inventory(&mut s, &snap);
    let t = prepare(&mut s, &k, &snap);
    assert!(
        s.begin(
            "route-account",
            &k,
            &format!("session:{}", entropy(21)),
            &t,
            &snap,
            NOW,
            &entropy(3)
        )
        .is_err()
    );
    assert!(
        s.begin("route-account", &k, &caller(), &t, &snap, NOW, &entropy(3))
            .is_err()
    );
}
#[test]
fn device_tokens_view_only() {
    let (_d, mut s) = open();
    let snap = snapshot("claude");
    let k = inventory(&mut s, &snap);
    assert_eq!(
        s.prepare("route-account", &k, "device:synthetic", &snap, NOW, &entropy(2))
            .unwrap_err(),
        "browser-session-required"
    );
}
#[test]
fn expired_token_rejected_at_boundary() {
    let (_d, mut s) = open();
    let mut snap = snapshot("claude");
    let k = inventory(&mut s, &snap);
    let t = prepare(&mut s, &k, &snap);
    snap.observed_at_ms = NOW + 120_000;
    assert!(
        s.begin("route-account", &k, &caller(), &t, &snap, NOW + 120_000, &entropy(3))
            .is_err()
    );
}
#[test]
fn identity_and_grant_drift_never_substituted() {
    for field in 0..7 {
        let (_d, mut s) = open();
        let snap = snapshot("claude");
        let k = inventory(&mut s, &snap);
        let t = prepare(&mut s, &k, &snap);
        let mut fresh = snap.clone();
        match field {
            0 => fresh.identity.account.push('x'),
            1 => fresh.identity.organization.push('x'),
            2 => fresh.identity.profile.push('x'),
            3 => fresh.identity.host.push('x'),
            4 => fresh.grants[1].left = 0,
            5 => {
                fresh.grants.remove(1);
            }
            _ => fresh.grants[1].kind = "full".into(),
        };
        assert!(
            s.begin("route-account", &k, &caller(), &t, &fresh, NOW, &entropy(3))
                .is_err()
        );
    }
}
#[test]
fn no_id_unknown_kind_and_mac_only_are_read_only() {
    for mode in 0..5 {
        let (_d, mut s) = open();
        let mut snap = snapshot("claude");
        match mode {
            0 => snap.grants[1].id = None,
            1 => snap.grants[1].kind = "future".into(),
            2 => snap.executor_ready = false,
            3 => snap.identity.provider = "zai".into(),
            _ => snap.identity.provider = "qwen".into(),
        };
        let k = inventory(&mut s, &snap);
        assert!(
            s.prepare("route-account", &k, &caller(), &snap, NOW, &entropy(2))
                .is_err()
        );
    }
}
#[test]
fn ambiguous_survives_restart_and_blocks_new_spend() {
    let (d, mut s) = open();
    let snap = snapshot("codex");
    let (k, a) = begin(&mut s, &snap);
    assert_eq!(
        s.read_finish("route-account", &a, Outcome::Ambiguous, None, NOW, None)
            .unwrap()["outcome"],
        "claimed-unconfirmed"
    );
    drop(s);
    let mut s = Store::open(&d.path().join("reset.sqlite")).unwrap();
    assert_eq!(
        s.prepare("route-account", &k, &caller(), &snap, NOW, &entropy(8))
            .unwrap_err(),
        "check-again-required"
    );
}

#[test]
fn proven_not_sent_settles_the_reservation_and_survives_restart() {
    let (dir, mut s) = open();
    let snap = snapshot("claude");
    let (key, attempt) = begin(&mut s, &snap);
    let result = s
        .finish("route-account", &attempt, Outcome::NotSent, None, NOW, None)
        .unwrap();
    assert_eq!(result["outcome"], "not-sent");
    assert_eq!(result["pending"], false);
    assert_eq!(result["providerSuccess"], false);
    assert_eq!(result["evidence"]["pendingAttempts"], json!([]));
    drop(s);
    let mut s = Store::open(&dir.path().join("reset.sqlite")).unwrap();
    assert!(s.pending("route-account", NOW).unwrap()["pendingAttempt"].is_null());
    s.prepare("route-account", &key, &caller(), &snap, NOW, &entropy(8))
        .unwrap();
    // A delayed ambiguous answer cannot undo a committed no-send receipt.
    assert_eq!(
        s.finish("route-account", &attempt, Outcome::Ambiguous, None, NOW, None)
            .unwrap()["outcome"],
        "not-sent"
    );
}

#[test]
fn a_later_no_send_cannot_erase_earlier_provider_success_for_the_same_attempt() {
    let (_dir, mut s) = open();
    let snap = snapshot("claude");
    let (_, attempt) = begin(&mut s, &snap);
    s.finish("route-account", &attempt, Outcome::Reset, None, NOW, None)
        .unwrap();
    let result = s
        .finish("route-account", &attempt, Outcome::NotSent, None, NOW, None)
        .unwrap();
    assert_eq!(result["outcome"], "claimed-unconfirmed");
    assert_eq!(result["pending"], true);
    assert_eq!(result["providerSuccess"], true);
}
#[test]
fn account_aliases_cannot_bypass_pending_lock() {
    let (_d, mut s) = open();
    let snap = snapshot("claude");
    begin(&mut s, &snap);
    let k = s.read_inventory("alias", &snap, NOW, &entropy(10)).unwrap()["grants"][0]["grantKey"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        s.prepare("alias", &k, &caller(), &snap, NOW, &entropy(11)).unwrap_err(),
        "check-again-required"
    );
}
#[test]
fn fresh_verification_requires_exact_decrement_and_refill() {
    for mode in 0..6 {
        let (_d, mut s) = open();
        let mut snap = snapshot("claude");
        snap.read_ticket = Some(s.captured_ticket("route-account").unwrap());
        let (_, a) = begin(&mut s, &snap);
        let mut after = snap.clone();
        after.observed_at_ms += 1;
        after.grants[1].left = 0;
        after.windows.insert("seven_day".into(), 0.0);
        match mode {
            1 => after.observed_at_ms = NOW,
            2 => after.identity.account.push('x'),
            3 => after.grants[1].left = 1,
            4 => {
                after.windows.insert("seven_day".into(), 100.0);
            }
            5 => {
                after.grants.remove(1);
            }
            _ => {}
        };
        let r = if mode == 1 {
            // This read started before begin; equal wall timestamps cannot make it post-claim proof.
            s.finish("route-account", &a, Outcome::Reset, Some(&after), NOW + 1, None)
        } else {
            s.read_finish("route-account", &a, Outcome::Reset, Some(&after), NOW + 1, None)
        }
        .unwrap();
        assert_eq!(r["outcome"], if mode == 0 { "claimed" } else { "claimed-unconfirmed" });
    }
}
#[test]
fn claude_full_reset_confirms_on_pro_without_a_fable_limit() {
    let (_d, mut s) = open();
    let mut before = snapshot("claude");
    before.grants[1].kind = "full".into();
    before.grants[1].clears = ["five_hour", "seven_day", "seven_day_overage_included"]
        .map(String::from)
        .to_vec();
    before.windows.insert("five_hour".into(), 11.0);
    before.windows.insert("seven_day".into(), 2.0);
    let listed = s.read_inventory("route-account", &before, NOW, &entropy(12)).unwrap();
    assert_eq!(listed["grants"][1]["claimable"], true);
    let (_, attempt) = begin(&mut s, &before);
    let mut after = before.clone();
    after.grants[1].left = 0;
    after.windows.insert("five_hour".into(), 0.0);
    after.windows.insert("seven_day".into(), 0.0);
    let result = s
        .read_finish("route-account", &attempt, Outcome::Reset, Some(&after), NOW, None)
        .unwrap();
    assert_eq!(result["outcome"], "claimed");
    assert_eq!(result["unobservedWindows"], json!(["seven_day_overage_included"]));
    assert_eq!(
        result["windows"],
        json!([
            {"id":"five_hour","usedPercent":0.0},
            {"id":"seven_day","usedPercent":0.0}
        ])
    );
}

#[test]
fn claude_full_reset_checks_observed_refills_and_names_missing_readings() {
    for (session_after, expected) in [
        (Some(5.0), "claimed"),
        (Some(11.0), "claimed-unconfirmed"),
        (None, "claimed"),
    ] {
        let (_d, mut s) = open();
        let mut before = snapshot("claude");
        before.grants[1].kind = "full".into();
        before.grants[1].clears = vec!["five_hour".into(), "seven_day".into()];
        before.windows.insert("five_hour".into(), 11.0);
        let (_, attempt) = begin(&mut s, &before);
        let mut after = before.clone();
        after.grants[1].left = 0;
        after.windows.insert("seven_day".into(), 0.0);
        after.windows.remove("five_hour");
        if let Some(session_after) = session_after {
            after.windows.insert("five_hour".into(), session_after);
        }
        let result = s
            .read_finish("route-account", &attempt, Outcome::Reset, Some(&after), NOW, None)
            .unwrap();
        assert_eq!(result["outcome"], expected, "{session_after:?}");
        if session_after.is_none() {
            assert_eq!(result["unobservedWindows"], json!(["five_hour"]));
        }
    }
}

#[test]
fn claude_fable_reset_confirms_with_nonzero_weekly_usage() {
    let (_d, mut s) = open();
    let mut before = snapshot("claude");
    let raw = json!({"eligible":true,"grants":[{"id":"grant_b","type":"fable",
        "resets_left":1,"paused":false,"usable_now":true,"clears":["seven_day_overage_included"]}]});
    before.grants[1] = aac_status::reset_inventory::claude(&raw, &[None]).unwrap().remove(0);
    assert_eq!(before.grants[1].kind, "fable");
    before.windows.insert("seven_day_overage_included".into(), 50.0);
    let (_, attempt) = begin(&mut s, &before);
    let mut after = before.clone();
    after.grants[1].left = 0;
    after.windows.insert("seven_day_overage_included".into(), 0.0);
    after.windows.insert("seven_day".into(), 75.0);
    let result = s
        .read_finish("route-account", &attempt, Outcome::Reset, Some(&after), NOW, None)
        .unwrap();
    assert_eq!(result["outcome"], "claimed");
    assert!(
        result["windows"]
            .as_array()
            .unwrap()
            .contains(&json!({"id":"seven_day","usedPercent":75.0}))
    );
}

#[test]
fn claude_zero_fable_usage_blocks_listing_and_spending() {
    let (_d, mut s) = open();
    let mut before = snapshot("claude");
    before.grants[1].kind = "fable".into();
    let fable = "seven_day_overage_included";
    before.grants[1].clears = vec![fable.into()];
    before.windows.insert(fable.into(), 20.0);
    let key = inventory(&mut s, &before);
    let token = prepare(&mut s, &key, &before);

    let mut empty = before;
    empty.windows.insert(fable.into(), 0.0);
    empty.read_ticket = Some(s.captured_ticket("route-account").unwrap());
    let result = s.begin("route-account", &key, &caller(), &token, &empty, NOW, &entropy(3));
    assert_eq!(result.unwrap_err(), "no-fable-usage");
    assert!(s.pending("route-account", NOW).unwrap()["attemptKey"].is_null());

    let listed = s.read_inventory("route-account", &empty, NOW, &entropy(12)).unwrap();
    let row = &listed["grants"][1];
    assert_eq!(row["claimable"], false);
    assert_eq!(row["claimBlockedReason"], "no-fable-usage");
    assert_eq!(
        s.prepare(
            "route-account",
            row["grantKey"].as_str().unwrap(),
            &caller(),
            &empty,
            NOW,
            &entropy(2),
        )
        .unwrap_err(),
        "no-fable-usage"
    );
}

#[test]
fn claude_fable_reset_names_the_scope_when_either_read_omits_it() {
    let fable = "seven_day_overage_included";
    for (had_fable, has_fable) in [(true, false), (false, true), (false, false)] {
        let (_d, mut s) = open();
        let mut before = snapshot("claude");
        before.grants[1].kind = "fable".into();
        before.grants[1].clears = vec![fable.into()];
        if had_fable {
            before.windows.insert(fable.into(), 50.0);
        }
        let listed = s.read_inventory("route-account", &before, NOW, &entropy(12)).unwrap();
        assert_eq!(listed["grants"][1]["claimable"], true);
        let (_, attempt) = begin(&mut s, &before);
        let mut after = before.clone();
        after.grants[1].left = 0;
        after.windows.remove(fable);
        if has_fable {
            after.windows.insert(fable.into(), 0.0);
        }
        after.windows.insert("seven_day".into(), 75.0);
        let result = s
            .read_finish("route-account", &attempt, Outcome::Reset, Some(&after), NOW, None)
            .unwrap();
        assert_eq!(result["outcome"], "claimed", "Fable present {had_fable}/{has_fable}");
        assert_eq!(result["windows"], json!([{"id":"seven_day","usedPercent":75.0}]));
        assert_eq!(result["unobservedWindows"], json!([fable]));
        assert_eq!(result["pending"], false);
    }
}

fn claude_weekly_reset(kind: &str) -> Snapshot {
    let mut snap = snapshot("claude");
    snap.grants[1].kind = kind.into();
    if kind == "fable" {
        let fable = "seven_day_overage_included";
        snap.grants[1].clears = vec![fable.into()];
        snap.windows.insert(fable.into(), 20.0);
    } else if kind == "full" {
        snap.grants[1].clears.push("five_hour".into());
        snap.windows.insert("five_hour".into(), 20.0);
    }
    snap
}

#[test]
fn claude_empty_weekly_blocks_listing_and_preparation() {
    for kind in ["full", "fable", "weekly"] {
        let (_d, mut s) = open();
        let mut snap = claude_weekly_reset(kind);
        snap.windows.insert("seven_day".into(), 0.0);
        let listed = s.read_inventory("route-account", &snap, NOW, &entropy(12)).unwrap();
        let row = &listed["grants"][1];
        assert_eq!(row["claimable"], false, "{kind}");
        assert_eq!(row["claimBlockedReason"], "no-weekly-usage");
        assert_eq!(
            s.prepare(
                "route-account",
                row["grantKey"].as_str().unwrap(),
                &caller(),
                &snap,
                NOW,
                &entropy(2)
            )
            .unwrap_err(),
            "no-weekly-usage"
        );
    }
}

#[test]
fn claude_weekly_rollover_rejects_the_spend_before_reservation() {
    for kind in ["full", "fable", "weekly"] {
        let (_d, mut s) = open();
        let mut snap = claude_weekly_reset(kind);
        let key = inventory(&mut s, &snap);
        let token = prepare(&mut s, &key, &snap);
        snap.windows.insert("seven_day".into(), 0.0);
        snap.read_ticket = Some(s.captured_ticket("route-account").unwrap());
        let result = s.begin("route-account", &key, &caller(), &token, &snap, NOW, &entropy(3));
        assert_eq!(result.unwrap_err(), "no-weekly-usage", "{kind}");
        assert!(s.pending("route-account", NOW).unwrap()["attemptKey"].is_null());
        assert!(
            s.history("route-account")
                .unwrap()
                .as_array()
                .unwrap()
                .iter()
                .all(|e| e["event"] != "attempt")
        );
    }
}

#[test]
fn claude_missing_or_flat_weekly_keeps_the_claim_locked() {
    for (kind, weekly) in [("full", Some(100.0)), ("fable", Some(100.0)), ("fable", None)] {
        let (_d, mut s) = open();
        let before = claude_weekly_reset(kind);
        let (_, attempt) = begin(&mut s, &before);
        let mut after = before.clone();
        after.grants[1].left = 0;
        after.windows.insert("five_hour".into(), 0.0);
        after.windows.remove("seven_day_overage_included");
        after.windows.remove("seven_day");
        if let Some(weekly) = weekly {
            after.windows.insert("seven_day".into(), weekly);
        }
        let result = s
            .read_finish("route-account", &attempt, Outcome::Reset, Some(&after), NOW, None)
            .unwrap();
        assert_eq!(result["outcome"], "claimed-unconfirmed", "{kind} {weekly:?}");
        assert_eq!(result["pending"], true);
        assert_eq!(s.pending("route-account", NOW).unwrap()["attemptKey"], attempt);
    }
}

#[test]
fn claude_fable_reset_stays_pending_when_the_reported_scope_does_not_fall() {
    let (_d, mut s) = open();
    let before = claude_weekly_reset("fable");
    let (_, attempt) = begin(&mut s, &before);
    let mut after = before.clone();
    after.grants[1].left = 0;
    after.windows.insert("seven_day".into(), 75.0);
    let result = s
        .read_finish("route-account", &attempt, Outcome::Reset, Some(&after), NOW, None)
        .unwrap();
    assert_eq!(result["outcome"], "claimed-unconfirmed");
    assert_eq!(result["pending"], true);
}

#[test]
fn a_codex_credit_gone_after_openai_said_reset_confirms_and_unlocks() {
    // OpenAI removes a redeemed Codex credit from its list. With OpenAI's own `reset` on record, a newer read
    // of the same identity without the credit settles the attempt; without it, the lock stays.
    for provider_said_reset in [true, false] {
        let (_d, mut s) = open();
        let mut snap = snapshot("codex");
        snap.read_ticket = Some(s.captured_ticket("route-account").unwrap());
        let (_, a) = begin(&mut s, &snap);
        if provider_said_reset {
            // The 2026-11-16 shape: OpenAI answered `reset`, and no read proved it then.
            s.read_finish("route-account", &a, Outcome::Reset, None, NOW, None)
                .unwrap();
        }
        let mut after = snap.clone();
        after.observed_at_ms += 1;
        after.grants.remove(1);
        let r = s.read_check("route-account", &a, &after, NOW + 1).unwrap();
        assert_eq!(
            r["outcome"],
            if provider_said_reset {
                "claimed"
            } else {
                "claimed-unconfirmed"
            }
        );
        // Settled means unlocked; unconfirmed keeps the account's lock.
        let lock = s.pending("route-account", NOW + 2).unwrap();
        assert_eq!(lock["attemptKey"].is_null(), provider_said_reset);
    }
}
#[test]
fn a_codex_reset_in_the_same_call_as_a_credit_less_read_settles_the_claim() {
    // L2: OpenAI's `reset`/`alreadyRedeemed` can arrive in the same finish call as the post-send read that no
    // longer lists the credit. One call, not two, settles when OpenAI itself credited this attempt.
    for outcome in [Outcome::Reset, Outcome::PriorSuccess] {
        let (_d, mut s) = open();
        let mut snap = snapshot("codex");
        snap.read_ticket = Some(s.captured_ticket("route-account").unwrap());
        let (_, a) = begin(&mut s, &snap);
        let mut after = snap.clone();
        after.observed_at_ms += 1;
        after.grants.remove(1);
        let r = s
            .read_finish("route-account", &a, outcome, Some(&after), NOW + 1, None)
            .unwrap();
        assert_eq!(r["outcome"], "claimed");
        assert_eq!(r["pending"], false);
        assert_eq!(r["providerSuccess"], true);
        assert!(s.pending("route-account", NOW + 2).unwrap()["attemptKey"].is_null());
    }
    // `ambiguous` means OpenAI gave no answer for this attempt; a missing credit alone proves nothing.
    let (_d, mut s) = open();
    let mut snap = snapshot("codex");
    snap.read_ticket = Some(s.captured_ticket("route-account").unwrap());
    let (_, a) = begin(&mut s, &snap);
    let mut after = snap.clone();
    after.observed_at_ms += 1;
    after.grants.remove(1);
    let r = s
        .read_finish("route-account", &a, Outcome::Ambiguous, Some(&after), NOW + 1, None)
        .unwrap();
    assert_eq!(r["outcome"], "claimed-unconfirmed");
    assert_eq!(r["providerSuccess"], false);
    assert_eq!(s.pending("route-account", NOW + 2).unwrap()["attemptKey"], a);
}
#[test]
fn a_stale_or_other_identity_credit_less_read_does_not_settle_a_codex_claim() {
    // L3: with OpenAI's `reset` on record, the credit-less branch still needs a read that started after the
    // claim, of the same identity. A pre-claim read ticket cannot confirm it.
    let (_d, mut s) = open();
    let mut snap = snapshot("codex");
    snap.read_ticket = Some(s.captured_ticket("route-account").unwrap());
    let (_, a) = begin(&mut s, &snap);
    s.read_finish("route-account", &a, Outcome::Reset, None, NOW, None)
        .unwrap();
    let mut after = snap.clone();
    after.observed_at_ms += 1;
    after.grants.remove(1);
    // This read was captured before begin reserved the claim, so its ticket is older than the claim's.
    let r = s
        .finish("route-account", &a, Outcome::Ambiguous, Some(&after), NOW + 1, None)
        .unwrap();
    assert_eq!(r["outcome"], "claimed-unconfirmed");
    assert_eq!(r["providerSuccess"], true);
    assert_eq!(s.pending("route-account", NOW + 2).unwrap()["attemptKey"], a);
    // Nor can another login confirm it, even from a fresh read ticket.
    let (_d, mut s) = open();
    let mut snap = snapshot("codex");
    snap.read_ticket = Some(s.captured_ticket("route-account").unwrap());
    let (_, a) = begin(&mut s, &snap);
    s.read_finish("route-account", &a, Outcome::Reset, None, NOW, None)
        .unwrap();
    let mut after = snap.clone();
    after.observed_at_ms += 1;
    after.grants.remove(1);
    after.identity.account = "synthetic-other-account".into();
    let r = s.read_check("route-account", &a, &after, NOW + 1).unwrap();
    assert_eq!(r["outcome"], "claimed-unconfirmed");
    assert_eq!(r["providerSuccess"], true);
    assert_eq!(s.pending("route-account", NOW + 2).unwrap()["attemptKey"], a);
}
#[test]
fn a_redeeming_codex_credit_has_its_own_reason_and_stays_unclaimable() {
    // OpenAI reports the credit `redeeming` while it refills: the count stays, the credit is not spent, and it is
    // neither usable nor saved, so its reason names what is happening instead of the generic "can't be used yet".
    let (_d, mut s) = open();
    let mut snap = snapshot("codex");
    snap.grants[1].usable = false;
    let inv = s.read_inventory("route-account", &snap, NOW, &entropy(40)).unwrap();
    assert_eq!(inv["grants"][0]["claimable"], true, "the untouched credit stays usable");
    assert_eq!(inv["grants"][1]["resetsLeft"], 1);
    assert_eq!(inv["grants"][1]["claimable"], false);
    assert_eq!(inv["grants"][1]["claimBlockedReason"], "redeeming");
    let key = inv["grants"][1]["grantKey"].as_str().unwrap();
    assert_eq!(
        s.prepare("route-account", key, &caller(), &snap, NOW, &entropy(41))
            .unwrap_err(),
        "redeeming"
    );
    // A Claude grant that is merely not usable yet keeps the generic reason.
    let mut claude = snapshot("claude");
    claude.grants[1].usable = false;
    let inv = s.read_inventory("other-account", &claude, NOW, &entropy(42)).unwrap();
    assert_eq!(inv["grants"][1]["claimBlockedReason"], "grant-unavailable");
}
#[test]
fn a_missing_claude_grant_still_is_not_proof() {
    let (_d, mut s) = open();
    let mut snap = snapshot("claude");
    snap.read_ticket = Some(s.captured_ticket("route-account").unwrap());
    let (_, a) = begin(&mut s, &snap);
    let mut after = snap.clone();
    after.observed_at_ms += 1;
    after.grants.remove(1);
    after.windows.insert("seven_day".into(), 0.0);
    let r = s
        .read_finish("route-account", &a, Outcome::Reset, Some(&after), NOW + 1, None)
        .unwrap();
    assert_eq!(r["outcome"], "claimed-unconfirmed");
}
#[test]
fn check_again_only_verifies() {
    let (_d, mut s) = open();
    let snap = snapshot("codex");
    let (_, a) = begin(&mut s, &snap);
    let r = s.read_check("route-account", &a, &snap, NOW).unwrap();
    assert_eq!(r["outcome"], "claimed-unconfirmed");
    assert_eq!(r["providerSuccess"], false);
}
#[test]
fn malformed_and_stale_inventory_are_not_zero() {
    let (_d, mut s) = open();
    let mut snap = snapshot("claude");
    snap.observed_at_ms = NOW - 30_001;
    assert_eq!(
        s.read_inventory("r", &snap, NOW, &entropy(1)).unwrap_err(),
        "stale-inventory"
    );
    snap.observed_at_ms = NOW;
    snap.grants[1].id = snap.grants[0].id.clone();
    assert!(s.read_inventory("r", &snap, NOW, &entropy(1)).is_err());
}
#[test]
fn cooldown_persists() {
    let (_d, mut s) = open();
    let snap = snapshot("claude");
    let (k, a) = begin(&mut s, &snap);
    assert_eq!(
        s.read_finish("route-account", &a, Outcome::Cooldown, None, NOW, Some(60_000))
            .unwrap()["outcome"],
        "cooldown"
    );
    assert_eq!(
        s.prepare("route-account", &k, &caller(), &snap, NOW, &entropy(2))
            .unwrap_err(),
        "cooldown"
    );
}
#[test]
fn a_committed_cooldown_must_refuse_prepare() {
    let (d, mut s) = open();
    let snap = snapshot("claude");
    let inv = s.read_inventory("route-account", &snap, NOW, &entropy(1)).unwrap();
    let key_a = inv["grants"][1]["grantKey"].as_str().unwrap().to_owned();
    let key_b = inv["grants"][0]["grantKey"].as_str().unwrap().to_owned();
    let token = prepare(&mut s, &key_a, &snap);
    let attempt = entropy(3);
    s.begin("route-account", &key_a, &caller(), &token, &snap, NOW, &attempt)
        .unwrap();
    s.read_finish("route-account", &attempt, Outcome::Cooldown, None, NOW, Some(60_000))
        .unwrap();
    let err = s
        .prepare("route-account", &key_b, &caller(), &snap, NOW + 1_000, &entropy(4))
        .expect_err("a committed cooldown must refuse prepare");
    assert_eq!(err, "cooldown");
    drop(s);
    let db = rusqlite::Connection::open(d.path().join("reset.sqlite")).unwrap();
    let n: i64 = db
        .query_row("SELECT count(*) FROM claim_tokens", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0);
}
#[test]
fn begin_refuses_a_pre_hold_token_during_cooldown() {
    let (d, mut s) = open();
    let snap = snapshot("claude");
    let k = inventory(&mut s, &snap);
    let first = s
        .prepare("route-account", &k, &caller(), &snap, NOW, &entropy(2))
        .unwrap();
    // A legacy multi-token database: a second confirmation issued before the cooldown
    // hold existed. Single-token prepare now refuses a second issue, so begin's own
    // hold check is the only guard left for a token that pre-dates the hold.
    let second_token = entropy(5);
    let second_key: String = {
        use sha2::Digest;
        sha2::Sha256::digest(second_token.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    };
    {
        let db = rusqlite::Connection::open(d.path().join("reset.sqlite")).unwrap();
        db.execute("INSERT INTO confirmations SELECT ?,caller,account,target,fingerprint,expires+1 FROM confirmations WHERE token=?", rusqlite::params![second_key, first["confirmationKey"].as_str().unwrap()]).unwrap();
        db.execute(
            "INSERT INTO claim_tokens SELECT ?,lock_key,expires+1 FROM claim_tokens WHERE token=?",
            rusqlite::params![second_key, first["confirmationKey"].as_str().unwrap()],
        )
        .unwrap();
    }
    let attempt = entropy(3);
    s.begin(
        "route-account",
        &k,
        &caller(),
        first["confirmationToken"].as_str().unwrap(),
        &snap,
        NOW,
        &attempt,
    )
    .unwrap();
    s.read_finish("route-account", &attempt, Outcome::Cooldown, None, NOW, Some(60_000))
        .unwrap();
    assert_eq!(
        s.begin("route-account", &k, &caller(), &second_token, &snap, NOW, &entropy(6))
            .unwrap_err(),
        "cooldown"
    );
    // The pre-hold token still burns, but the refused reservation leaves no pending
    // attempt and no outstanding confirmation behind.
    let db = rusqlite::Connection::open(d.path().join("reset.sqlite")).unwrap();
    for table in ["confirmations", "claim_tokens"] {
        let n: i64 = db
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0, "{table} must be burned");
    }
    let n: i64 = db
        .query_row("SELECT count(*) FROM attempts WHERE pending=1", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0, "the refused reservation must leave no pending attempt");
}
#[test]
fn prepare_reports_cooldown_before_rate_limit() {
    let (d, mut s) = open();
    let snap = snapshot("claude");
    let (k, a) = begin(&mut s, &snap);
    s.read_finish("route-account", &a, Outcome::Cooldown, None, NOW, Some(60_000))
        .unwrap();
    // Out of budget too: six prepare writes inside the 60 s window. The committed
    // cooldown must win over the rate limit, exactly as gate(prepare=true) reports it,
    // and the refusal must still issue no token.
    {
        let db = rusqlite::Connection::open(d.path().join("reset.sqlite")).unwrap();
        let canonical: String = db
            .query_row("SELECT account FROM budgets LIMIT 1", [], |r| r.get(0))
            .unwrap();
        for _ in 0..5 {
            db.execute("INSERT INTO budgets VALUES(?,?)", rusqlite::params![canonical, NOW])
                .unwrap();
        }
    }
    assert_eq!(
        s.prepare("route-account", &k, &caller(), &snap, NOW, &entropy(9))
            .unwrap_err(),
        "cooldown"
    );
    let db = rusqlite::Connection::open(d.path().join("reset.sqlite")).unwrap();
    for table in ["confirmations", "claim_tokens"] {
        let n: i64 = db
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0, "{table} must stay empty after the refusal");
    }
}
#[test]
fn native_dispatch_never_echoes_provider_bodies() {
    // The refusal word, not the request: the provider's words are untrusted and the status service logs
    // what it returns, so an error that echoed them would write them to the log.
    let err = aac_status::reset::dispatch(&json!({"providerBody":"synthetic-untrusted"}).to_string())
        .expect_err("an unknown request field is refused");
    assert_eq!(err, "shape");
    assert!(!err.contains("synthetic-untrusted"), "{err}");
    assert!(!err.contains("providerBody"), "{err}");
    // The same words inside fields the parser does know: refused, and the refusal is a word rather than a
    // message built from them.
    let err = aac_status::reset::dispatch(
        &json!({"dbPath":"/nonexistent/claims.sqlite","op":"synthetic-untrusted","account":"route",
                "nowMs":0,"key":"","caller":"","token":"","entropy":"","reason":null})
        .to_string(),
    )
    .expect_err("an unknown request is refused");
    assert!(!err.contains("synthetic-untrusted"), "{err}");
    assert!(
        err.chars().all(|c| c.is_ascii_lowercase() || c == '-'),
        "the refusal is a word, not a message: {err}"
    );
}
#[test]
fn normalizers_preserve_ids_and_unknowns() {
    let cedar = json!({"eligible":true,"grants":[{"id":"exact_a","resets_left":1,"paused":false,"usable_now":true,"type":"future","clears":["seven_day"]}]});
    let g = aac_status::reset_inventory::claude(&cedar, &[None]).unwrap();
    assert_eq!(g[0].id.as_deref(), Some("exact_a"));
    assert_eq!(g[0].kind, "unknown");
    let details = json!({"credits":[{"id":"exact_b","status":"available","reset_type":"future"}]});
    let g = aac_status::reset_inventory::codex(&details, &[None], "", &[]).unwrap();
    assert_eq!(g[0].kind, "unknown");
    assert_eq!(g[0].words.as_deref(), Some("future"));
}

#[test]
fn unknown_kinds_keep_bounded_provider_words_and_known_kinds_have_none() {
    use aac_status::reset_inventory::{claude, provider_words};
    let cedar = json!({"eligible":true,"grants":[
        {"id":"g_typed","resets_left":1,"paused":false,"usable_now":true,"type":"opus\u{0} <b>boost</b>","clears":["seven_day"]},
        {"id":"g_window","resets_left":1,"paused":false,"usable_now":true,"clears":["seven_day_opus"]},
        {"id":"g_weekly","resets_left":1,"paused":false,"usable_now":true,"type":"weekly","clears":["seven_day"]}]});
    let g = claude(&cedar, &[None, None, None]).unwrap();
    assert_eq!(g[0].kind, "unknown");
    assert_eq!(g[0].words.as_deref(), Some("opus bboost/b"));
    assert_eq!(g[1].words.as_deref(), Some("seven_day_opus"));
    assert_eq!(g[2].kind, "weekly");
    assert_eq!(g[2].words, None);
    assert_eq!(provider_words(&"x".repeat(80)).unwrap().len(), 48);
    assert_eq!(provider_words("  \u{7}  "), None);
    // the public row carries the words for the unknown grant only, and never makes it claimable
    let (_d, mut s) = open();
    let mut snap = snapshot("claude");
    snap.grants[0].kind = "unknown".into();
    snap.grants[0].words = Some("seven_day_opus".into());
    snap.grants[1].words = Some("must-not-show".into());
    let out = s.read_inventory("route-account", &snap, NOW, &entropy(30)).unwrap();
    assert_eq!(out["grants"][0]["providerWords"], "seven_day_opus");
    assert_eq!(out["grants"][0]["claimable"], false);
    assert_eq!(out["grants"][0]["claimBlockedReason"], "unknown-grant-kind");
    assert!(out["grants"][1]["providerWords"].is_null());
    assert_eq!(out["grants"][1]["claimable"], true);
}

#[test]
fn a_confirmed_claim_reports_the_refilled_windows_from_the_verification_read() {
    let (_d, mut s) = open();
    let snap = snapshot("claude");
    let (_, a) = begin(&mut s, &snap);
    let mut after = snap.clone();
    after.observed_at_ms += 1;
    after.grants[1].left = 0;
    after.windows.insert("seven_day".into(), 12.5);
    let r = s
        .read_finish("route-account", &a, Outcome::Reset, Some(&after), NOW + 1, None)
        .unwrap();
    assert_eq!(r["outcome"], "claimed");
    assert_eq!(r["windows"], json!([{"id":"seven_day","usedPercent":12.5}]));
    // an unconfirmed result never reports windows
    let (_d, mut s) = open();
    let (_, a) = begin(&mut s, &snap);
    let r = s
        .read_finish("route-account", &a, Outcome::Reset, Some(&snap), NOW, None)
        .unwrap();
    assert_eq!(r["outcome"], "claimed-unconfirmed");
    assert_eq!(r["windows"], json!([]));
}

#[test]
fn the_pending_attempt_is_readable_for_check_again_and_clears_once_settled() {
    let (d, mut s) = open();
    let snap = snapshot("codex");
    assert!(s.pending("route-account", NOW).unwrap()["attemptKey"].is_null());
    let (_, a) = begin(&mut s, &snap);
    s.read_finish("route-account", &a, Outcome::Ambiguous, None, NOW, None)
        .unwrap();
    drop(s);
    let mut s = Store::open(&d.path().join("reset.sqlite")).unwrap();
    assert_eq!(s.pending("route-account", NOW).unwrap()["attemptKey"], a);
    assert!(s.pending("other-account", NOW).unwrap()["attemptKey"].is_null());
    let mut after = snap.clone();
    after.observed_at_ms += 1;
    after.grants[1].left = 0;
    after.windows.insert("seven_day".into(), 0.0);
    assert_eq!(
        s.read_check("route-account", &a, &after, NOW + 1).unwrap()["outcome"],
        "claimed"
    );
    assert!(s.pending("route-account", NOW).unwrap()["attemptKey"].is_null());
}

#[test]
fn known_rejection_does_not_become_provider_success() {
    let (_d, mut s) = open();
    let snap = snapshot("claude");
    let (_, a) = begin(&mut s, &snap);
    let mut after = snap.clone();
    after.observed_at_ms += 1;
    after.grants[1].left = 0;
    after.windows.insert("seven_day".into(), 0.0);
    let result = s
        .read_finish("route-account", &a, Outcome::Nothing, Some(&after), NOW + 1, None)
        .unwrap();
    assert_eq!(result["outcome"], "nothing-to-reset");
    assert_eq!(result["providerSuccess"], false);
}
#[test]
fn provider_success_is_retained_across_read_only_check() {
    let (_d, mut s) = open();
    let snap = snapshot("claude");
    let (_, a) = begin(&mut s, &snap);
    s.read_finish("route-account", &a, Outcome::Reset, None, NOW, None)
        .unwrap();
    let result = s.read_check("route-account", &a, &snap, NOW).unwrap();
    assert_eq!(result["providerSuccess"], true);
    assert_eq!(result["outcome"], "claimed-unconfirmed");
}

#[test]
fn simultaneous_confirmations_produce_only_one_write_permission() {
    let (d, mut s) = open();
    let snap = snapshot("claude");
    let k = inventory(&mut s, &snap);
    let t1 = prepare(&mut s, &k, &snap);
    assert_eq!(
        s.prepare("route-account", &k, &caller(), &snap, NOW, &entropy(6))
            .unwrap_err(),
        "claim-token-outstanding"
    );
    // Racing replays of the originating token still yield exactly one Write.
    let t2 = t1.clone();
    drop(s);
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let mut workers = vec![];
    for (token, n) in [(t1, 7), (t2, 8)] {
        let db = d.path().join("reset.sqlite");
        let barrier = barrier.clone();
        let k = k.clone();
        let snap = snap.clone();
        workers.push(std::thread::spawn(move || {
            let mut s = Store::open(&db).unwrap();
            barrier.wait();
            s.begin("route-account", &k, &caller(), &token, &snap, NOW, &entropy(n))
                .is_ok()
        }));
    }
    assert_eq!(
        workers
            .into_iter()
            .map(|w| usize::from(w.join().unwrap()))
            .sum::<usize>(),
        1
    );
}
#[test]
fn send_limit_is_durable_and_audit_cannot_be_pruned() {
    let (d, mut s) = open();
    let snap = snapshot("claude");
    let k = inventory(&mut s, &snap);
    for i in 0..4 {
        let token = s
            .prepare("route-account", &k, &caller(), &snap, NOW, &entropy(30 + i))
            .unwrap()["confirmationToken"]
            .as_str()
            .unwrap()
            .to_owned();
        let attempt = entropy(40 + i);
        let result = s.begin("route-account", &k, &caller(), &token, &snap, NOW, &attempt);
        if i == 3 {
            assert_eq!(result.unwrap_err(), "rate-limited");
        } else {
            result.unwrap();
            s.read_finish("route-account", &attempt, Outcome::Nothing, None, NOW, None)
                .unwrap();
        }
    }
    drop(s);
    let db = rusqlite::Connection::open(d.path().join("reset.sqlite")).unwrap();
    assert!(db.execute("DELETE FROM history", []).is_err());
    assert!(db.execute("UPDATE history SET outcome='changed'", []).is_err());
}

#[test]
fn full_reset_can_confirm_when_an_unused_window_stays_zero() {
    let (_d, mut s) = open();
    let mut snap = snapshot("claude");
    snap.windows.insert("five_hour".into(), 0.0);
    snap.grants[1].kind = "full".into();
    snap.grants[1].clears.push("five_hour".into());
    let (_, a) = begin(&mut s, &snap);
    let mut after = snap.clone();
    after.observed_at_ms += 1;
    after.grants[1].left = 0;
    after.windows.insert("seven_day".into(), 0.0);
    assert_eq!(
        s.read_finish("route-account", &a, Outcome::Reset, Some(&after), NOW + 1, None)
            .unwrap()["outcome"],
        "claimed"
    );
}

#[cfg(unix)]
#[test]
fn storage_refuses_a_shared_parent_directory() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(Store::open(&dir.path().join("reset.sqlite")).is_err());
}

#[test]
fn preflight_rejects_holds_and_pending_before_source_io() {
    let (_d, mut s) = open();
    let snap = snapshot("claude");
    let (key, a) = begin(&mut s, &snap);
    assert_eq!(
        s.gate("route-account", &key, NOW, true).unwrap_err(),
        "check-again-required"
    );
    s.read_finish("route-account", &a, Outcome::Cooldown, None, NOW, Some(60_000))
        .unwrap();
    assert_eq!(s.gate("route-account", &key, NOW, false).unwrap_err(), "cooldown");
    assert!(s.gate("route-account", &key, NOW + 60_001, true).is_ok());
}
