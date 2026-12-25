use super::*;
use std::{future::Future, pin::Pin};

type Probe = Pin<Box<dyn Future<Output = String>>>;

fn page_check(addr: SocketAddr, cookie: &str) -> Probe {
    let header = format!("Cookie: {cookie}\r\n");
    Box::pin(async move { request(addr, "/api/auth/check", "GET", &header, "").await })
}

async fn page_load(addr: SocketAddr, header: String) -> (String, Duration) {
    let started = std::time::Instant::now();
    let reply = request(addr, "/api/auth/check", "GET", &header, "").await;
    (reply, started.elapsed())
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

async fn arrive() {
    tokio::time::sleep(Duration::from_millis(50)).await;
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
    let held = hold(&auth).await;
    let mut waiting = page_check(addr, &cookie);
    assert!(
        tokio::time::timeout(Duration::from_millis(40), &mut waiting)
            .await
            .is_err(),
        "the request was answered while every turn was held, so it did not wait"
    );
    drop(held);
    let reply = waiting.await;
    assert_eq!(status(&reply), "HTTP/1.1 200 OK", "{reply}");
}

#[tokio::test]
async fn a_holder_that_never_lets_go_is_refused_after_the_bound_and_not_later() {
    let (_home, auth, addr, _handle) = server().await;
    let cookie = login(addr).await;
    let held = hold(&auth).await;
    let started = std::time::Instant::now();
    let reply = page_check(addr, &cookie).await;
    let took = started.elapsed();
    drop(held);
    assert_eq!(
        status(&reply),
        "HTTP/1.1 503 Service Unavailable",
        "{reply}"
    );
    assert_eq!(code(&reply), "auth_busy", "{reply}");
    assert!(
        took + Duration::from_millis(10) >= turns::WAIT,
        "refused after {took:?}, before the bound {:?}",
        turns::WAIT
    );
    assert!(
        took <= turns::WAIT + turns::WAIT,
        "refused after {took:?}, more than one bound {:?} late",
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
    for _ in 0..2 * turns::ADMITTED {
        calls.push(tokio::spawn(page_load(addr, header.clone())));
    }
    arrive().await;
    drop(held);
    let mut refused = Vec::new();
    let mut served = 0;
    for call in calls {
        let (reply, took) = call.await.expect("the call ran");
        if code(&reply) == "auth_busy" {
            assert_eq!(
                status(&reply),
                "HTTP/1.1 503 Service Unavailable",
                "{reply}"
            );
            refused.push(took);
        } else {
            assert_eq!(status(&reply), "HTTP/1.1 200 OK", "{reply}");
            served += 1;
        }
    }
    assert!(
        !refused.is_empty(),
        "a flood of {} requests was all served by {} places",
        2 * turns::ADMITTED,
        turns::ADMITTED
    );
    for took in refused {
        assert!(
            took < turns::WAIT,
            "a flooded request was refused after {took:?}, so it waited instead of being refused at once: {:?}",
            turns::WAIT
        );
    }
    assert!(served > 0, "the flood was refused in every request");
}

#[tokio::test]
async fn a_caller_that_leaves_gives_its_place_back() {
    let (_home, auth, addr, _handle) = server().await;
    let cookie = login(addr).await;
    let header = format!("Cookie: {cookie}\r\n");
    let held = hold(&auth).await;
    let mut burst = Vec::new();
    for _ in 0..2 * turns::ADMITTED {
        burst.push(tokio::spawn(page_load(addr, header.clone())));
    }
    arrive().await;
    for call in burst {
        call.abort();
    }
    arrive().await;
    let mut probe = page_check(addr, &cookie);
    assert!(
        tokio::time::timeout(Duration::from_millis(100), &mut probe)
            .await
            .is_err(),
        "the place of a caller that left was not given back"
    );
    drop(held);
    let reply = probe.await;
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
    drop(held);
    let mut left = Vec::new();
    for attempt in attempts {
        let reply = attempt.await.expect("the attempt ran");
        assert_eq!(status(&reply), "HTTP/1.1 401 Unauthorized", "{reply}");
        left.push(body(&reply).expect("a refusal body")["triesLeft"].as_u64());
    }
    assert_eq!(
        left,
        [Some(4), Some(3), Some(2), Some(1), Some(0)],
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

#[tokio::test]
async fn a_page_that_was_made_is_not_made_late_or_failed_by_the_rule() {
    let (_home, auth, addr, _handle) = server_with_analytics(true, None).await;
    let cookie = login(addr).await;
    let header = format!("Cookie: {cookie}\r\n");
    let held = hold(&auth).await;
    let started = std::time::Instant::now();
    let reply = request(addr, "/", "GET", &header, "").await;
    let took = started.elapsed();
    drop(held);
    assert_ne!(code(&reply), "auth_busy", "{reply}");
    assert!(!status(&reply).contains(" 503 "), "{reply}");
    assert!(
        took < turns::WAIT,
        "the made page waited {took:?} for its cookie renewal"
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
