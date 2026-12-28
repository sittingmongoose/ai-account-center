//! The `agy-banked-claim` claim against a stand-in for agy's own local server: one server reads and
//! sends, a second one proves, and a lost answer stays unconfirmed.
#![allow(clippy::unwrap_used)]
#![cfg(target_os = "linux")]

use aac_agent::agy_reset::{CLAIM_BUDGET, ClaimOutcome, claim_once_within};
use serde_json::{Value, json};
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const CSRF: &str = "invented-csrf-token-value-123456";
const NOW: i64 = 1_798_300_000_000;
const RESET: &str = "reset-invented-one";
const REQUEST: &str = "request-invented-one";

fn credential_bytes() -> Vec<u8> {
    json!({
        "auth_method": "consumer",
        "token": {
            "access_token": "fixture-access",
            "refresh_token": "fixture-refresh",
            "token_type": "Bearer",
            "expiry": "2027-06-01T00:00:00Z"
        }
    })
    .to_string()
    .into_bytes()
}

fn summary(rows: Value) -> Value {
    json!({"response": {"quotaSummary": {"bankedResets": rows}}})
}

fn two_left() -> Value {
    summary(json!([
        {"resetId": RESET, "displayLabel": "Invented weekly reset", "remainingCount": 2,
         "claimable": true, "expireTime": "2027-01-05T00:00:00Z", "bucketIds": ["weekly"]},
        {"resetId": "reset-invented-two", "displayLabel": "Invented daily reset", "remainingCount": 1,
         "claimable": false, "expireTime": "2027-01-02T00:00:00Z",
         "ineligibleReason": "QUOTA_SUMMARY_BANKED_RESET_INELIGIBLE_REASON_USAGE_BELOW_THRESHOLD"}
    ]))
}

fn one_left() -> Value {
    summary(json!([
        {"resetId": RESET, "displayLabel": "Invented weekly reset", "remainingCount": 1,
         "expireTime": "2027-01-05T00:00:00Z", "bucketIds": ["weekly"]},
        {"resetId": "reset-invented-two", "displayLabel": "Invented daily reset", "remainingCount": 1,
         "claimable": false, "expireTime": "2027-01-02T00:00:00Z"}
    ]))
}

fn gone() -> Value {
    summary(json!([
        {"resetId": "reset-invented-two", "displayLabel": "Invented daily reset", "remainingCount": 1,
         "expireTime": "2027-01-02T00:00:00Z"}
    ]))
}

#[derive(Default)]
struct Seen {
    reads: usize,
    claims: Vec<String>,
}

struct Stand {
    port: u16,
    seen: Arc<Mutex<Seen>>,
}

impl Stand {
    fn claims(&self) -> Vec<String> {
        self.seen.lock().unwrap().claims.clone()
    }

    fn reads(&self) -> usize {
        self.seen.lock().unwrap().reads
    }
}

fn head_of(stream: &mut TcpStream) -> Option<String> {
    let mut seen = Vec::new();
    let mut chunk = [0u8; 4096];
    while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return None,
            Ok(n) => seen.extend_from_slice(&chunk[..n]),
        }
    }
    let text = String::from_utf8_lossy(&seen).to_string();
    let length = text
        .to_ascii_lowercase()
        .split("content-length:")
        .nth(1)
        .and_then(|rest| rest.split("\r\n").next())
        .and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    if length > 0 {
        let head_len = text.find("\r\n\r\n").map_or(text.len(), |at| at + 4);
        let mut body = text[head_len..].to_string();
        while body.len() < length {
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => body.push_str(&String::from_utf8_lossy(&chunk[..n])),
            }
        }
        return Some(format!("{text}{body}"));
    }
    Some(text)
}

fn answer(stream: &mut TcpStream, status: &str, body: Option<&Value>) {
    let payload = body.map(Value::to_string).unwrap_or_default();
    let reply = match body {
        Some(_) => format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
            payload.len()
        ),
        None => format!("HTTP/1.1 {status}\r\nConnection: close\r\n\r\n"),
    };
    let _ = stream.write_all(reply.as_bytes());
}

fn stand(summaries: Vec<Value>, claims: Vec<(&'static str, Option<Value>)>) -> Stand {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let shared = Arc::clone(&seen);
    std::thread::spawn(move || {
        let mut reads = 0;
        let mut claims_done = 0;
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else {
                return;
            };
            let Some(request) = head_of(&mut stream) else {
                continue;
            };
            let lowered = request.to_ascii_lowercase();
            let authorized =
                lowered.contains("x-codeium-csrf-token: invented-csrf-token-value-123456");
            if lowered
                .contains("/exa.language_server_pb.languageserverservice/retrieveuserquotasummary")
            {
                if !authorized {
                    answer(
                        &mut stream,
                        "403 Forbidden",
                        Some(&json!({"code": "permission_denied"})),
                    );
                    continue;
                }
                let pick = summaries
                    .get(reads)
                    .cloned()
                    .or_else(|| summaries.last().cloned());
                reads += 1;
                shared.lock().unwrap().reads = reads;
                match pick {
                    Some(body) => answer(&mut stream, "200 OK", Some(&body)),
                    None => answer(
                        &mut stream,
                        "500 Server Error",
                        Some(&json!({"code": "hole"})),
                    ),
                }
            } else if lowered
                .contains("/exa.language_server_pb.languageserverservice/claimbankedquotareset")
            {
                if !authorized {
                    answer(
                        &mut stream,
                        "403 Forbidden",
                        Some(&json!({"code": "permission_denied"})),
                    );
                    continue;
                }
                let body = request
                    .split("\r\n\r\n")
                    .nth(1)
                    .unwrap_or_default()
                    .to_owned();
                shared.lock().unwrap().claims.push(body);
                let pick = claims.get(claims_done);
                claims_done += 1;
                match pick {
                    Some((status, body)) => answer(&mut stream, status, body.as_ref()),
                    None => answer(
                        &mut stream,
                        "500 Server Error",
                        Some(&json!({"code": "hole"})),
                    ),
                }
            } else {
                answer(&mut stream, "404 Not Found", None);
            }
        }
    });
    Stand { port, seen }
}

fn fake_agy(dir: &Path, port: u16, starts: &Path) -> PathBuf {
    let bin_dir = dir.join("bin");
    fs::create_dir_all(&bin_dir).unwrap();
    fs::set_permissions(&bin_dir, fs::Permissions::from_mode(0o755)).unwrap();
    let bin = bin_dir.join("agy");
    let body = format!(
        "#!/bin/sh\nif [ \"$1\" != \"server\" ] || [ \"$2\" != \"run\" ]; then\n  echo 'unexpected argument' >&2\n  exit 2\nfi\necho \"$$\" >> \"{}\"\ncat > \"$HOME/.gemini/antigravity-cli/cli-server.json\" <<'JSON'\n{{\"port\":{port},\"csrfToken\":\"{CSRF}\",\"pid\":1,\"version\":\"1.6.4\"}}\nJSON\necho 'Server listening'\nsleep 60\n",
        starts.display()
    );
    aac_test_support::write_executable(&bin, &body, 0o700).unwrap();
    bin
}

fn home_of(dir: &Path) -> PathBuf {
    let home = dir.join("home");
    fs::create_dir_all(&home).unwrap();
    home
}

async fn claim(bin: &Path, home: &Path, tag: &str) -> ClaimOutcome {
    claim_once_within(
        bin,
        home,
        None,
        &credential_bytes(),
        RESET,
        tag,
        NOW,
        CLAIM_BUDGET,
    )
    .await
}

#[tokio::test]
async fn a_good_claim_is_proved_by_a_second_server_showing_one_less() {
    let dir = tempfile::tempdir().unwrap();
    let home = home_of(dir.path());
    let starts = dir.path().join("starts");
    let claims_answer = one_left();
    let server = stand(
        vec![two_left(), one_left()],
        vec![("200 OK", Some(claims_answer))],
    );
    let bin = fake_agy(dir.path(), server.port, &starts);
    let outcome = claim(&bin, &home, REQUEST).await;
    assert_eq!(outcome, ClaimOutcome::Sent { left: 1 });
    assert_eq!(server.claims().len(), 1, "the claim is sent once");
    let sent: Value = serde_json::from_str(&server.claims()[0]).unwrap();
    assert_eq!(sent["resetId"], json!(RESET));
    assert_eq!(sent["requestId"], json!(REQUEST));
    assert_eq!(
        server.reads(),
        2,
        "one read before the send and one after it"
    );
    let started = fs::read_to_string(&starts).unwrap();
    assert_eq!(
        started.lines().count(),
        2,
        "the proof comes from its own server, not the one that claimed"
    );
}

#[tokio::test]
async fn an_unknown_id_is_refused_before_anything_is_sent() {
    let dir = tempfile::tempdir().unwrap();
    let home = home_of(dir.path());
    let starts = dir.path().join("starts");
    let server = stand(vec![two_left()], vec![("200 OK", Some(one_left()))]);
    let bin = fake_agy(dir.path(), server.port, &starts);
    let outcome = claim_once_within(
        &bin,
        &home,
        None,
        &credential_bytes(),
        "reset-not-in-the-list",
        REQUEST,
        NOW,
        CLAIM_BUDGET,
    )
    .await;
    assert_eq!(
        outcome,
        ClaimOutcome::NotSent {
            code: "unknown-reset",
            reason: None
        }
    );
    assert!(server.claims().is_empty(), "nothing was sent");
    assert_eq!(fs::read_to_string(&starts).unwrap().lines().count(), 1);
}

#[tokio::test]
async fn a_reset_the_list_says_is_not_claimable_is_refused_with_its_reason() {
    let dir = tempfile::tempdir().unwrap();
    let home = home_of(dir.path());
    let starts = dir.path().join("starts");
    let server = stand(vec![two_left()], vec![("200 OK", Some(one_left()))]);
    let bin = fake_agy(dir.path(), server.port, &starts);
    let outcome = claim_once_within(
        &bin,
        &home,
        None,
        &credential_bytes(),
        "reset-invented-two",
        REQUEST,
        NOW,
        CLAIM_BUDGET,
    )
    .await;
    assert_eq!(
        outcome,
        ClaimOutcome::NotSent {
            code: "not-claimable",
            reason: Some("usage-below-threshold".to_owned())
        }
    );
    assert!(server.claims().is_empty());
}

#[tokio::test]
async fn an_entry_that_expired_before_the_send_is_refused_not_sent() {
    let dir = tempfile::tempdir().unwrap();
    let home = home_of(dir.path());
    let starts = dir.path().join("starts");
    let late = summary(json!([
        {"resetId": RESET, "displayLabel": "Invented weekly reset", "remainingCount": 2,
         "claimable": true, "expireTime": "2026-01-05T00:00:00Z"}
    ]));
    let server = stand(vec![late], vec![("200 OK", Some(one_left()))]);
    let bin = fake_agy(dir.path(), server.port, &starts);
    let outcome = claim(&bin, &home, REQUEST).await;
    assert_eq!(
        outcome,
        ClaimOutcome::NotSent {
            code: "expired",
            reason: None
        }
    );
    assert!(server.claims().is_empty());
}

#[tokio::test]
async fn the_providers_own_refusal_is_not_a_spend() {
    let dir = tempfile::tempdir().unwrap();
    let home = home_of(dir.path());
    let starts = dir.path().join("starts");
    let refusal = json!({"code": "invalid_argument",
        "message": "invalid_argument: request failed (code 400): invented: reset is not claimable (error ID: invented)"});
    let server = stand(
        vec![two_left(), two_left()],
        vec![("400 Bad Request", Some(refusal))],
    );
    let bin = fake_agy(dir.path(), server.port, &starts);
    let outcome = claim(&bin, &home, REQUEST).await;
    match outcome {
        ClaimOutcome::Refused { code, words } => {
            assert_eq!(code, "invalid_argument");
            assert!(words.contains("not claimable"), "{words}");
        }
        other => panic!("a refused claim answered {other:?}"),
    }
    assert_eq!(server.claims().len(), 1);
    assert_eq!(
        fs::read_to_string(&starts).unwrap().lines().count(),
        1,
        "a refusal is not proved by a second server"
    );
}

#[tokio::test]
async fn an_answer_that_never_comes_is_unconfirmed_and_not_retried() {
    let dir = tempfile::tempdir().unwrap();
    let home = home_of(dir.path());
    let starts = dir.path().join("starts");
    let server = stand(vec![two_left()], vec![("204 No Content", None)]);
    let bin = fake_agy(dir.path(), server.port, &starts);
    let outcome = claim(&bin, &home, REQUEST).await;
    match outcome {
        ClaimOutcome::Lost { .. } | ClaimOutcome::Unconfirmed => {}
        other => panic!("a lost answer answered {other:?}"),
    }
    assert_eq!(
        server.claims().len(),
        1,
        "the same request id is never retried"
    );
    assert_eq!(
        fs::read_to_string(&starts).unwrap().lines().count(),
        1,
        "one server read the list and sent the claim"
    );
}
