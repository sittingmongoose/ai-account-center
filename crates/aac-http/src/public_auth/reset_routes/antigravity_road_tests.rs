#![allow(clippy::unwrap_used)]
use super::tests::access;
use super::*;
use crate::account_usage::producer::fixtures::saved_login;
use crate::antigravity_host::{fixture_shared_with, tests::ListingAgent};
use std::path::Path;

const EMAIL: &str = "alpha@example.test";
const ACCOUNT: &str = "antigravity:profile:alpha";
const RESET: &str = "reset-invented-one";

struct Road {
    _dir: aac_test_support::tempfile::TempDir,
    root: PathBuf,
    agent: ListingAgent,
    owner: Option<Arc<ResetRoutes>>,
}

fn list(left: u64) -> Value {
    let expires = now() + 86_400_000;
    let resets = if left == 0 {
        json!([])
    } else {
        json!([{"resetId": RESET, "label": "Invented weekly reset", "remaining": left,
                "claimable": true, "buckets": ["gemini-weekly"],
                "expiresAtMs": expires - expires % 86_400_000}])
    };
    json!({"status": if left == 0 { "no_list" } else { "ok" }, "readAtMs": now(), "resets": resets,
           "windows": [{"key": "gemini-weekly", "label": "Gemini weekly", "usedPercent": 75.0}]})
}

fn opened(root: &Path) -> Arc<ResetRoutes> {
    Arc::new(ResetRoutes {
        root: root.to_path_buf(),
        claims: reset_claims::ResetClaims::default(),
        events: DashboardEvents(tokio::sync::broadcast::channel(4).0),
        log: Arc::new(aac_log::Log::new(root.join("log"))),
        requests: Arc::new(Semaphore::new(8)),
        sources: Arc::new(Semaphore::new(4)),
    })
}

impl Road {
    fn new(left: u64) -> Self {
        let (dir, root) = saved_login("alpha", EMAIL, "104729");
        let agent = ListingAgent::new("nobody");
        agent.answers(&list(left));
        let road = Self {
            _dir: dir,
            owner: Some(opened(&root)),
            root,
            agent,
        };
        road.connect();
        road
    }

    fn connect(&self) {
        let home = self.root.join("home");
        std::fs::create_dir_all(&home).unwrap();
        fixture_shared_with(&self.root, &home, &self.agent.computer);
    }

    fn restart(&mut self) {
        self.owner = None;
        self.owner = Some(opened(&self.root));
        self.connect();
    }

    async fn ask(&self, method: Method, suffix: &str, body: Value) -> (u16, Value) {
        let path = format!("/api/accounts/{ACCOUNT}/reset-claims{suffix}");
        let (route, account) = route(&method, &path).unwrap();
        let account = account.to_owned();
        let text = body.to_string();
        let mut request = Request::builder()
            .method(method)
            .uri(&path)
            .header("content-type", "application/json")
            .header("content-length", text.len().to_string())
            .body(axum::body::Body::from(text))
            .unwrap();
        request.extensions_mut().insert(access(true, true));
        let owner = Arc::clone(self.owner.as_ref().unwrap());
        let reply = admitted(owner, route, account, request).await;
        let status = reply.status().as_u16();
        let bytes = axum::body::to_bytes(reply.into_body(), 65_536)
            .await
            .unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    async fn shown(&self) -> Value {
        let (status, shown) = self.ask(Method::GET, "", json!({})).await;
        assert_eq!(status, 200, "{shown}");
        shown
    }

    async fn prepared(&self) -> Value {
        let shown = self.shown().await;
        let key = &shown["grants"][0]["grantKey"];
        let (status, prepared) = self
            .ask(Method::POST, "/prepare", json!({"grantKey": key}))
            .await;
        assert_eq!(status, 200, "{prepared}");
        json!({"grantKey": key, "confirmationToken": prepared["confirmationToken"]})
    }

    async fn claimed(&self, confirmed: &Value) -> (u16, Value) {
        self.ask(Method::POST, "", confirmed.clone()).await
    }
}

fn fixed_words_only(answer: &Value) {
    let text = answer.to_string();
    for private in [EMAIL, RESET, "credential", "identity-alpha", "104729"] {
        assert!(!text.contains(private), "{private} is in {text}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn one_click_sends_one_claim_for_the_confirmed_entry_and_a_fresh_read_proves_it() {
    let road = Road::new(2);
    let shown = road.shown().await;
    let grant = &shown["grants"][0];
    assert_eq!(grant["label"], "Invented weekly reset");
    assert_eq!(grant["refills"], "Gemini weekly");
    assert_eq!(
        (&grant["resetsLeft"], &grant["claimable"]),
        (&json!(2), &json!(true))
    );
    fixed_words_only(&shown);

    let confirmed = road.prepared().await;
    let before = road.agent.asked();
    road.agent
        .takes_the_claim(&json!({"outcome": "accepted"}), &list(1));
    let (status, claimed) = road.claimed(&confirmed).await;
    assert_eq!(status, 200, "{claimed}");
    assert_eq!(claimed["outcome"], "claimed", "{claimed}");
    fixed_words_only(&claimed);
    assert_eq!(
        road.agent.asked() - before,
        2,
        "one read before the claim, one after it"
    );
    let sent = road.agent.claims();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["args"]["resetId"], RESET);
    assert_eq!(sent[0]["args"]["left"], 2);
    assert_eq!(sent[0]["args"]["requestId"], claimed["attemptKey"]);

    let (status, again) = road.claimed(&confirmed).await;
    assert_eq!(
        (status, &again["reason"]),
        (409, &json!("confirmation-invalid"))
    );
    assert_eq!(road.agent.claims().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn two_clicks_at_once_send_one_claim() {
    let road = Road::new(2);
    let confirmed = road.prepared().await;
    road.agent
        .takes_the_claim(&json!({"outcome": "accepted"}), &list(1));
    let (one, two) = tokio::join!(road.claimed(&confirmed), road.claimed(&confirmed));
    let mut statuses = [one.0, two.0];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 409], "{one:?} {two:?}");
    assert_eq!(road.agent.claims().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_answer_stays_unconfirmed_through_a_restart_and_offers_no_second_claim() {
    let mut road = Road::new(2);
    let confirmed = road.prepared().await;
    road.agent.loses_the_claim();
    let (status, lost) = road.claimed(&confirmed).await;
    assert_eq!(status, 200, "{lost}");
    assert_eq!(
        (&lost["outcome"], &lost["pending"]),
        (&json!("claimed-unconfirmed"), &json!(true))
    );
    road.restart();
    let shown = road.shown().await;
    assert_eq!(shown["pendingAttempt"], lost["attemptKey"], "{shown}");
    let key = &shown["grants"][0]["grantKey"];
    let (status, refused) = road
        .ask(Method::POST, "/prepare", json!({"grantKey": key}))
        .await;
    assert_eq!(
        (status, &refused["reason"]),
        (409, &json!("check-again-required"))
    );

    let check = json!({"attemptKey": lost["attemptKey"]});
    let (_, still) = road.ask(Method::POST, "/check", check.clone()).await;
    assert_eq!(still["outcome"], "claimed-unconfirmed", "{still}");
    road.agent.answers(&list(1));
    let (_, settled) = road.ask(Method::POST, "/check", check).await;
    assert_eq!(settled["outcome"], "claimed", "{settled}");
    assert_eq!(road.agent.claims().len(), 1);
    road.prepared().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_spends_nothing_says_why_and_leaves_the_reset_usable() {
    for (answer, outcome, reason) in [
        (
            json!({"outcome": "refused", "reason": "refused"}),
            "unavailable",
            Value::Null,
        ),
        (
            json!({"outcome": "refused", "reason": "gone"}),
            "no-credit",
            Value::Null,
        ),
        (
            json!({"outcome": "refused", "reason": "signed-out"}),
            "signed-out",
            Value::Null,
        ),
        (
            json!({"outcome": "not-sent", "reason": "changed"}),
            "not-sent",
            json!("grant-changed"),
        ),
        (
            json!({"outcome": "not-sent", "reason": "not-claimable"}),
            "not-sent",
            json!("grant-unavailable"),
        ),
        (
            json!({"outcome": "not-sent", "reason": "busy"}),
            "not-sent",
            json!("already-running"),
        ),
        (
            json!({"outcome": "not-sent", "reason": "no-agy"}),
            "not-sent",
            json!("agy-too-old"),
        ),
        (
            json!({"outcome": "not-sent", "reason": "start"}),
            "not-sent",
            Value::Null,
        ),
    ] {
        let road = Road::new(2);
        let confirmed = road.prepared().await;
        road.agent.takes_the_claim(&answer, &list(2));
        let (status, said) = road.claimed(&confirmed).await;
        assert_eq!(status, 200, "{said}");
        assert_eq!(
            (&said["outcome"], &said["pending"], &said["refusalReason"]),
            (&json!(outcome), &json!(false), &reason),
            "{answer}"
        );
        fixed_words_only(&said);
        road.prepared().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn opening_the_details_twice_reads_once_and_every_decision_reads_for_itself() {
    let road = Road::new(0);
    road.shown().await;
    road.shown().await;
    assert_eq!(road.agent.asked(), 1);

    let road = Road::new(2);
    road.shown().await;
    let shown = road.shown().await;
    assert_eq!(road.agent.asked(), 1);
    let key = &shown["grants"][0]["grantKey"];
    road.ask(Method::POST, "/prepare", json!({"grantKey": key}))
        .await;
    assert_eq!(road.agent.asked(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_read_says_so_and_never_shows_an_empty_list() {
    let road = Road::new(2);
    for (reason, word) in [
        ("shape", "reset-inventory-unavailable"),
        ("busy", "already-running"),
        ("no-agy", "agy-too-old"),
    ] {
        road.agent
            .answers(&json!({"status": "unavailable", "reason": reason, "resets": []}));
        let shown = road.shown().await;
        assert_eq!(
            (&shown["status"], &shown["reason"]),
            (&json!("unavailable"), &json!(word)),
            "{shown}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_claim_for_another_login_or_without_its_reservation_never_reaches_the_agent() {
    let road = Road::new(2);
    let root = road.root.clone();
    let owner = Arc::clone(road.owner.as_ref().unwrap());
    let (another, unreserved) = tokio::task::spawn_blocking(move || {
        let db = owner.path().unwrap();
        let source = reset_source_route::SourceContext::from_env(&root, None);
        let snapshot = reset_source_route::read(&source, &db, ACCOUNT).unwrap();
        let write = json!({
            "routeAccount": ACCOUNT, "method": aac_status::reset_agy::METHOD,
            "attemptKey": "a".repeat(64), "identity": snapshot["identity"],
            "sourceBinding": snapshot["sourceBinding"],
            "body": {"resetId": RESET, "left": 2, "expiresAtMs": null, "requestId": "a".repeat(64)}
        });
        let mut another = write.clone();
        another["sourceBinding"] = json!("another login");
        (
            reset_source_route::send(&source, &db, &another).unwrap(),
            reset_source_route::send(&source, &db, &write).unwrap(),
        )
    })
    .await
    .unwrap();
    assert_eq!(
        another,
        json!({"outcome": "not-sent", "reason": "identity-changed"})
    );
    assert_eq!(unreserved, json!({"outcome": "ambiguous"}));
    assert!(road.agent.claims().is_empty());
}
