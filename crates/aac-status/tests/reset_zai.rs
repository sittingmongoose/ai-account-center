use aac_status::reset::{Identity, Snapshot};
use aac_status::reset_rules::rules;
use aac_status::reset_zai::{AmbientReading, AmbientWindow, PackList, apply_quota, seen_use};
use serde_json::{Value, json};

const NOW: i64 = 1_795_098_400_000;
const RESET: i64 = 1_795_700_000_000;

fn list() -> Value {
    json!({"success":true,"code":200,"data":{
        "targetType":"PERSONAL","customerId":123,"organizationId":"org-1","projectId":"project-1",
        "weekResets":[{"recordId":9_007_199_254_740_993u64,"grantType":"GLOBAL",
            "expireTime":"2026-12-22 08:00:00","available":true}],
        "fiveHourResets":[{"recordId":42,"grantType":"GLOBAL","available":false,"resetType":"HOUR"}]
    }})
}

fn snapshot(packs: &Value, weekly: f64) -> Snapshot {
    let list = PackList::parse(packs).unwrap();
    let mut snap = list.snapshot("slot", "nas1", "hash".into(), NOW);
    apply_quota(
        &mut snap,
        &json!({"success":true,"data":{"limits":[
            {"type":"TOKENS_LIMIT","unit":3,"number":5,"percentage":1},
            {"type":"TOKENS_LIMIT","unit":6,"number":1,"percentage":weekly,"nextResetTime":RESET},
            {"type":"TIME_LIMIT","unit":5,"number":1,"percentage":44}
        ]}}),
    )
    .unwrap();
    snap
}

#[test]
fn list_is_exact_and_complete_and_expiry_is_china_time() {
    let mut packs = list();
    let snap = snapshot(&packs, 97.);
    assert_eq!(
        snap.identity,
        Identity {
            provider: "zai".into(),
            account: "123".into(),
            organization: "org-1".into(),
            profile: "slot".into(),
            host: "nas1".into()
        }
    );
    assert_eq!(snap.grants[0].expires_at_ms, Some(1_797_897_600_000));
    assert_eq!(snap.grants[0].left, 1);
    assert!(snap.grants[0].usable);
    assert_eq!(snap.grants[1].kind, "unknown");
    assert_eq!(snap.grants[1].words.as_deref(), Some("HOUR"));
    assert!(!snap.grants[1].usable);
    assert_eq!(snap.windows["five_hour"], 1.);
    assert_eq!(snap.windows["seven_day"], 97.);
    assert_eq!(snap.windows["monthly_time"], 44.);
    assert_eq!(snap.weekly_reset_at_ms, Some(RESET));
    assert!(!snap.grants[0].clears.iter().any(|key| key == "monthly_time"));

    packs["data"]["weekResets"][0]["expireTime"] = json!("2026-11-01 08:00:00");
    assert_eq!(snapshot(&packs, 97.).grants[0].left, 0);
    packs["data"]["weekResets"][0]["resetType"] = json!("FUTURE");
    assert_eq!(snapshot(&packs, 97.).grants[0].kind, "unknown");
    packs["data"]["weekResets"][0]["available"] = Value::Null;
    assert!(PackList::parse(&packs).is_err());
    packs["data"]["weekResets"] = json!(vec![list()["data"]["weekResets"][0].clone(); 101]);
    assert!(PackList::parse(&packs).is_err());
    packs = list();
    packs["data"].as_object_mut().unwrap().remove("fiveHourResets");
    assert!(PackList::parse(&packs).is_err());
    packs = list();
    packs["success"] = json!(false);
    assert!(PackList::parse(&packs).is_err());
}

#[test]
fn rules_preserve_numeric_id_and_confirm_with_exact_spend_and_weekly_drop() {
    let before = snapshot(&list(), 97.);
    let g = &before.grants[0];
    let rule = rules("zai").unwrap();
    let attempt = "0123456789abcdef".repeat(4);
    let (_, body) = rule.write(&before, g, &attempt).unwrap();
    assert_eq!(
        body,
        json!({"targetType":"PERSONAL","resetType":"WEEK","recordId":9007199254740993u64,
        "grantType":"GLOBAL","requestId":"01234567-89ab-4def-8123-456789abcdef"})
    );
    assert_eq!(rule.blocked(&before, g), None);
    let zero = snapshot(&list(), 0.);
    assert_eq!(rule.blocked(&zero, &zero.grants[0]), Some("no-weekly-usage"));
    let mut no_window = before.clone();
    no_window.windows.remove("seven_day");
    assert_eq!(
        rule.blocked(&no_window, &no_window.grants[0]),
        Some("refill-windows-unconfirmed")
    );
    let mut no_variant = before.clone();
    no_variant.grants[0].variant = None;
    assert_eq!(
        rule.blocked(&no_variant, &no_variant.grants[0]),
        Some("exact-grant-unavailable")
    );
    let mut bad_id = before.clone();
    bad_id.grants[0].id = Some("not-a-number".into());
    assert_eq!(
        rule.blocked(&bad_id, &bad_id.grants[0]),
        Some("exact-grant-unavailable")
    );
    let mut gone = list();
    gone["data"]["weekResets"] = json!([]);
    assert!(rule.verify(&before, g, &snapshot(&gone, 0.), false));
    assert!(!rule.verify(&before, g, &snapshot(&gone, 97.), true));
    assert!(!rule.verify(&before, g, &zero, true));
    let mut unavailable = list();
    unavailable["data"]["weekResets"][0]["available"] = json!(false);
    assert!(rule.verify(&before, g, &snapshot(&unavailable, 0.), false));
    assert!(!rule.unspent(&before, g, &before, 119_999));
    assert!(rule.unspent(&before, g, &before, 120_000));
    assert!(!rule.unspent(&before, g, &snapshot(&gone, 97.), 120_000));
}

fn private_root() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    root
}

const ROUTE: &str = "zai:acct:00000001";
const SENT: i64 = NOW + 500;

fn capture(store: &mut aac_status::reset::Store, at: i64, mut snap: Snapshot) -> Snapshot {
    let (_, ticket) = store.capture_read(ROUTE, || Ok(())).unwrap();
    store.bind_zai_read(ROUTE, &ticket, &snap.identity).unwrap();
    snap.read_ticket = Some(ticket);
    snap.observed_at_ms = at;
    snap
}

fn fixture_attempt(store: &mut aac_status::reset::Store) -> (Snapshot, String, String) {
    let before = capture(store, NOW, snapshot(&list(), 97.));
    let inv = store.inventory(ROUTE, &before, NOW, &"a".repeat(64)).unwrap();
    assert_eq!(inv["grants"][0]["claimable"], true);
    assert!(inv["grants"][0]["claimBlockedReason"].is_null());
    assert_eq!(inv["grants"][1]["claimable"], false);
    let mut remote = capture(store, NOW, snapshot(&list(), 97.));
    remote.executor_ready = false;
    let remote_inv = store.inventory(ROUTE, &remote, NOW, &"e".repeat(64)).unwrap();
    assert_eq!(remote_inv["grants"][0]["claimable"], false);
    assert_eq!(
        remote_inv["grants"][0]["claimBlockedReason"],
        "credential-host-unavailable"
    );
    let before = capture(store, NOW, snapshot(&list(), 97.));
    let inv = store.inventory(ROUTE, &before, NOW, &"f".repeat(64)).unwrap();
    let key = inv["grants"][0]["grantKey"].as_str().unwrap();
    let token = "b".repeat(64);
    let prepared = store.prepare(ROUTE, key, "local", &before, NOW, &token).unwrap();
    assert_eq!(prepared["confirmationToken"], token);
    let attempt = "c".repeat(64);
    let reserved = store
        .begin(ROUTE, key, "local", &token, &before, NOW, &attempt)
        .unwrap();
    let write = json!({
        "method": reserved.method,
        "body": reserved.body,
        "attemptKey": attempt,
        "routeAccount": ROUTE,
        "identity": reserved.identity,
        "sourceBinding": reserved.source_binding,
    });
    let mut wrong = write.clone();
    wrong["body"]["grantType"] = json!("OTHER");
    assert_eq!(store.mark_zai_send(&wrong, SENT), Err("grant-changed"));
    store.mark_zai_send(&write, SENT).unwrap();
    assert!(store.mark_zai_send(&write, SENT).is_err());
    (before, key.to_string(), attempt)
}

#[test]
fn applying_a_lost_answer_unlock_requires_a_current_same_key_read_started_two_minutes_later() {
    use aac_status::reset::{Outcome, Store};
    let root = private_root();
    let db = root.path().join("claims.sqlite");
    let mut store = Store::open(&db).unwrap();
    let (before, key, attempt) = fixture_attempt(&mut store);
    let route2 = "zai:acct:00000002";
    let mut alias = before.clone();
    alias.identity.profile = "slot2".into();
    alias.source_binding = "second-key".into();
    let (_, ticket) = store.capture_read(route2, || Ok(())).unwrap();
    store.bind_zai_read(route2, &ticket, &alias.identity).unwrap();
    alias.read_ticket = Some(ticket);
    let inv = store.inventory(route2, &alias, NOW, &"d".repeat(64)).unwrap();
    let alias_key = inv["grants"][0]["grantKey"].as_str().unwrap();
    assert_eq!(store.gate(route2, alias_key, NOW, false), Err("check-again-required"));
    let pending = |result: Value| {
        assert_eq!(result["pending"], true);
        assert_eq!(result["outcome"], "claimed-unconfirmed");
    };
    pending(
        store
            .finish(ROUTE, &attempt, Outcome::Ambiguous, None, SENT + 100, None)
            .unwrap(),
    );

    let early = capture(&mut store, SENT + 119_999, before.clone());
    pending(store.check(ROUTE, &attempt, &early, SENT + 120_050).unwrap());
    let mut different_pack = before.clone();
    different_pack.grants[0].id = Some("55".into());
    let wrong = capture(&mut store, SENT + 120_000, different_pack);
    pending(store.check(ROUTE, &attempt, &wrong, SENT + 120_050).unwrap());
    let mut changed_week = before.clone();
    changed_week.weekly_reset_at_ms = Some(RESET + 1);
    let wrong = capture(&mut store, SENT + 120_000, changed_week);
    pending(store.check(ROUTE, &attempt, &wrong, SENT + 120_050).unwrap());
    let mut wrong_binding = before.clone();
    wrong_binding.source_binding = "replacement".into();
    let wrong = capture(&mut store, SENT + 120_000, wrong_binding);
    pending(store.check(ROUTE, &attempt, &wrong, SENT + 120_050).unwrap());
    let stale = capture(&mut store, SENT + 120_000, before.clone());
    let valid = capture(&mut store, SENT + 120_000, before);
    pending(store.check(ROUTE, &attempt, &stale, SENT + 120_050).unwrap());
    assert_eq!(
        store.gate(ROUTE, &key, SENT + 120_050, false),
        Err("check-again-required")
    );
    let result = store.check(ROUTE, &attempt, &valid, SENT + 120_050).unwrap();
    assert_eq!(result["outcome"], "not-applied");
    assert_eq!(result["pending"], false);
    assert!(store.gate(ROUTE, &key, SENT + 120_050, false).is_ok());
}

#[test]
fn settle_requires_new_ticket_same_customer_and_key_and_weekly_drop() {
    use aac_status::reset::{Outcome, Store};
    let root = private_root();
    let db = root.path().join("claims.sqlite");
    let mut store = Store::open(&db).unwrap();
    let (before, _, attempt) = fixture_attempt(&mut store);
    let mut gone = list();
    gone["data"]["weekResets"] = json!([]);
    let mut drop = snapshot(&gone, 0.);
    drop.observed_at_ms = SENT + 1;
    drop.read_ticket.clone_from(&before.read_ticket);
    let attempt_finish = |s: &mut Store, after: &Snapshot| {
        s.finish(ROUTE, &attempt, Outcome::Ambiguous, Some(after), SENT + 60_000, None)
            .unwrap()
    };
    assert_eq!(attempt_finish(&mut store, &drop)["outcome"], "claimed-unconfirmed");
    let mut wrong_key = drop.clone();
    wrong_key.source_binding = "replacement".into();
    let wrong_key = capture(&mut store, SENT + 55_000, wrong_key);
    assert_eq!(attempt_finish(&mut store, &wrong_key)["outcome"], "claimed-unconfirmed");
    let stale = capture(&mut store, SENT + 1, drop.clone());
    assert_eq!(attempt_finish(&mut store, &stale)["outcome"], "claimed-unconfirmed");
    let mut wrong_customer = drop.clone();
    wrong_customer.identity.account = "other".into();
    let wrong_customer = capture(&mut store, SENT + 55_000, wrong_customer);
    assert_eq!(
        attempt_finish(&mut store, &wrong_customer)["outcome"],
        "claimed-unconfirmed"
    );
    let exact = capture(&mut store, SENT + 55_001, drop);
    let result = attempt_finish(&mut store, &exact);
    assert_eq!(result["outcome"], "claimed");
    assert_eq!(result["weeklyResetAtMs"], RESET);
    assert_eq!(result["providerSuccess"], false);
}

#[test]
fn provider_admission_matches_the_table() {
    use aac_status::reset::Store;
    let root = private_root();
    let mut store = Store::open(&root.path().join("claims.sqlite")).unwrap();
    for (i, (provider, kind, claimable)) in [
        ("claude", "weekly", true),
        ("codex", "banked", true),
        ("zai", "weekly", true),
        ("qwen", "weekly", false),
        ("antigravity", "weekly", false),
    ]
    .into_iter()
    .enumerate()
    {
        let route = format!("{provider}:fixture");
        let mut snap = snapshot(&list(), 97.);
        snap.identity.provider = provider.into();
        snap.grants[0].kind = kind.into();
        snap.grants.truncate(1);
        let (_, ticket) = store.capture_read(&route, || Ok(())).unwrap();
        snap.read_ticket = Some(ticket);
        let entropy = format!("{i:064x}");
        let inv = store.inventory(&route, &snap, NOW, &entropy);
        if provider == "antigravity" {
            assert_eq!(inv, Err("shape"));
            continue;
        }
        assert_eq!(inv.unwrap()["grants"][0]["claimable"], claimable);
        assert_eq!(
            rules(provider).is_some_and(|r| r.write(&snap, &snap.grants[0], &entropy).is_ok()),
            provider != "qwen"
        );
    }
}

#[test]
fn provider_answers_keep_their_holds_and_success() {
    use aac_status::reset::{Outcome, Store};
    for (outcome, expected) in [
        (Outcome::RateLimited, "rate-limited"),
        (Outcome::Reset, "claimed-unconfirmed"),
    ] {
        let root = private_root();
        let db = root.path().join("claims.sqlite");
        let mut store = Store::open(&db).unwrap();
        let (before, key, attempt) = fixture_attempt(&mut store);
        let result = store
            .finish(ROUTE, &attempt, outcome, None, SENT + 1, Some(18_000))
            .unwrap();
        assert_eq!(result["outcome"], expected);
        if matches!(outcome, Outcome::RateLimited) {
            assert_eq!(store.gate(ROUTE, &key, SENT + 18_000, false), Err("cooldown"));
            assert!(store.gate(ROUTE, &key, SENT + 18_001, false).is_ok());
        } else {
            let late = capture(&mut store, SENT + 120_000, before);
            let result = store.check(ROUTE, &attempt, &late, SENT + 120_001).unwrap();
            assert_eq!(result["outcome"], "claimed-unconfirmed");
            assert_eq!(result["providerSuccess"], true);
        }
    }
}

fn claimed_store() -> (tempfile::TempDir, aac_status::reset::Store, Snapshot) {
    use aac_status::reset::Store;
    let root = private_root();
    let mut store = Store::open(&root.path().join("claims.sqlite")).unwrap();
    let (before, _, attempt) = fixture_attempt(&mut store);
    let mut gone = list();
    gone["data"]["weekResets"] = json!([]);
    let mut drop = snapshot(&gone, 0.);
    drop.observed_at_ms = SENT + 1;
    let exact = capture(&mut store, SENT + 55_001, drop);
    let result = store
        .finish(
            ROUTE,
            &attempt,
            aac_status::reset::Outcome::Ambiguous,
            Some(&exact),
            SENT + 60_000,
            None,
        )
        .unwrap();
    assert_eq!(result["outcome"], "claimed");
    (root, store, before)
}

fn weekly_rows(inv: &Value) -> Vec<&Value> {
    inv["grants"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|g| g["kind"] == "weekly")
        .collect()
}

#[test]
fn a_claimed_zai_pack_stays_listed_as_used_with_its_recorded_claim_time() {
    let (_root, mut store, before) = claimed_store();
    let mut empty = list();
    empty["data"]["weekResets"] = json!([]);
    let after = capture(&mut store, SENT + 61_000, snapshot(&empty, 0.));
    let inv = store.inventory(ROUTE, &after, SENT + 61_000, &"9".repeat(64)).unwrap();
    let weekly = weekly_rows(&inv);
    assert_eq!(weekly.len(), 1, "{inv}");
    assert_eq!(weekly[0]["resetsLeft"], 0);
    assert_eq!(weekly[0]["claimable"], false);
    assert_eq!(weekly[0]["lastUsedAtMs"], NOW);
    assert_eq!(weekly[0]["lastUsedSource"], "claim");
    assert_eq!(weekly[0]["label"], "Weekly reset pack");

    let mut listed_used = list();
    listed_used["data"]["weekResets"][0]["available"] = json!(false);
    let after = capture(&mut store, SENT + 62_000, snapshot(&listed_used, 0.));
    let inv = store.inventory(ROUTE, &after, SENT + 62_000, &"8".repeat(64)).unwrap();
    let weekly = weekly_rows(&inv);
    assert_eq!(weekly.len(), 1, "{inv}");
    assert_eq!(weekly[0]["resetsLeft"], 0);
    assert_eq!(weekly[0]["lastUsedAtMs"], NOW);
    assert_eq!(weekly[0]["lastUsedSource"], "claim");

    let before = capture(&mut store, SENT + 63_000, before);
    let inv = store.inventory(ROUTE, &before, SENT + 63_000, &"7".repeat(64)).unwrap();
    assert!(weekly_rows(&inv).iter().all(|g| g["lastUsedAtMs"].is_null()));
}

const PRESS: i64 = 1_764_963_010_000;
const OLD_RESET: i64 = 1_765_375_366_000;
const NEW_RESET: i64 = 1_765_567_810_000;
const BEFORE: i64 = PRESS - 37_000;
const AFTER: i64 = PRESS + 23_000;
const EXPIRY: i64 = 1_767_400_000_000;

fn reading(at: i64, plan: &str, weekly: f64, reset: i64, left: f64, total: f64, expiry: Option<i64>) -> AmbientReading {
    AmbientReading {
        sampled_at_ms: at,
        plan: Some(plan.into()),
        windows: vec![
            AmbientWindow {
                key: "tokens-6-1".into(),
                used_pct: Some(weekly),
                reset_at_ms: Some(reset),
                expires_at_ms: None,
                remaining: None,
                limit: None,
            },
            AmbientWindow {
                key: "reset-packs-weekly".into(),
                used_pct: None,
                reset_at_ms: None,
                expires_at_ms: expiry,
                remaining: Some(left),
                limit: Some(total),
            },
            AmbientWindow {
                key: "reset-packs-5h".into(),
                used_pct: None,
                reset_at_ms: None,
                expires_at_ms: None,
                remaining: Some(0.),
                limit: Some(0.),
            },
        ],
    }
}

#[test]
fn a_seen_zai_pack_use_is_press_time_from_the_minute_reading_and_stays() {
    use aac_status::reset::Store;
    let root = private_root();
    let db = root.path().join("claims.sqlite");
    let before = reading(BEFORE, "pro", 85., OLD_RESET, 1., 1., Some(EXPIRY));
    let first_new = reading(AFTER, "pro", 0., NEW_RESET, 0., 0., None);
    let mut store = Store::open(&db).unwrap();
    assert!(store.observe_zai_reading(ROUTE, &before).unwrap().is_none());
    let mut incomplete = first_new.clone();
    incomplete.windows.retain(|w| w.key != "reset-packs-weekly");
    assert!(store.observe_zai_reading(ROUTE, &incomplete).unwrap().is_none());
    let seen = store
        .observe_zai_reading(ROUTE, &first_new)
        .unwrap()
        .expect("the press is seen");
    assert_eq!(seen.used_at_ms, PRESS);
    let rows = store.zai_used_inventory(ROUTE).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1, "{rows}");
    assert_eq!(rows[0]["kind"], "weekly");
    assert_eq!(rows[0]["lastUsedAtMs"], PRESS);
    assert_eq!(rows[0]["lastUsedSource"], "seen");

    let later = reading(AFTER + 60_000, "pro", 0., NEW_RESET, 0., 0., None);
    assert!(seen_use(&first_new, &later).is_none());
    for step in 1..5 {
        let next = reading(AFTER + step * 60_000, "pro", 0., NEW_RESET, 0., 0., None);
        assert!(store.observe_zai_reading(ROUTE, &next).unwrap().is_none());
        let rows = store.zai_used_inventory(ROUTE).unwrap();
        assert_eq!(rows.as_array().unwrap().len(), 1);
        assert_eq!(rows[0]["lastUsedAtMs"], PRESS);
    }
    let failed = AmbientReading {
        sampled_at_ms: AFTER + 6 * 60_000,
        plan: None,
        windows: vec![],
    };
    assert!(store.observe_zai_reading(ROUTE, &failed).unwrap().is_none());
    assert!(store.observe_zai_reading(ROUTE, &later).unwrap().is_none());
    drop(store);

    let mut reopened = Store::open(&db).unwrap();
    let rows = reopened.zai_used_inventory(ROUTE).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["lastUsedAtMs"], PRESS);
    assert_eq!(rows[0]["lastUsedSource"], "seen");

    let mut empty = list();
    empty["data"]["weekResets"] = json!([]);
    empty["data"]["fiveHourResets"] = json!([]);
    let snap = capture(&mut reopened, AFTER + 120_000, snapshot(&empty, 0.));
    let inv = reopened
        .inventory(ROUTE, &snap, AFTER + 120_000, &"7".repeat(64))
        .unwrap();
    let weekly = weekly_rows(&inv);
    assert_eq!(weekly.len(), 1, "{inv}");
    assert_eq!(weekly[0]["lastUsedAtMs"], PRESS);
    assert_eq!(weekly[0]["lastUsedSource"], "seen");
    let rows = reopened.zai_used_inventory(ROUTE).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1, "{rows}");
    assert_eq!(rows[0]["lastUsedAtMs"], PRESS);
}

#[test]
fn seen_use_needs_the_press_inside_the_old_week_and_one_pack_less_same_plan() {
    let before = reading(BEFORE, "pro", 80., OLD_RESET, 1., 1., Some(EXPIRY));
    let press = reading(AFTER, "pro", 0., NEW_RESET, 0., 0., None);
    assert_eq!(seen_use(&before, &press).map(|s| s.used_at_ms), Some(PRESS));

    let ordinary = reading(AFTER, "pro", 0., OLD_RESET + 7 * 86_400_000, 0., 0., None);
    assert!(seen_use(&before, &ordinary).is_none(), "ordinary weekly reset");
    let lower = reading(AFTER, "pro", 40., OLD_RESET, 0., 0., None);
    assert!(seen_use(&before, &lower).is_none(), "lower percentage, same week");
    let same_pct = reading(AFTER, "pro", 80., OLD_RESET, 0., 0., None);
    assert!(seen_use(&before, &same_pct).is_none(), "same week, same percentage");
    let plan = reading(AFTER, "max", 0., NEW_RESET, 0., 0., None);
    assert!(seen_use(&before, &plan).is_none(), "plan change");
    let unchanged = reading(AFTER, "pro", 0., NEW_RESET, 1., 1., Some(EXPIRY));
    assert!(seen_use(&before, &unchanged).is_none(), "pack count unchanged");
    let mut expired_before = before.clone();
    expired_before.windows[1].expires_at_ms = Some(PRESS + 5_000);
    assert!(seen_use(&expired_before, &press).is_none(), "expired pack");
    let mut no_packs = press.clone();
    no_packs.windows.retain(|w| w.key != "reset-packs-weekly");
    assert!(seen_use(&before, &no_packs).is_none(), "pack count unknown");
    let mut no_plan = before.clone();
    no_plan.plan = None;
    assert!(seen_use(&no_plan, &press).is_none(), "plan unknown");

    let hour_before = reading(PRESS - 3_600_000, "pro", 80., OLD_RESET, 1., 1., Some(EXPIRY));
    let hour_after = reading(PRESS + 1_800_000, "pro", 0., NEW_RESET, 0., 0., None);
    assert_eq!(seen_use(&hour_before, &hour_after).map(|s| s.used_at_ms), Some(PRESS));

    let near_end = PRESS + 2 * 86_400_000;
    let before_near = reading(PRESS - 60_000, "pro", 90., near_end, 1., 1., Some(EXPIRY));
    assert_eq!(seen_use(&before_near, &press).map(|s| s.used_at_ms), Some(PRESS));
    let two_packs = reading(PRESS - 60_000, "pro", 90., OLD_RESET, 2., 2., Some(EXPIRY));
    let one_left = reading(AFTER, "pro", 0., NEW_RESET, 1., 1., Some(EXPIRY));
    assert_eq!(seen_use(&two_packs, &one_left).map(|s| s.used_at_ms), Some(PRESS));
}

#[test]
fn a_use_claimed_through_aac_is_not_counted_again_as_seen() {
    let (_root, mut store, _) = claimed_store();
    let old_reset = NOW + 5 * 86_400_000;
    let new_reset = NOW + 10_000 + 7 * 86_400_000;
    let before = reading(NOW, "pro", 80., old_reset, 1., 1., Some(NOW + 30 * 86_400_000));
    let after = reading(SENT + 55_000, "pro", 0., new_reset, 0., 0., None);
    assert!(store.observe_zai_reading(ROUTE, &before).unwrap().is_none());
    assert!(store.observe_zai_reading(ROUTE, &after).unwrap().is_some());
    let rows = store.zai_used_inventory(ROUTE).unwrap();
    let weekly: Vec<_> = rows
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["kind"] == "weekly")
        .collect();
    assert_eq!(weekly.len(), 1, "{rows}");
    assert_eq!(weekly[0]["lastUsedSource"], "claim");
    assert_eq!(weekly[0]["lastUsedAtMs"], NOW);
}

#[test]
fn panel_readings_alone_never_make_a_seen_use() {
    use aac_status::reset::Store;
    let root = private_root();
    let mut store = Store::open(&root.path().join("claims.sqlite")).unwrap();
    let listed = capture(&mut store, NOW, snapshot(&list(), 100.));
    store.inventory(ROUTE, &listed, NOW, &"1".repeat(64)).unwrap();
    let mut gone = list();
    gone["data"]["weekResets"] = json!([]);
    let mut after = snapshot(&gone, 0.);
    after.weekly_reset_at_ms = Some(NOW + 23_000 + 7 * 86_400_000);
    let after = capture(&mut store, NOW + 23_000, after);
    let inv = store.inventory(ROUTE, &after, NOW + 23_000, &"2".repeat(64)).unwrap();
    assert!(weekly_rows(&inv).iter().all(|g| g["lastUsedAtMs"].is_null()), "{inv}");
    assert_eq!(store.zai_used_inventory(ROUTE).unwrap(), json!([]));
}

#[test]
fn only_the_newest_seen_line_is_kept_without_a_canonical_account() {
    use aac_status::reset::Store;
    let root = private_root();
    let mut store = Store::open(&root.path().join("claims.sqlite")).unwrap();
    let first_before = reading(BEFORE, "pro", 85., OLD_RESET, 1., 1., Some(EXPIRY));
    let first_after = reading(AFTER, "pro", 0., NEW_RESET, 0., 0., None);
    let regranted_at = PRESS + 3_600_000;
    let regranted = reading(regranted_at, "pro", 0., NEW_RESET, 1., 1., Some(EXPIRY));
    let second_press = regranted_at + 10_000;
    let second_reset = second_press + 7 * 86_400_000;
    let second_after = reading(regranted_at + 60_000, "pro", 0., second_reset, 0., 0., None);
    assert!(store.observe_zai_reading(ROUTE, &first_before).unwrap().is_none());
    assert!(store.observe_zai_reading(ROUTE, &first_after).unwrap().is_some());
    assert!(store.observe_zai_reading(ROUTE, &regranted).unwrap().is_none());
    let second = store
        .observe_zai_reading(ROUTE, &second_after)
        .unwrap()
        .expect("second use");
    assert_eq!(second.used_at_ms, second_press);
    let rows = store.zai_used_inventory(ROUTE).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1, "{rows}");
    assert_eq!(rows[0]["lastUsedAtMs"], second_press);
    assert_eq!(rows[0]["lastUsedSource"], "seen");
}

#[test]
fn used_rows_without_a_use_time_are_not_collapsed() {
    use aac_status::reset::Store;
    let root = private_root();
    let mut store = Store::open(&root.path().join("claims.sqlite")).unwrap();
    let mut snap = snapshot(&list(), 50.);
    snap.identity.provider = "codex".into();
    let mut first = snap.grants[0].clone();
    first.kind = "banked".into();
    first.id = Some("101".into());
    first.left = 0;
    first.usable = false;
    first.expires_at_ms = None;
    let mut second = first.clone();
    second.id = Some("102".into());
    let mut ready = first.clone();
    ready.id = Some("103".into());
    ready.left = 1;
    ready.usable = true;
    snap.grants = vec![first, second, ready];
    let route = "codex:fixture";
    let (_, ticket) = store.capture_read(route, || Ok(())).unwrap();
    snap.read_ticket = Some(ticket);
    let inv = store.inventory(route, &snap, NOW, &"6".repeat(64)).unwrap();
    let used: Vec<_> = inv["grants"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|grant| grant["resetsLeft"] == 0)
        .collect();
    assert_eq!(used.len(), 2, "{inv}");
    assert_eq!(inv["grants"].as_array().unwrap().len(), 3, "{inv}");
}

fn add_attempt(root: &std::path::Path, key: &str, pack: &str, outcome: &str, later_ms: i64) {
    let db = rusqlite::Connection::open(root.join("claims.sqlite")).unwrap();
    let n = db
        .execute(
            "INSERT INTO attempts SELECT ?1,account,target,before_json,json_set(grant_json,'$.id',?2),?3,0,created+?4,lock_key,0 FROM attempts ORDER BY rowid LIMIT 1",
            rusqlite::params![key, pack, outcome, later_ms],
        )
        .unwrap();
    assert_eq!(n, 1);
}

#[test]
fn only_the_newest_used_line_per_kind_is_kept() {
    let (root, mut store, _) = claimed_store();
    for (i, outcome) in [
        "claimed-unconfirmed",
        "not-applied",
        "no-credit",
        "already-used",
        "not-sent",
    ]
    .iter()
    .enumerate()
    {
        add_attempt(root.path(), &format!("k{i}"), &format!("10{i}"), outcome, 1_000);
    }
    for i in 0..5 {
        add_attempt(
            root.path(),
            &format!("ok{i}"),
            &format!("{}", 2000 + i),
            "claimed",
            1_000 + i * 1_000,
        );
    }
    let mut empty = list();
    empty["data"]["weekResets"] = json!([]);
    let after = capture(&mut store, SENT + 61_000, snapshot(&empty, 0.));
    let inv = store.inventory(ROUTE, &after, SENT + 61_000, &"4".repeat(64)).unwrap();
    let weekly = weekly_rows(&inv);
    assert_eq!(weekly.len(), 1, "{inv}");
    assert_eq!(weekly[0]["lastUsedAtMs"], NOW + 5_000);
    assert_eq!(weekly[0]["lastUsedSource"], "claim");
}
