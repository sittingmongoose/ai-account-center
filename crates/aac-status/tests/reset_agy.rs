use aac_status::reset::{Identity, Outcome, Snapshot, Store, Write};
use aac_status::reset_agy::{PROVIDER, Read, snapshot};
use serde_json::{Value, json};
use std::path::PathBuf;

const NOW: i64 = 1_795_098_400_000;
const SENT: i64 = NOW + 500;
const EXPIRES: i64 = NOW + 86_400_000;
const LATER: i64 = SENT + 180_000;
const ROUTE: &str = "antigravity:profile:alpha";
const RESET: &str = "reset-invented-one";

struct Ledger {
    _root: tempfile::TempDir,
    db: PathBuf,
    store: Store,
    turn: u32,
}

fn entry(left: u64) -> Value {
    json!({"resetId": RESET, "label": "Invented weekly reset", "remaining": left, "claimable": true,
           "buckets": ["weekly"], "expiresAtMs": EXPIRES})
}

fn answer(resets: &[Value]) -> Value {
    let status = if resets.is_empty() { "no_list" } else { "ok" };
    json!({"status": status, "resets": resets, "windows": [{"key": "weekly", "usedPercent": 75.0}]})
}

fn identity(account: &str, profile: &str) -> Identity {
    Identity {
        provider: PROVIDER.into(),
        account: account.into(),
        organization: String::new(),
        profile: profile.into(),
        host: "ubuntu".into(),
    }
}

impl Ledger {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let db = root.path().join("claims.sqlite");
        let store = Store::open(&db).unwrap();
        Self {
            _root: root,
            db,
            store,
            turn: 0,
        }
    }

    fn restart(&mut self) {
        self.store = Store::open(&self.db).unwrap();
    }

    fn fresh_word(&mut self) -> String {
        self.turn += 1;
        format!("{:064x}", self.turn)
    }

    fn read_as(&mut self, route: &str, who: &Identity, at: i64, resets: &[Value]) -> Snapshot {
        let (_, ticket) = self
            .store
            .capture_identity_read(route, || Ok(((), who.clone())))
            .unwrap();
        snapshot(
            Read {
                answer: &answer(resets),
                identity: who.clone(),
                credential: "invented-fingerprint",
                account_label: "Invented account".into(),
                ticket,
                observed_at_ms: at,
            },
            |_| "Weekly limit".into(),
        )
        .unwrap()
    }

    fn read(&mut self, at: i64, resets: &[Value]) -> Snapshot {
        self.read_as(ROUTE, &identity("account-one", "alpha"), at, resets)
    }

    fn inventory(&mut self, at: i64, resets: &[Value]) -> Value {
        let seen = self.read(at, resets);
        let entropy = self.fresh_word();
        self.store.inventory(ROUTE, &seen, at, &entropy).unwrap()
    }

    fn reserve(&mut self, resets: &[Value]) -> (String, Write) {
        let shown = self.inventory(NOW, resets);
        let key = shown["grants"][0]["grantKey"].as_str().unwrap().to_owned();
        let token = self.fresh_word();
        let seen = self.read(NOW, resets);
        self.store.prepare(ROUTE, &key, "local", &seen, NOW, &token).unwrap();
        let attempt = self.fresh_word();
        let seen = self.read(NOW, resets);
        let write = self
            .store
            .begin(ROUTE, &key, "local", &token, &seen, NOW, &attempt)
            .unwrap();
        (attempt, write)
    }

    fn sent(&mut self, resets: &[Value]) -> String {
        let (attempt, write) = self.reserve(resets);
        self.store.mark_send(&as_sent(&attempt, &write), SENT).unwrap();
        attempt
    }

    fn check(&mut self, attempt: &str, at: i64, resets: &[Value]) -> Value {
        let seen = self.read(at, resets);
        self.store.check(ROUTE, attempt, &seen, at).unwrap()
    }
}

fn as_sent(attempt: &str, write: &Write) -> Value {
    json!({"method": write.method, "body": write.body, "attemptKey": attempt, "routeAccount": ROUTE,
           "identity": write.identity, "sourceBinding": write.source_binding})
}

fn stands(result: &Value) -> (&str, bool) {
    (
        result["outcome"].as_str().unwrap(),
        result["pending"].as_bool().unwrap(),
    )
}

const OPEN: (&str, bool) = ("claimed-unconfirmed", true);

#[test]
fn a_reset_is_shown_with_googles_name_its_limits_its_count_and_a_reason_in_words() {
    let mut ledger = Ledger::new();
    let low = json!({"resetId": "reset-two", "remaining": 1, "claimable": false, "buckets": [],
                     "reason": "usage-below-threshold"});
    let manager = json!({"resetId": "reset-three", "remaining": 1, "claimable": false, "buckets": [],
                         "reason": "plan-manager-only"});
    let silent = json!({"resetId": "reset-four", "remaining": 1, "claimable": false, "buckets": []});
    let shown = ledger.inventory(NOW, &[entry(2), low, manager, silent]);
    let grants = shown["grants"].as_array().unwrap();
    assert_eq!(grants[0]["label"], "Invented weekly reset");
    assert_eq!(grants[0]["refills"], "Weekly limit");
    assert_eq!(grants[0]["resetsLeft"], 2);
    assert_eq!(grants[0]["expiresAtMs"], EXPIRES);
    assert_eq!(grants[0]["claimable"], true);
    assert_eq!(grants[1]["label"], "Banked reset");
    let reasons: Vec<_> = grants[1..]
        .iter()
        .map(|grant| (grant["claimable"].clone(), grant["claimBlockedReason"].clone()))
        .collect();
    assert_eq!(
        reasons,
        [
            (json!(false), json!("usage-below-threshold")),
            (json!(false), json!("plan-manager-only")),
            (json!(false), json!("grant-unavailable")),
        ]
    );
    assert!(!shown.to_string().contains(RESET), "the provider's id left the ledger");
}

#[test]
fn the_send_carries_exactly_the_confirmed_entry_and_one_request_id_and_goes_out_once() {
    let mut ledger = Ledger::new();
    let (attempt, write) = ledger.reserve(&[entry(2)]);
    assert_eq!(
        write.body,
        json!({"resetId": RESET, "left": 2, "expiresAtMs": EXPIRES, "requestId": attempt})
    );
    let exact = as_sent(&attempt, &write);
    for (field, value) in [("left", json!(1)), ("resetId", json!("reset-two"))] {
        let mut other = exact.clone();
        other["body"][field] = value;
        assert_eq!(ledger.store.mark_send(&other, SENT), Err("grant-changed"));
    }
    assert_eq!(ledger.store.mark_send(&exact, SENT), Ok(()));
    ledger.restart();
    assert_eq!(ledger.store.mark_send(&exact, SENT), Err("already-sent"));
}

#[test]
fn two_profiles_of_one_account_share_the_lock_and_another_account_does_not() {
    let mut ledger = Ledger::new();
    let attempt = ledger.sent(&[entry(2)]);
    let mut gate = |route: &str, who: &Identity| {
        let seen = ledger.read_as(route, who, NOW, &[entry(2)]);
        let entropy = ledger.fresh_word();
        let shown = ledger.store.inventory(route, &seen, NOW, &entropy).unwrap();
        let key = shown["grants"][0]["grantKey"].as_str().unwrap().to_owned();
        ledger.store.gate(route, &key, NOW, true)
    };
    assert_eq!(
        gate("antigravity:profile:beta", &identity("account-one", "beta")),
        Err("check-again-required")
    );
    assert_eq!(
        gate("antigravity:profile:gamma", &identity("account-two", "gamma")),
        Ok(())
    );
    assert_eq!(stands(&ledger.check(&attempt, SENT + 1, &[entry(2)])), OPEN);
}

#[test]
fn a_claim_is_confirmed_by_one_less_or_by_gone_after_googles_yes() {
    for (left, outcome, after, result) in [
        (2, Outcome::Reset, vec![entry(1)], ("claimed", false)),
        (2, Outcome::Ambiguous, vec![entry(1)], ("claimed", false)),
        (1, Outcome::Reset, vec![], ("claimed", false)),
        (1, Outcome::Ambiguous, vec![], OPEN),
        (2, Outcome::Reset, vec![entry(2)], OPEN),
        (3, Outcome::Reset, vec![entry(1)], OPEN),
    ] {
        let mut ledger = Ledger::new();
        let attempt = ledger.sent(&[entry(left)]);
        let seen = ledger.read(SENT + 1_000, &after);
        let finished = ledger
            .store
            .finish(ROUTE, &attempt, outcome, Some(&seen), SENT + 1_000, None)
            .unwrap();
        assert_eq!(stands(&finished), result, "{left} left, then {after:?}");
    }
}

#[test]
fn a_read_from_before_the_send_or_of_another_account_proves_nothing() {
    let mut ledger = Ledger::new();
    let attempt = ledger.sent(&[entry(2)]);
    assert_eq!(stands(&ledger.check(&attempt, SENT - 1, &[entry(1)])), OPEN);
    let mut other = ledger.read(SENT + 1, &[entry(1)]);
    other.identity.account = "account-two".into();
    let checked = ledger.store.check(ROUTE, &attempt, &other, SENT + 1).unwrap();
    assert_eq!(stands(&checked), OPEN);
    assert_eq!(
        stands(&ledger.check(&attempt, SENT + 1, &[entry(1)])),
        ("claimed", false)
    );
}

#[test]
fn a_lost_answer_survives_a_restart_and_closes_as_not_applied_only_after_three_minutes() {
    let mut ledger = Ledger::new();
    let attempt = ledger.sent(&[entry(2)]);
    ledger.restart();
    let shown = ledger.inventory(SENT + 1_000, &[entry(2)]);
    assert_eq!(shown["pendingAttempt"], json!(attempt));
    let key = shown["grants"][0]["grantKey"].as_str().unwrap().to_owned();
    assert_eq!(
        ledger.store.gate(ROUTE, &key, SENT + 1_000, true),
        Err("check-again-required")
    );
    assert_eq!(stands(&ledger.check(&attempt, LATER - 1, &[entry(2)])), OPEN);
    assert_eq!(
        stands(&ledger.check(&attempt, LATER, &[entry(2)])),
        ("not-applied", false)
    );
    assert_eq!(ledger.store.gate(ROUTE, &key, LATER, true), Ok(()));
}

#[test]
fn a_claim_that_stopped_before_its_send_was_marked_settles_the_same_way() {
    let mut ledger = Ledger::new();
    let (attempt, _) = ledger.reserve(&[entry(2)]);
    ledger.restart();
    assert_eq!(
        stands(&ledger.check(&attempt, NOW + 180_000, &[entry(2)])),
        ("not-applied", false)
    );
}

#[test]
fn a_lost_answer_whose_entry_is_gone_closes_after_two_late_reads() {
    let mut ledger = Ledger::new();
    let attempt = ledger.sent(&[entry(1)]);
    assert_eq!(stands(&ledger.check(&attempt, LATER - 2, &[])), OPEN);
    assert_eq!(stands(&ledger.check(&attempt, LATER - 1, &[])), OPEN);
    assert_eq!(stands(&ledger.check(&attempt, LATER, &[])), OPEN);
    ledger.restart();
    let closed = ledger.check(&attempt, LATER + 1_000, &[]);
    assert_eq!(stands(&closed), ("already-used", false));
    assert_eq!(closed["answerLost"], true);
    let shown = ledger.inventory(LATER + 2_000, &[entry(1)]);
    assert_eq!(shown["pendingAttempt"], Value::Null);
    let key = shown["grants"][0]["grantKey"].as_str().unwrap().to_owned();
    assert_eq!(ledger.store.gate(ROUTE, &key, LATER + 2_000, true), Ok(()));
    let history = ledger.store.history(ROUTE).unwrap();
    let kept: Vec<_> = history
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["event"] == "verification")
        .map(|event| event["details"]["providerOutcome"].clone())
        .collect();
    assert_eq!(kept.len(), 4, "{history}");
    assert!(kept.iter().all(|outcome| *outcome == kept[0]), "{history}");
}

#[test]
fn an_entry_first_missed_after_its_expiry_closes_as_expired() {
    let mut ledger = Ledger::new();
    let attempt = ledger.sent(&[entry(1)]);
    assert_eq!(stands(&ledger.check(&attempt, EXPIRES, &[])), OPEN);
    let closed = ledger.check(&attempt, EXPIRES + 1_000, &[]);
    assert_eq!(stands(&closed), ("no-credit", false));
    assert_eq!(closed["answerLost"], true);
}

#[test]
fn one_read_checked_twice_is_still_one_read_and_a_returned_entry_is_not_gone() {
    let mut ledger = Ledger::new();
    let attempt = ledger.sent(&[entry(1)]);
    let gone = ledger.read(LATER, &[]);
    for _ in 0..2 {
        let checked = ledger.store.check(ROUTE, &attempt, &gone, LATER).unwrap();
        assert_eq!(stands(&checked), OPEN);
    }
    assert_eq!(
        stands(&ledger.check(&attempt, LATER + 1_000, &[entry(1)])),
        ("not-applied", false)
    );
}

#[test]
fn an_unreadable_or_failed_list_is_no_snapshot_at_all() {
    let mut ledger = Ledger::new();
    for (answer, reason) in [
        (
            json!({"status": "unavailable", "reason": "shape"}),
            "inventory-unavailable",
        ),
        (json!({"status": "unavailable", "reason": "busy"}), "already-running"),
        (json!({"status": "unavailable", "reason": "no-agy"}), "agy-too-old"),
        (json!({"status": "ok"}), "inventory-unavailable"),
        (
            json!({"status": "ok", "resets": [{"resetId": "one"}]}),
            "inventory-unavailable",
        ),
    ] {
        let who = identity("account-one", "alpha");
        let (_, ticket) = ledger
            .store
            .capture_identity_read(ROUTE, || Ok(((), who.clone())))
            .unwrap();
        let read = Read {
            answer: &answer,
            identity: who,
            credential: "invented-fingerprint",
            account_label: String::new(),
            ticket,
            observed_at_ms: NOW,
        };
        assert_eq!(snapshot(read, |_| String::new()).err(), Some(reason), "{answer}");
    }
}

#[test]
fn a_changed_entry_is_refused_between_the_confirmation_and_the_claim() {
    for changed in [
        entry(3),
        json!({"resetId": RESET, "label": "Invented weekly reset", "remaining": 2, "claimable": true,
               "buckets": ["weekly"], "expiresAtMs": EXPIRES + 1}),
    ] {
        let mut ledger = Ledger::new();
        let shown = ledger.inventory(NOW, &[entry(2)]);
        let key = shown["grants"][0]["grantKey"].as_str().unwrap().to_owned();
        let token = ledger.fresh_word();
        let seen = ledger.read(NOW, &[entry(2)]);
        ledger.store.prepare(ROUTE, &key, "local", &seen, NOW, &token).unwrap();
        let seen = ledger.read(NOW, &[changed]);
        let attempt = ledger.fresh_word();
        assert!(
            ledger
                .store
                .begin(ROUTE, &key, "local", &token, &seen, NOW, &attempt)
                .is_err()
        );
    }
}
