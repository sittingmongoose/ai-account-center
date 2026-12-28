use aac_status::reset::*;

const NOW: i64 = 1_700_000_000_000;

fn hex(n: u8) -> String {
    format!("{n:064x}")
}

fn caller() -> String {
    format!("session:{}", hex(20))
}

fn claude_snapshot(observed_at_ms: i64, account_id: &str) -> Snapshot {
    Snapshot {
        read_ticket: None,
        identity: Identity {
            provider: "claude".into(),
            account: account_id.into(),
            organization: "org-1".into(),
            profile: "work".into(),
            host: "windows:fixture".into(),
        },
        observed_at_ms,
        grants: vec![Grant {
            id: Some("grant_weekly".into()),
            kind: "weekly".into(),
            clears: vec!["seven_day".into()],
            left: 1,
            expires_at_ms: Some(NOW + 86_400_000),
            usable: true,
            variant: None,
            words: None,
            refills: None,
        }],
        windows: std::collections::BTreeMap::from([("seven_day".into(), 98.0)]),
        executor_ready: true,
        source_binding: hex(30),
        weekly_reset_at_ms: None,
        account_label: "Claude: fixture@example.invalid (Pro)".into(),
    }
}

fn open_store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().expect("tempdir");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).expect("private dir");
    }
    let store = Store::open(&dir.path().join("reset.sqlite")).expect("open store");
    (dir, store)
}

#[test]
fn fresh_claude_target_reuses_within_window_and_falls_back_when_stale_or_superseded() {
    let (_dir, mut store) = open_store();
    let route = "claude:work";
    let mut snap = claude_snapshot(NOW, "acct-1");
    let (_, ticket) = store
        .capture_identity_read(route, || Ok(((), snap.identity.clone())))
        .expect("capture");
    snap.read_ticket = Some(ticket);
    let inv = store.inventory(route, &snap, NOW, &hex(1)).expect("inventory");
    let key = inv["grants"][0]["grantKey"].as_str().expect("grantKey").to_owned();

    let reused = store
        .reusable_claude_snapshot_at(route, &key, NOW + 19_999, 20_000)
        .expect("reusable within window");
    assert_eq!(reused.as_ref().map(|s| s.observed_at_ms), Some(NOW));

    assert!(
        store
            .reusable_claude_snapshot_at(route, &key, NOW + 20_001, 20_000)
            .expect("past window")
            .is_none()
    );

    assert!(
        store
            .reusable_claude_snapshot_at("codex:work", &key, NOW + 100, 20_000)
            .expect("non-claude")
            .is_none()
    );

    let (_, newer_ticket) = store
        .capture_identity_read(route, || Ok(((), snap.identity.clone())))
        .expect("newer capture");
    assert!(
        store
            .reusable_claude_snapshot_at(route, &key, NOW + 100, 20_000)
            .expect("superseded ticket")
            .is_none()
    );

    let mut refreshed = claude_snapshot(NOW + 25_000, "acct-1");
    refreshed.read_ticket = Some(newer_ticket);
    let prepared = store
        .prepare(route, &key, &caller(), &refreshed, NOW + 25_000, &hex(2))
        .expect("prepare refreshes target snapshot");
    assert!(prepared["confirmationToken"].as_str().is_some());

    let reused_after_prepare = store
        .reusable_claude_snapshot_at(route, &key, NOW + 45_000, 25_000)
        .expect("claim reuses refreshed prepare snapshot");
    assert_eq!(
        reused_after_prepare.as_ref().map(|s| s.observed_at_ms),
        Some(NOW + 25_000)
    );
}

#[test]
fn claude_target_reuse_refuses_account_change_pending_attempt_or_hold() {
    let (_dir, mut store) = open_store();
    let route = "claude:guard";
    let mut snap = claude_snapshot(NOW, "acct-a");
    let (_, ticket) = store
        .capture_identity_read(route, || Ok(((), snap.identity.clone())))
        .expect("capture a");
    snap.read_ticket = Some(ticket);
    let inv = store.inventory(route, &snap, NOW, &hex(11)).expect("inventory a");
    let key = inv["grants"][0]["grantKey"].as_str().expect("grantKey").to_owned();
    assert!(
        store
            .reusable_claude_snapshot_at(route, &key, NOW + 100, 20_000)
            .expect("initially reusable")
            .is_some()
    );

    let prep = store
        .prepare(route, &key, &caller(), &snap, NOW + 100, &hex(12))
        .expect("prepare");
    let token = prep["confirmationToken"].as_str().expect("token").to_owned();
    store
        .begin(route, &key, &caller(), &token, &snap, NOW + 200, &hex(13))
        .expect("begin");
    assert!(
        store
            .reusable_claude_snapshot_at(route, &key, NOW + 300, 20_000)
            .expect("pending attempt blocks reuse")
            .is_none()
    );

    store
        .finish(route, &hex(13), Outcome::RateLimited, None, NOW + 400, Some(60_000))
        .expect("finish rate-limited");
    assert!(
        store
            .reusable_claude_snapshot_at(route, &key, NOW + 500, 20_000)
            .expect("active hold blocks reuse")
            .is_none()
    );

    let mut snap_b = claude_snapshot(NOW + 70_000, "acct-b");
    let (_, ticket_b) = store
        .capture_identity_read(route, || Ok(((), snap_b.identity.clone())))
        .expect("capture b");
    snap_b.read_ticket = Some(ticket_b);
    let inv_b = store
        .inventory(route, &snap_b, NOW + 70_000, &hex(14))
        .expect("inventory b");
    let key_b = inv_b["grants"][0]["grantKey"].as_str().expect("grantKey b").to_owned();
    assert!(
        store
            .reusable_claude_snapshot_at(route, &key_b, NOW + 70_100, 20_000)
            .expect("reusable for b")
            .is_some()
    );

    let other_identity = claude_snapshot(NOW + 70_200, "acct-c").identity;
    let _ = store
        .capture_identity_read(route, || Ok(((), other_identity)))
        .expect("capture c changes binding");
    assert!(
        store
            .reusable_claude_snapshot_at(route, &key_b, NOW + 70_300, 20_000)
            .expect("changed binding blocks reuse")
            .is_none()
    );
}

#[test]
fn reusable_claude_inventory_serves_live_evidence_without_advancing_tickets_and_stops_after_settlement() {
    let (_dir, mut store) = open_store();
    let route = "claude:multi";
    let mut snap = claude_snapshot(NOW, "acct-m1");
    let (_, ticket) = store
        .capture_identity_read(route, || Ok(((), snap.identity.clone())))
        .expect("capture");
    snap.read_ticket = Some(ticket);
    let inv = store.inventory(route, &snap, NOW, &hex(41)).expect("inventory");
    let key = inv["grants"][0]["grantKey"].as_str().expect("grantKey").to_owned();

    let prep = store
        .prepare(route, &key, &caller(), &snap, NOW + 1_000, &hex(42))
        .expect("prepare");
    let token = prep["confirmationToken"].as_str().expect("token").to_owned();
    let confirmation_key = prep["confirmationKey"].as_str().expect("confirmationKey").to_owned();

    let cached = store
        .reusable_claude_inventory_at(route, NOW + 27_000, 29_500)
        .expect("reusable inventory at 27s")
        .expect("inventory reused");
    assert_eq!(cached["status"], "ok");
    assert_eq!(cached["sourceAgeMs"], 27_000);
    assert_eq!(
        cached["evidence"]["claimTokens"]["tokenKeys"],
        serde_json::json!([confirmation_key])
    );

    assert!(
        store
            .reusable_claude_snapshot_at(route, &key, NOW + 27_500, 29_500)
            .expect("target still reusable after cached inventory")
            .is_some()
    );

    store
        .begin(route, &key, &caller(), &token, &snap, NOW + 28_000, &hex(43))
        .expect("begin");
    let during_send = store
        .reusable_claude_inventory_at(route, NOW + 28_500, 29_500)
        .expect("reusable during pending claim")
        .expect("pending claim still served without provider read");
    assert_eq!(during_send["pendingAttempt"], hex(43));

    store
        .finish(route, &hex(43), Outcome::NotSent, None, NOW + 29_000, None)
        .expect("finish not-sent");
    assert!(
        store
            .reusable_claude_inventory_at(route, NOW + 29_100, 29_500)
            .expect("settled attempt stops inventory reuse")
            .is_none()
    );

    let ledger = store
        .ledger_inventory_at(route, NOW + 29_100, 29_500)
        .expect("ledger inventory after settlement");
    assert_eq!(ledger["status"], "ledger");
    assert_eq!(ledger["evidence"]["latestAttempt"]["outcome"], "not-sent");
}

#[test]
fn route_binding_reports_alias_rebind_for_hint_detection() {
    let (_dir, mut store) = open_store();
    let route = "claude:alias";
    assert_eq!(store.route_binding(route).expect("initial"), None);
    let snap_a = claude_snapshot(NOW, "acct-a");
    let _ = store
        .capture_identity_read(route, || Ok(((), snap_a.identity.clone())))
        .expect("capture a");
    let first = store.route_binding(route).expect("binding a").expect("some a");
    let snap_b = claude_snapshot(NOW + 100, "acct-b");
    let _ = store
        .capture_identity_read(route, || Ok(((), snap_b.identity.clone())))
        .expect("capture b");
    let second = store.route_binding(route).expect("binding b").expect("some b");
    assert_ne!(first, second);
}

#[test]
fn reusable_claude_inventory_refuses_unconfirmed_claim_after_finish_both_reset_and_ambiguous() {
    for (index, (route, account_id, outcome)) in [
        ("claude:unconf-reset", "acct-u1", Outcome::Reset),
        ("claude:unconf-ambig", "acct-u2", Outcome::Ambiguous),
    ]
    .into_iter()
    .enumerate()
    {
        let (_dir, mut store) = open_store();
        let offset = (index as u8) * 10;
        let mut snap = claude_snapshot(NOW, account_id);
        let (_, ticket) = store
            .capture_identity_read(route, || Ok(((), snap.identity.clone())))
            .expect("capture");
        snap.read_ticket = Some(ticket);
        let inv = store
            .inventory(route, &snap, NOW, &hex(60 + offset))
            .expect("inventory");
        let key = inv["grants"][0]["grantKey"].as_str().expect("grantKey").to_owned();

        let prep = store
            .prepare(route, &key, &caller(), &snap, NOW + 1_000, &hex(61 + offset))
            .expect("prepare");
        let token = prep["confirmationToken"].as_str().expect("token").to_owned();
        let attempt = hex(62 + offset);
        store
            .begin(route, &key, &caller(), &token, &snap, NOW + 2_000, &attempt)
            .expect("begin");

        let in_flight = store
            .reusable_claude_inventory_at(route, NOW + 2_500, 29_000)
            .expect("in-flight reuse check")
            .expect("in-flight attempt before finish still serves cached inventory");
        assert_eq!(in_flight["pendingAttempt"], attempt);

        let finished = store
            .finish(route, &attempt, outcome, None, NOW + 3_000, None)
            .expect("finish unconfirmed");
        assert_eq!(finished["outcome"], "claimed-unconfirmed");
        assert_eq!(finished["pending"], true);

        assert!(
            store
                .reusable_claude_inventory_at(route, NOW + 3_500, 29_000)
                .expect("post-finish reuse check")
                .is_none(),
            "finished unconfirmed claim ({route}) must refuse cached ok inventory reuse"
        );

        let ledger = store
            .ledger_inventory_at(route, NOW + 3_500, 29_000)
            .expect("ledger inventory after unconfirmed finish");
        assert_eq!(ledger["status"], "ledger");
        assert_eq!(ledger["grants"], serde_json::json!([]));
        assert_eq!(ledger["pendingAttempt"], attempt);
    }
}
