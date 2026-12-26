use super::*;
use std::{future::Future, pin::Pin};

type Probe = Pin<Box<dyn Future<Output = String>>>;

const WAITING: usize = turns::ADMITTED - turns::TURNS;

fn page_check(addr: SocketAddr, cookie: &str) -> Probe {
    let header = format!("Cookie: {cookie}\r\n");
    Box::pin(async move { request(addr, "/api/auth/check", "GET", &header, "").await })
}

async fn page_load(addr: SocketAddr, header: String) -> String {
    request(addr, "/api/auth/check", "GET", &header, "").await
}

fn status(reply: &str) -> &str {
    reply.lines().next().unwrap_or_default()
}

fn body(reply: &str) -> Option<Value> {
    serde_json::from_str(reply.split_once("\r\n\r\n").map_or("", |(_, body)| body)).ok()
}

fn code(reply: &str) -> String {
    body(reply)
        .and_then(|value| value["code"].as_str().map(str::to_owned))
        .unwrap_or_default()
}

async fn taken_when(auth: &DashboardAuth, places: usize) {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while auth.0.turns.taken() != places {
        assert!(
            std::time::Instant::now() < deadline,
            "{} places are taken, not {places}",
            auth.0.turns.taken()
        );
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}

async fn hold(auth: &DashboardAuth) -> Vec<turns::Turn> {
    let mut held = Vec::new();
    while held.len() < turns::TURNS {
        held.push(auth.0.turns.take().await.expect("a turn is free"));
    }
    held
}

#[tokio::test]
async fn a_request_waits_for_its_turn_instead_of_being_refused() {
    let (_home, auth, addr, _handle) = server().await;
    let cookie = login(addr).await;
    let header = format!("Cookie: {cookie}\r\n");
    let held = hold(&auth).await;
    let waiting = tokio::spawn(page_load(addr, header));
    taken_when(&auth, turns::TURNS + 1).await;
    drop(held);
    let reply = waiting.await.expect("the call ran");
    assert_eq!(status(&reply), "HTTP/1.1 200 OK", "{reply}");
}

#[tokio::test(start_paused = true)]
async fn a_holder_that_never_lets_go_is_refused_with_the_sign_in_check_s_answer() {
    let (_home, auth, addr, _handle) = server().await;
    let cookie = login(addr).await;
    let held = hold(&auth).await;
    let started = tokio::time::Instant::now();
    let reply = page_check(addr, &cookie).await;
    let waited = started.elapsed();
    drop(held);
    assert_eq!(
        status(&reply),
        "HTTP/1.1 503 Service Unavailable",
        "{reply}"
    );
    assert_eq!(code(&reply), "auth_busy", "{reply}");
    assert_eq!(
        waited,
        turns::WAIT,
        "refused after {waited:?} instead of the bound {:?}",
        turns::WAIT
    );
}

#[tokio::test(start_paused = true)]
async fn the_bound_is_exact_and_never_later_on_turns_itself() {
    let (_home, auth, _addr, _handle) = server().await;
    let held = hold(&auth).await;
    let started = tokio::time::Instant::now();
    let turn = auth.0.turns.take().await;
    let waited = started.elapsed();
    drop(held);
    assert!(turn.is_none(), "a turn was given while every turn was held");
    assert_eq!(
        waited,
        turns::WAIT,
        "waited {waited:?} instead of the bound {:?}",
        turns::WAIT
    );
}

#[tokio::test]
async fn a_flood_beyond_the_waiting_places_is_refused_at_once() {
    let (_home, auth, addr, _handle) = server().await;
    let cookie = login(addr).await;
    let header = format!("Cookie: {cookie}\r\n");
    let held = hold(&auth).await;
    let mut calls = Vec::new();
    for _ in 0..WAITING {
        calls.push(tokio::spawn(page_load(addr, header.clone())));
    }
    taken_when(&auth, turns::ADMITTED).await;
    let mut refused = Vec::new();
    for _ in 0..3 {
        refused.push(page_check(addr, &cookie).await);
    }
    let places = auth.0.turns.taken();
    drop(held);
    for reply in refused {
        assert_eq!(
            status(&reply),
            "HTTP/1.1 503 Service Unavailable",
            "{reply}"
        );
        assert_eq!(code(&reply), "auth_busy", "{reply}");
    }
    assert_eq!(
        places,
        turns::ADMITTED,
        "a request refused for want of a place had taken one"
    );
    let mut served = 0;
    for call in calls {
        let reply = call.await.expect("the call ran");
        assert_eq!(status(&reply), "HTTP/1.1 200 OK", "{reply}");
        served += 1;
    }
    assert_eq!(served, WAITING);
}

#[tokio::test]
async fn a_caller_that_leaves_gives_its_place_back() {
    let (_home, auth, addr, _handle) = server().await;
    let cookie = login(addr).await;
    let header = format!("Cookie: {cookie}\r\n");
    let held = hold(&auth).await;
    let mut burst = Vec::new();
    for _ in 0..WAITING {
        burst.push(tokio::spawn(page_load(addr, header.clone())));
    }
    taken_when(&auth, turns::ADMITTED).await;
    for call in burst {
        call.abort();
    }
    taken_when(&auth, turns::TURNS).await;
    let probe = tokio::spawn(page_load(addr, header));
    taken_when(&auth, turns::TURNS + 1).await;
    drop(held);
    let reply = probe.await.expect("the call ran");
    assert_eq!(status(&reply), "HTTP/1.1 200 OK", "{reply}");
}

#[tokio::test]
async fn a_wrong_password_under_load_still_counts_as_one_attempt() {
    let (_home, auth, addr, _handle) = server().await;
    let held = hold(&auth).await;
    let wrong = "Content-Type: application/json\r\n";
    let wrong_body = r#"{"username":"fixture-admin","password":"wrong-password"}"#;
    let mut attempts = Vec::new();
    for _ in 0..5 {
        attempts.push(tokio::spawn(async move {
            request(addr, "/api/auth/login", "POST", wrong, wrong_body).await
        }));
    }
    taken_when(&auth, turns::TURNS + 5).await;
    drop(held);
    let mut left = Vec::new();
    for attempt in attempts {
        let reply = attempt.await.expect("the attempt ran");
        assert_eq!(status(&reply), "HTTP/1.1 401 Unauthorized", "{reply}");
        left.push(body(&reply).expect("a refusal body")["triesLeft"].as_u64());
    }
    left.sort();
    assert_eq!(
        left,
        [Some(0), Some(1), Some(2), Some(3), Some(4)],
        "{left:?}"
    );
    let refused = request(addr, "/api/auth/login", "POST", wrong, wrong_body).await;
    assert_eq!(
        status(&refused),
        "HTTP/1.1 429 Too Many Requests",
        "{refused}"
    );
    assert_eq!(code(&refused), "rate_limited", "{refused}");
}

#[tokio::test(start_paused = true)]
async fn a_page_that_was_made_is_not_made_late_or_failed_by_the_rule() {
    let (_home, auth, addr, _handle) = server_with_analytics(true, None).await;
    let cookie = login(addr).await;
    let header = format!("Cookie: {cookie}\r\n");
    let held = hold(&auth).await;
    let started = tokio::time::Instant::now();
    let reply = request(addr, "/", "GET", &header, "").await;
    let waited = started.elapsed();
    drop(held);
    assert_ne!(code(&reply), "auth_busy", "{reply}");
    assert!(!status(&reply).contains(" 503 "), "{reply}");
    assert_eq!(
        waited,
        Duration::ZERO,
        "the finished page was held back {waited:?} at the renewal, where a page that was made waits for nothing"
    );
    assert!(
        !reply.to_ascii_lowercase().contains("set-cookie:"),
        "the renewal took a turn while every turn was held: {reply}"
    );
    let renewed = request(addr, "/", "GET", &header, "").await;
    assert!(
        renewed.to_ascii_lowercase().contains("set-cookie: "),
        "a free turn does not renew the cookie: {renewed}"
    );
}

#[tokio::test]
async fn the_usage_hub_waits_for_its_turn_too() {
    let (_home, auth, addr, _handle) = server_with_analytics(true, None).await;
    let cookie = login(addr).await;
    let header = format!("Cookie: {cookie}\r\n");
    let held = hold(&auth).await;
    let asked = tokio::spawn(async move {
        request(addr, "/v0/management/auth-files", "GET", &header, "").await
    });
    taken_when(&auth, turns::TURNS + 1).await;
    drop(held);
    let reply = asked.await.expect("the call ran");
    assert_eq!(status(&reply), "HTTP/1.1 404 Not Found", "{reply}");
    assert_eq!(code(&reply), "usage_hub_off", "{reply}");
}

#[tokio::test]
async fn a_password_check_under_way_does_not_shut_a_page_load_out() {
    let (_home, auth, addr, _handle) = server_with_password_cost(true, None, 12).await;
    let cookie = login(addr).await;
    let header = format!("Cookie: {cookie}\r\n");
    let sign_in = tokio::spawn(async move {
        request(
            addr,
            "/api/auth/login",
            "POST",
            "Content-Type: application/json\r\n",
            r#"{"username":"fixture-admin","password":"fixture-password"}"#,
        )
        .await
    });
    taken_when(&auth, 1).await;
    let mut loads = Vec::new();
    for _ in 0..turns::ADMITTED - 1 {
        loads.push(tokio::spawn(page_load(addr, header.clone())));
    }
    taken_when(&auth, turns::ADMITTED).await;
    for load in loads {
        let reply = load.await.expect("the call ran");
        assert_eq!(status(&reply), "HTTP/1.1 200 OK", "{reply}");
    }
    let reply = sign_in.await.expect("the sign-in ran");
    assert_eq!(status(&reply), "HTTP/1.1 200 OK", "{reply}");
}
