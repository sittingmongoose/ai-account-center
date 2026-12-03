#![cfg(unix)]
mod support;
use aac_status::reset::{Grant, Identity, Outcome, Snapshot, Store, Write};
use aac_status::reset_source::{ReadContext, codex_read_with_binary, codex_with_binary};
use base64::Engine;
use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use support::ReadFixtures;

const ROUTE: &str = "codex:fixture";
const NOW: i64 = 1_000_000;

fn nonce(n: u8) -> String {
    format!("{n:064x}")
}
fn caller() -> String {
    format!("session:{}", nonce(20))
}
fn wall() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

struct Fixture {
    _dir: tempfile::TempDir,
    home: PathBuf,
    binary: PathBuf,
    db: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let home = dir.path().join("profile");
        std::fs::create_dir(&home).unwrap();
        let claims = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(
            json!({"email":"synthetic-principal","https://api.openai.com/auth":{"chatgpt_account_id":"synthetic-account"}})
                .to_string(),
        );
        std::fs::write(
            home.join("auth.json"),
            json!({"tokens":{"account_id":"synthetic-account","id_token":format!("e30.{claims}.fixture")}}).to_string(),
        )
        .unwrap();
        let binary = dir.path().join("fake-app-server");
        std::fs::write(
            &binary,
            r##"#!/usr/bin/python3
import json,os,sys
home=os.environ['CODEX_HOME']
path=os.path.join(home,'state.json')
def window(used,mins):
 w={'usedPercent':used}
 if mins is not None: w['windowDurationMins']=mins
 return w
for line in sys.stdin:
 r=json.loads(line)
 if 'id' not in r: continue
 method=r['method']
 st=json.load(open(path))
 if method=='initialize': result={}
 elif method=='account/read': result={'account':{'type':'chatgpt','email':'synthetic-principal'}}
 elif method=='account/rateLimits/read':
  status=st.get('status') or ('redeemed' if st['spent'] else 'available')
  result={'accountId':'synthetic-account',
   'rateLimits':{'primary':window(st['five'],st.get('fiveMins')),'secondary':window(st['week'],st.get('weekMins'))},
   'rateLimitResetCredits':{'availableCount':1 if status=='available' else 0,
    'credits':[{'id':'credit_a','resetType':'codexRateLimits','status':status}]}}
 elif method=='account/rateLimitResetCredit/consume':
  with open(os.path.join(home,'sent.jsonl'),'a') as f: f.write(json.dumps(r['params'])+'\n')
  if st['outcome']=='reset':
   st['spent']=True
   st.update(st.get('refill',{}))
   json.dump(st,open(path,'w'))
  result={'outcome':st['outcome']}
 else: result={}
 print(json.dumps({'id':r['id'],'result':result}),flush=True)
"##,
        )
        .unwrap();
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
        let db = dir.path().join("claims.sqlite");
        Self {
            _dir: dir,
            home,
            binary,
            db,
        }
    }
    fn state(&self, state: Value) {
        std::fs::write(self.home.join("state.json"), state.to_string()).unwrap();
    }
    fn read(&self) -> Snapshot {
        let context = ReadContext {
            db_path: &self.db,
            route_account: ROUTE,
        };
        let v = codex_read_with_binary(
            self.home.to_str().unwrap(),
            "exact-profile",
            "fixture-host",
            &self.binary,
            &context,
        )
        .unwrap();
        serde_json::from_value(v).unwrap()
    }
    fn send(&self, w: &Write) -> Value {
        let write = json!({"identity":w.identity,"sourceBinding":w.source_binding,"method":w.method,"body":w.body});
        codex_with_binary(
            self.home.to_str().unwrap(),
            "exact-profile",
            "fixture-host",
            Some(&write),
            &self.binary,
        )
        .unwrap()
    }
    fn sent(&self) -> Vec<Value> {
        let text = match std::fs::read_to_string(self.home.join("sent.jsonl")) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
            Err(e) => panic!("sent.jsonl: {e}"),
        };
        text.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }
    fn store(&self) -> Store {
        Store::open(&self.db).unwrap()
    }
}

fn reserve(f: &Fixture, s: &mut Store, attempt: &str) -> (Value, Write, Snapshot) {
    let inv = s.inventory(ROUTE, &f.read(), wall(), &nonce(1)).unwrap();
    let key = inv["grants"][0]["grantKey"].as_str().unwrap().to_owned();
    s.gate(ROUTE, &key, wall(), true).unwrap();
    let prepared = s.prepare(ROUTE, &key, &caller(), &f.read(), wall(), &nonce(2)).unwrap();
    s.gate(ROUTE, &key, wall(), false).unwrap();
    let token = prepared["confirmationToken"].as_str().unwrap().to_owned();
    let began = f.read();
    let write = s
        .begin(ROUTE, &key, &caller(), &token, &began, wall(), attempt)
        .unwrap();
    (inv, write, began)
}
fn verification(s: &Store) -> Value {
    s.history(ROUTE)
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .rfind(|e| e["event"] == "verification")
        .unwrap()
        .clone()
}

#[test]
fn a_codex_credit_is_claimable_at_partial_zero_and_full_usage() {
    for (five, week) in [(2.0, 60.0), (18.0, 18.0), (0.0, 0.0), (100.0, 20.0), (100.0, 100.0)] {
        let f = Fixture::new();
        f.state(json!({"five":five,"week":week,"fiveMins":300,"weekMins":10080,"spent":false,"outcome":"reset"}));
        let snap = f.read();
        assert_eq!(snap.grants[0].clears, ["five_hour", "seven_day"], "{five}/{week}");
        let mut s = f.store();
        let inv = s.inventory(ROUTE, &snap, wall(), &nonce(1)).unwrap();
        let g = &inv["grants"][0];
        assert_eq!(g["claimable"], true, "{five}/{week}: {g}");
        assert_eq!(g["claimBlockedReason"], Value::Null);
        assert_eq!(g["resetsLeft"], 1);
        let key = g["grantKey"].as_str().unwrap();
        let prepared = s.prepare(ROUTE, key, &caller(), &f.read(), wall(), &nonce(2)).unwrap();
        assert_eq!(
            prepared["usage"],
            json!([{"id":"five_hour","usedPercent":five},{"id":"seven_day","usedPercent":week}])
        );
        assert_eq!(prepared["grant"]["claimable"], true);
        assert!(f.sent().is_empty(), "prepare sends nothing");
    }
}

#[test]
fn a_consume_call_is_logged_before_sent_can_be_trusted() {
    let f = Fixture::new();
    f.state(json!({"five":2.0,"week":60.0,"fiveMins":300,"weekMins":10080,"spent":false,"outcome":"reset"}));
    let mut s = f.store();
    let (_, write, _) = reserve(&f, &mut s, &nonce(4));
    assert!(f.sent().is_empty(), "nothing is sent before the claim");
    let answer = f.send(&write);
    assert_eq!(answer["outcome"], "reset", "{answer}");
    assert_eq!(f.sent().len(), 1, "the consume call is logged");
}

#[test]
fn codex_windows_are_named_by_their_length_or_keep_their_position() {
    let f = Fixture::new();
    for (five_mins, week_mins, names) in [
        (json!(300), json!(10080), ["five_hour", "seven_day"]),
        (Value::Null, Value::Null, ["primary", "secondary"]),
        (json!(10080), json!(10080), ["secondary", "seven_day"]),
        (json!(43200), json!(10080), ["primary", "seven_day"]),
    ] {
        f.state(json!({"five":40,"week":60,"fiveMins":five_mins,"weekMins":week_mins,"spent":false,"outcome":"reset"}));
        let snap = f.read();
        let keys: Vec<&str> = snap.windows.keys().map(String::as_str).collect();
        assert_eq!(keys, names);
        assert_eq!(snap.grants[0].clears, names);
    }
}

#[test]
fn a_partial_usage_claim_is_confirmed_by_the_exact_credit_and_reports_only_windows_that_fell() {
    for (refill, fell) in [
        (json!({"week":0}), json!([{"id":"seven_day","usedPercent":0.0}])),
        (json!({}), json!([])),
        (
            json!({"five":30,"week":0}),
            json!([{"id":"seven_day","usedPercent":0.0}]),
        ),
    ] {
        let f = Fixture::new();
        f.state(
            json!({"five":2,"week":60,"fiveMins":300,"weekMins":10080,"spent":false,"outcome":"reset","refill":refill}),
        );
        let mut s = f.store();
        let attempt = nonce(3);
        let (_, write, _) = reserve(&f, &mut s, &attempt);
        assert_eq!(write.body, json!({"creditId":"credit_a","idempotencyKey":attempt}));
        assert_eq!(f.send(&write)["outcome"], "reset");
        let r = s
            .finish(ROUTE, &attempt, Outcome::Reset, Some(&f.read()), wall(), None)
            .unwrap();
        assert_eq!(r["outcome"], "claimed", "{refill}");
        assert_eq!(r["verification"], "confirmed");
        assert_eq!(r["pending"], false);
        assert_eq!(r["windows"], fell, "{refill}");
        assert_eq!(f.sent(), [json!({"creditId":"credit_a","idempotencyKey":attempt})]);
        let v = verification(&s);
        assert_eq!(v["outcome"], "claimed");
        assert_eq!(
            (v["details"]["beforeCount"].clone(), v["details"]["afterCount"].clone()),
            (json!(1), json!(0))
        );
        assert_eq!(v["details"]["beforeWindows"]["seven_day"], 60.0);
        assert!(!s.history(ROUTE).unwrap().to_string().contains("credit_a"));
    }
}

#[test]
fn nothing_to_reset_at_partial_usage_spends_nothing_and_says_so() {
    let f = Fixture::new();
    f.state(json!({"five":2,"week":60,"fiveMins":300,"weekMins":10080,"spent":false,"outcome":"nothingToReset"}));
    let mut s = f.store();
    let attempt = nonce(3);
    let (inv, write, _) = reserve(&f, &mut s, &attempt);
    assert_eq!(f.send(&write)["outcome"], "nothingToReset");
    let after = f.read();
    assert_eq!(after.grants[0].left, 1, "the credit is still there");
    let r = s
        .finish(ROUTE, &attempt, Outcome::Nothing, Some(&after), wall(), None)
        .unwrap();
    assert_eq!(r["outcome"], "nothing-to-reset");
    assert_eq!(r["pending"], false);
    assert_eq!(r["providerSuccess"], false);
    assert_eq!(r["windows"], json!([]));
    assert_eq!(s.pending(ROUTE, wall()).unwrap()["attemptKey"], Value::Null);
    let again = s.inventory(ROUTE, &f.read(), wall(), &nonce(4)).unwrap();
    assert_eq!(again["grants"][0]["claimable"], true);
    assert_eq!(again["grants"][0]["resetsLeft"], inv["grants"][0]["resetsLeft"]);
    let v = verification(&s);
    assert_eq!(v["outcome"], "nothing-to-reset");
    assert_eq!(v["details"]["providerSuccess"], false);
    assert_eq!(
        (v["details"]["beforeCount"].clone(), v["details"]["afterCount"].clone()),
        (json!(1), json!(1))
    );
}

#[test]
fn an_unconfirmed_partial_usage_spend_keeps_its_lock_and_is_never_retried() {
    let f = Fixture::new();
    f.state(
        json!({"five":2,"week":60,"fiveMins":300,"weekMins":10080,"spent":false,"outcome":"reset","refill":{"week":0}}),
    );
    let mut s = f.store();
    let attempt = nonce(3);
    let (_, write, began) = reserve(&f, &mut s, &attempt);
    let lagging = f.read();
    f.send(&write);
    let r = s
        .read_finish(ROUTE, &attempt, Outcome::Ambiguous, Some(&lagging), wall(), None)
        .unwrap();
    assert_eq!(r["outcome"], "claimed-unconfirmed");
    assert_eq!(r["pending"], true);
    assert_eq!(r["windows"], json!([]));
    let inv = s.inventory(ROUTE, &f.read(), wall(), &nonce(5)).unwrap();
    let key = inv["grants"][0]["grantKey"].as_str().unwrap().to_owned();
    assert_eq!(s.gate(ROUTE, &key, wall(), true), Err("check-again-required"));
    let mut stale = began.clone();
    stale.grants[0].left = 0;
    stale.grants[0].usable = false;
    assert_eq!(
        s.check(ROUTE, &attempt, &stale, wall()).unwrap()["outcome"],
        "claimed-unconfirmed"
    );
    let mut missing = f.read();
    missing.grants.clear();
    assert_eq!(
        s.check(ROUTE, &attempt, &missing, wall()).unwrap()["outcome"],
        "claimed-unconfirmed"
    );
    let mut other = f.read();
    other.identity.account = "other-account".into();
    assert_eq!(
        s.check(ROUTE, &attempt, &other, wall()).unwrap()["outcome"],
        "claimed-unconfirmed"
    );
    assert_eq!(f.sent().len(), 1, "check never sends");
    let r = s.check(ROUTE, &attempt, &f.read(), wall()).unwrap();
    assert_eq!(r["outcome"], "claimed");
    assert_eq!(
        r["providerSuccess"], false,
        "the lost answer never became provider success"
    );
    assert_eq!(r["windows"], json!([{"id":"seven_day","usedPercent":0.0}]));
    assert_eq!(f.sent().len(), 1);
    assert_eq!(s.pending(ROUTE, wall()).unwrap()["attemptKey"], Value::Null);
}

fn claude(week: f64) -> Snapshot {
    Snapshot {
        read_ticket: None,
        identity: Identity {
            provider: "claude".into(),
            account: "synthetic-account".into(),
            organization: "synthetic-org".into(),
            profile: "synthetic-profile".into(),
            host: "windows".into(),
        },
        observed_at_ms: NOW,
        grants: vec![Grant {
            id: Some("grant_a".into()),
            kind: "weekly".into(),
            clears: vec!["seven_day".into()],
            left: 2,
            expires_at_ms: None,
            usable: true,
            variant: None,
            words: None,
        }],
        windows: std::collections::BTreeMap::from([("seven_day".into(), week), ("five_hour".into(), 10.0)]),
        executor_ready: true,
        source_binding: "synthetic-binding".into(),
        weekly_reset_at_ms: None,
        account_label: "synthetic-principal".into(),
    }
}

#[test]
fn claude_keeps_its_scopes_and_its_window_proof() {
    for (fell, outcome, windows) in [
        (false, "claimed-unconfirmed", json!([])),
        (true, "claimed", json!([{"id":"seven_day","usedPercent":0.0}])),
    ] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut s = Store::open(&dir.path().join("claims.sqlite")).unwrap();
        let snap = claude(50.0);
        let inv = s.read_inventory("route", &snap, NOW, &nonce(1)).unwrap();
        let key = inv["grants"][0]["grantKey"].as_str().unwrap();
        assert_eq!(inv["grants"][0]["claimable"], true);
        assert_eq!(inv["grants"][0]["refillsText"], "Refills your weekly allowance.");
        let prepared = s.prepare("route", key, &caller(), &snap, NOW, &nonce(2)).unwrap();
        assert_eq!(prepared["usage"], json!([{"id":"seven_day","usedPercent":50.0}]));
        let token = prepared["confirmationToken"].as_str().unwrap();
        let attempt = nonce(3);
        let mut fresh = claude(52.0);
        fresh.windows.insert("five_hour".into(), 12.0);
        fresh.read_ticket = Some(s.captured_ticket("route").unwrap());
        s.begin("route", key, &caller(), token, &fresh, NOW, &attempt).unwrap();
        let mut after = fresh.clone();
        after.observed_at_ms += 1;
        after.grants[0].left = 1;
        if fell {
            after.windows.insert("seven_day".into(), 0.0);
        }
        let r = s
            .read_finish("route", &attempt, Outcome::Reset, Some(&after), NOW + 1, None)
            .unwrap();
        assert_eq!(r["outcome"], outcome);
        assert_eq!(r["windows"], windows);
        assert_eq!(r["sentUsage"], json!([{"id":"seven_day","usedPercent":52.0}]));
    }
}

fn codex(five: f64, week: f64) -> Snapshot {
    let credit = |id: &str| Grant {
        id: Some(id.into()),
        kind: "banked".into(),
        clears: vec!["five_hour".into(), "seven_day".into()],
        left: 1,
        expires_at_ms: Some(NOW + 10_000),
        usable: true,
        variant: None,
        words: None,
    };
    Snapshot {
        read_ticket: None,
        identity: Identity {
            provider: "codex".into(),
            account: "synthetic-account".into(),
            organization: String::new(),
            profile: "synthetic-profile".into(),
            host: "fixture-host".into(),
        },
        observed_at_ms: NOW,
        grants: vec![credit("credit_a"), credit("credit_b")],
        windows: std::collections::BTreeMap::from([("five_hour".into(), five), ("seven_day".into(), week)]),
        executor_ready: true,
        source_binding: "synthetic-binding".into(),
        weekly_reset_at_ms: None,
        account_label: "synthetic-principal".into(),
    }
}

#[test]
fn usage_moving_while_the_dialog_is_open_never_refuses_but_spend_safety_still_does() {
    for case in [
        "usage moved",
        "other grant",
        "grant spent",
        "grant expired",
        "identity changed",
        "refill keys changed",
        "binding changed",
    ] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut s = Store::open(&dir.path().join("claims.sqlite")).unwrap();
        let shown = codex(2.0, 60.0);
        let inv = s.read_inventory("route", &shown, NOW, &nonce(1)).unwrap();
        let (a, b) = (
            inv["grants"][0]["grantKey"].as_str().unwrap(),
            inv["grants"][1]["grantKey"].as_str().unwrap(),
        );
        let prepared = s.prepare("route", b, &caller(), &shown, NOW, &nonce(2)).unwrap();
        let token = prepared["confirmationToken"].as_str().unwrap();
        let mut fresh = codex(5.0, 62.0);
        let mut key = b;
        let mut now = NOW;
        let refusal = match case {
            "usage moved" => None,
            "other grant" => {
                key = a;
                Some("confirmation-invalid")
            }
            "grant spent" => {
                fresh.grants[1].left = 0;
                fresh.grants[1].usable = false;
                Some("grant-changed")
            }
            "grant expired" => {
                now = NOW + 10_000;
                fresh.observed_at_ms = now;
                Some("grant-unavailable")
            }
            "identity changed" => {
                fresh.identity.account = "other-account".into();
                Some("identity-changed")
            }
            "refill keys changed" => {
                fresh.windows.remove("five_hour");
                for g in &mut fresh.grants {
                    g.clears = vec!["seven_day".into()];
                }
                Some("grant-changed")
            }
            _ => {
                fresh.source_binding = "re-saved-login".into();
                Some("grant-changed")
            }
        };
        let attempt = nonce(3);
        let begun = s.begin("route", key, &caller(), token, &fresh, now, &attempt);
        match refusal {
            Some(reason) => {
                assert_eq!(begun.unwrap_err(), reason, "{case}");
                assert_eq!(s.pending("route", now).unwrap()["attemptKey"], Value::Null, "{case}");
            }
            None => {
                let write = begun.unwrap();
                assert_eq!(write.body["creditId"], "credit_b");
                let r = s
                    .read_finish("route", &attempt, Outcome::Nothing, Some(&fresh), NOW + 1, None)
                    .unwrap();
                assert_eq!(r["outcome"], "nothing-to-reset");
                assert_eq!(
                    r["sentUsage"],
                    json!([{"id":"five_hour","usedPercent":5.0},{"id":"seven_day","usedPercent":62.0}])
                );
            }
        }
        assert_eq!(
            s.begin("route", b, &caller(), token, &fresh, now, &nonce(4))
                .unwrap_err(),
            "confirmation-invalid",
            "{case}"
        );
    }
}

#[test]
fn a_redeeming_credit_stays_unconfirmed_and_locked_until_a_read_says_redeemed() {
    let f = Fixture::new();
    f.state(
        json!({"five":2,"week":60,"fiveMins":300,"weekMins":10080,"spent":false,"outcome":"reset",
        "refill":{"status":"redeeming"}}),
    );
    let mut s = f.store();
    let attempt = nonce(3);
    let (_, write, _) = reserve(&f, &mut s, &attempt);
    f.send(&write);
    let redeeming = f.read();
    assert_eq!(
        (redeeming.grants[0].left, redeeming.grants[0].usable),
        (1, false),
        "redeeming is in progress, not spent"
    );
    let r = s
        .finish(ROUTE, &attempt, Outcome::Ambiguous, Some(&redeeming), wall(), None)
        .unwrap();
    assert_eq!(r["outcome"], "claimed-unconfirmed");
    assert_eq!(r["verification"], "unconfirmed");
    assert_eq!(r["pending"], true);
    let inv = s.inventory(ROUTE, &f.read(), wall(), &nonce(5)).unwrap();
    assert_eq!(inv["pendingAttempt"], attempt);
    assert_eq!(inv["grants"][0]["resetsLeft"], 1);
    assert_eq!(inv["grants"][0]["claimable"], false);
    assert_eq!(inv["grants"][0]["claimBlockedReason"], "redeeming");
    let key = inv["grants"][0]["grantKey"].as_str().unwrap().to_owned();
    assert_eq!(s.gate(ROUTE, &key, wall(), true), Err("check-again-required"));
    let r = s.check(ROUTE, &attempt, &f.read(), wall()).unwrap();
    assert_eq!(
        (r["outcome"].clone(), r["pending"].clone()),
        (json!("claimed-unconfirmed"), json!(true))
    );
    assert_eq!(f.sent().len(), 1, "check never sends");
    f.state(json!({"five":2,"week":0,"fiveMins":300,"weekMins":10080,"spent":true,"outcome":"reset"}));
    let r = s.check(ROUTE, &attempt, &f.read(), wall()).unwrap();
    assert_eq!(r["outcome"], "claimed");
    assert_eq!(r["pending"], false);
    assert_eq!(r["windows"], json!([{"id":"seven_day","usedPercent":0.0}]));
    assert_eq!(s.pending(ROUTE, wall()).unwrap()["attemptKey"], Value::Null);
    assert_eq!(f.sent().len(), 1);
}

#[test]
fn a_redeeming_credit_confirms_only_when_openai_answered_this_attempt() {
    for answered_now in [true, false] {
        let f = Fixture::new();
        f.state(
            json!({"five":2,"week":60,"fiveMins":300,"weekMins":10080,"spent":false,"outcome":"reset",
            "refill":{"status":"redeeming"}}),
        );
        let mut s = f.store();
        let attempt = nonce(3);
        let (_, write, began) = reserve(&f, &mut s, &attempt);
        assert_eq!(f.send(&write)["outcome"], "reset");
        if answered_now {
            let r = s
                .finish(ROUTE, &attempt, Outcome::Reset, Some(&f.read()), wall(), None)
                .unwrap();
            assert_eq!(r["outcome"], "claimed");
            assert_eq!(r["providerSuccess"], true);
        } else {
            let lagging = began.clone();
            let r = s
                .read_finish(ROUTE, &attempt, Outcome::Reset, Some(&lagging), wall(), None)
                .unwrap();
            assert_eq!(
                (r["outcome"].clone(), r["providerSuccess"].clone()),
                (json!("claimed-unconfirmed"), json!(true))
            );
            let r = s.check(ROUTE, &attempt, &f.read(), wall()).unwrap();
            assert_eq!(r["outcome"], "claimed");
        }
        assert_eq!(s.pending(ROUTE, wall()).unwrap()["attemptKey"], Value::Null);
        assert_eq!(f.sent().len(), 1);
    }
}

#[test]
fn a_redeeming_credit_names_its_own_state_and_stays_unclaimable() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut s = Store::open(&dir.path().join("claims.sqlite")).unwrap();
    let mut snap = codex(2.0, 60.0);
    snap.grants[1].usable = false;
    let inv = s.read_inventory("route", &snap, NOW, &nonce(70)).unwrap();
    assert_eq!(inv["grants"][0]["claimable"], true, "the untouched credit stays usable");
    assert_eq!(inv["grants"][1]["resetsLeft"], 1);
    assert_eq!(inv["grants"][1]["claimable"], false);
    assert_eq!(inv["grants"][1]["claimBlockedReason"], "redeeming");
    let key = inv["grants"][1]["grantKey"].as_str().unwrap();
    assert_eq!(
        s.prepare("route", key, &caller(), &snap, NOW, &nonce(71)).unwrap_err(),
        "redeeming"
    );
}

#[test]
fn a_lost_answer_then_redeeming_then_available_keeps_the_u1_lock() {
    const U1: &str = "A reset request has no confirmed answer yet. The reset may have been used; check again.";
    let f = Fixture::new();
    f.state(
        json!({"five":2,"week":60,"fiveMins":300,"weekMins":10080,"spent":false,"outcome":"reset",
        "refill":{"status":"redeeming"}}),
    );
    let mut s = f.store();
    let attempt = nonce(3);
    let (_, write, _) = reserve(&f, &mut s, &attempt);
    f.send(&write);
    let redeeming = f.read();
    assert_eq!(
        (redeeming.grants[0].left, redeeming.grants[0].usable),
        (1, false),
        "redeeming is in progress, not spent"
    );
    let r = s
        .finish(ROUTE, &attempt, Outcome::Ambiguous, Some(&redeeming), wall(), None)
        .unwrap();
    assert_eq!(r["outcome"], "claimed-unconfirmed");
    assert_eq!(r["pending"], true, "{U1}");
    assert_eq!(r["providerSuccess"], false, "a lost answer is not provider success");

    let r = s.check(ROUTE, &attempt, &f.read(), wall()).unwrap();
    assert_eq!(
        (r["outcome"].clone(), r["pending"].clone()),
        (json!("claimed-unconfirmed"), json!(true)),
        "{U1}"
    );

    f.state(json!({"five":2,"week":60,"fiveMins":300,"weekMins":10080,"spent":false,"outcome":"reset"}));
    let available = f.read();
    assert_eq!(
        (available.grants[0].left, available.grants[0].usable),
        (1, true),
        "the credit looks usable again"
    );
    let r = s.check(ROUTE, &attempt, &available, wall()).unwrap();
    assert_eq!(r["outcome"], "claimed-unconfirmed", "available is not an exit");
    assert_eq!(r["pending"], true, "{U1}: pending stays; no automatic release");
    assert_eq!(r["providerSuccess"], false);

    let r = s.check(ROUTE, &attempt, &f.read(), wall()).unwrap();
    assert_eq!(
        (r["outcome"].clone(), r["pending"].clone()),
        (json!("claimed-unconfirmed"), json!(true)),
        "{U1}"
    );
    let inv = s.inventory(ROUTE, &f.read(), wall(), &nonce(5)).unwrap();
    assert_eq!(inv["pendingAttempt"], attempt);
    assert_eq!(
        inv["grants"][0]["claimable"], true,
        "the grant itself can look usable; the account lock is separate"
    );
    let key = inv["grants"][0]["grantKey"].as_str().unwrap().to_owned();
    assert_eq!(s.gate(ROUTE, &key, wall(), true), Err("check-again-required"), "{U1}");
    assert_eq!(f.sent().len(), 1, "check never sends");
}
