//! The `agy-banked-claim` verb against a stand-in for agy's own local server: one server reads the
//! list and sends at most one claim for exactly the confirmed entry.
#![allow(clippy::unwrap_used)]
#![cfg(target_os = "linux")]

use aac_agent::agy_banked::{Asked, BankedOutcome, read_once_within};
use aac_agent::agy_reset::{ClaimOutcome, Confirmed, claim_once, run_verb};
use serde_json::{Value, json};
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const CSRF: &str = "invented-csrf-token-value-123456";
const RESET: &str = "reset-invented-one";
const OTHER_RESET: &str = "reset-invented-two";
const REQUEST: &str = "request-invented-one";
const EXPIRES: &str = "2099-01-05T00:00:00Z";
const EXPIRES_MS: i64 = 4_071_254_400_000;
const BUDGET: Duration = Duration::from_secs(20);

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

fn list(left: u64) -> Value {
    json!({"response": {"groups": [], "bankedResets": [
        {"resetId": RESET, "displayLabel": "Invented weekly reset", "remainingCount": left,
         "claimable": true, "expireTime": EXPIRES, "bucketIds": ["weekly"]},
        {"resetId": OTHER_RESET, "displayLabel": "Invented daily reset", "remainingCount": 1,
         "expireTime": EXPIRES,
         "ineligibleReason": "QUOTA_SUMMARY_BANKED_RESET_INELIGIBLE_REASON_USAGE_BELOW_THRESHOLD"}
    ]}})
}

fn claimed() -> Value {
    json!({"response": {"quotaSummary": list(1)["response"]}})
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
        let head_len = text.find("\r\n\r\n").map_or(text.len(), |at| at + 4);
        return Some(format!("{}{body}", &text[..head_len]));
    }
    Some(text)
}

const NO_ANSWER: &str = "";

fn answer(stream: &mut TcpStream, status: &str, body: Option<&Value>) {
    if status == NO_ANSWER {
        return;
    }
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

fn fake_agy(dir: &Path, port: u16) -> PathBuf {
    let bin_dir = dir.join("bin");
    fs::create_dir_all(&bin_dir).unwrap();
    fs::set_permissions(&bin_dir, fs::Permissions::from_mode(0o755)).unwrap();
    let bin = bin_dir.join("agy");
    let body = format!(
        r#"#!/bin/sh
if [ "$1" != server ] || [ "$2" != run ]; then echo 'unexpected argument' >&2; exit 2; fi
for other in $(cat "{dir}/starts" 2>/dev/null); do kill -0 "$other" 2>/dev/null && echo two >> "{dir}/overlaps"; done
echo "$$" >> "{dir}/starts"
echo 'Authenticated as person@example.test' >&2
mkdir -p "$HOME/.gemini/antigravity-cli/daemon"
cat > "$HOME/.gemini/antigravity-cli/daemon/cli-server.json" <<'JSON'
{{"port":{port},"csrfToken":"{CSRF}","pid":1,"version":"1.6.4"}}
JSON
echo 'Server listening'
sleep 60
"#,
        dir = dir.display()
    );
    aac_test_support::write_executable(&bin, &body, 0o700).unwrap();
    bin
}

struct World {
    dir: tempfile::TempDir,
    server: Stand,
    asked: Asked,
}

impl World {
    fn new(lists: Vec<Value>, claims: Vec<(&'static str, Option<Value>)>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        fs::create_dir_all(&home).unwrap();
        let server = stand(lists, claims);
        let asked = Asked {
            binary: fake_agy(dir.path(), server.port),
            home,
            runtime_dir: None,
            token: credential_bytes(),
        };
        Self { dir, server, asked }
    }

    async fn claim(&self, confirmed: &Confirmed) -> ClaimOutcome {
        self.claim_by(confirmed, BUDGET, wall_ms).await
    }

    async fn claim_by(
        &self,
        confirmed: &Confirmed,
        budget: Duration,
        clock: impl Fn() -> i64,
    ) -> ClaimOutcome {
        claim_once(&self.asked, confirmed, budget, clock).await
    }

    fn lines(&self, name: &str) -> usize {
        fs::read_to_string(self.dir.path().join(name)).map_or(0, |text| text.lines().count())
    }
}

fn wall_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

fn confirmed(reset_id: &str, left: u64) -> Confirmed {
    Confirmed {
        reset_id: reset_id.into(),
        left,
        expires_at_ms: Some(EXPIRES_MS),
        request_id: REQUEST.into(),
    }
}

async fn answered(status: &'static str, body: Option<Value>) -> (ClaimOutcome, usize) {
    let world = World::new(vec![list(2)], vec![(status, body)]);
    let outcome = world.claim(&confirmed(RESET, 2)).await;
    (outcome, world.server.claims().len())
}

fn refusal(code: &str) -> Option<Value> {
    Some(json!({"code": code, "message": "invented refusal for person@example.test"}))
}

#[tokio::test]
async fn the_confirmed_entry_is_claimed_once_with_its_own_request_id_on_one_server() {
    let world = World::new(vec![list(2)], vec![("200 OK", Some(claimed()))]);
    let outcome = world.claim(&confirmed(RESET, 2)).await;
    assert_eq!(outcome, ClaimOutcome::Accepted);
    let claims = world.server.claims();
    assert_eq!(claims.len(), 1);
    assert_eq!(
        serde_json::from_str::<Value>(&claims[0]).unwrap(),
        json!({"resetId": RESET, "requestId": REQUEST})
    );
    assert_eq!((world.server.reads(), world.lines("starts")), (1, 1));
}

#[tokio::test]
async fn an_entry_that_is_not_exactly_the_confirmed_one_is_never_sent() {
    let another_expiry = Confirmed {
        expires_at_ms: Some(EXPIRES_MS + 1_000),
        ..confirmed(RESET, 2)
    };
    let no_expiry = Confirmed {
        expires_at_ms: None,
        ..confirmed(RESET, 2)
    };
    for (entry, code) in [
        (confirmed("reset-not-in-the-list", 2), "gone"),
        (confirmed(RESET, 3), "changed"),
        (confirmed(RESET, 1), "changed"),
        (another_expiry, "changed"),
        (no_expiry, "changed"),
        (confirmed(OTHER_RESET, 1), "not-claimable"),
    ] {
        let world = World::new(vec![list(2)], vec![("200 OK", Some(claimed()))]);
        let outcome = world.claim(&entry).await;
        assert_eq!(outcome, ClaimOutcome::NotSent(code), "{entry:?}");
        assert!(world.server.claims().is_empty(), "{entry:?} was sent");
    }
}

#[tokio::test]
async fn a_list_that_is_empty_expired_or_unreadable_sends_nothing() {
    let mut expired = list(2);
    expired["response"]["bankedResets"][0]["expireTime"] = json!("2026-01-05T00:00:00Z");
    let mut unreadable = list(2);
    unreadable["response"]["bankedResets"][0]["remainingCount"] = json!("two");
    for (answer, code) in [
        (json!({"response": {"groups": []}}), "gone"),
        (expired, "gone"),
        (unreadable, "shape"),
    ] {
        let world = World::new(vec![answer], vec![("200 OK", Some(claimed()))]);
        assert_eq!(
            world.claim(&confirmed(RESET, 2)).await,
            ClaimOutcome::NotSent(code)
        );
        assert!(world.server.claims().is_empty(), "{code}");
    }
}

#[tokio::test]
async fn googles_own_refusals_are_told_apart_and_spend_nothing() {
    for (status, code, word) in [
        ("404 Not Found", "not_found", "gone"),
        ("400 Bad Request", "invalid_argument", "refused"),
        ("400 Bad Request", "failed_precondition", "refused"),
        ("403 Forbidden", "permission_denied", "refused"),
        (
            "429 Too Many Requests",
            "resource_exhausted",
            "rate-limited",
        ),
        ("401 Unauthorized", "unauthenticated", "signed-out"),
    ] {
        assert_eq!(
            answered(status, refusal(code)).await,
            (ClaimOutcome::Refused(word), 1),
            "{code}"
        );
    }
}

#[tokio::test]
async fn a_server_that_does_not_know_the_claim_sent_nothing_on() {
    let unknown = (ClaimOutcome::NotSent("unsupported"), 1);
    assert_eq!(answered("404 Not Found", None).await, unknown);
    assert_eq!(
        answered("501 Not Implemented", refusal("unimplemented")).await,
        unknown
    );
}

#[tokio::test]
async fn an_answer_that_leaves_it_open_is_unanswered_and_never_sent_again() {
    for (status, body) in [
        (NO_ANSWER, None),
        ("500 Internal Server Error", refusal("internal")),
        ("503 Service Unavailable", refusal("unavailable")),
        ("504 Gateway Timeout", refusal("deadline_exceeded")),
        ("409 Conflict", refusal("aborted")),
        ("200 OK", Some(json!("not an answer"))),
        ("307 Temporary Redirect", None),
    ] {
        assert_eq!(
            answered(status, body).await,
            (ClaimOutcome::Unanswered, 1),
            "{status}"
        );
    }
}

#[tokio::test]
async fn two_claims_of_one_entry_at_once_spend_one_and_run_one_server_at_a_time() {
    let world = World::new(
        vec![list(2), list(1)],
        vec![("200 OK", Some(claimed())), ("200 OK", Some(claimed()))],
    );
    let entry = confirmed(RESET, 2);
    let (one, two) = tokio::join!(world.claim(&entry), world.claim(&entry));
    let mut outcomes = [format!("{one:?}"), format!("{two:?}")];
    outcomes.sort();
    assert_eq!(outcomes, ["Accepted", "NotSent(\"changed\")"]);
    assert_eq!(world.server.claims().len(), 1);
    assert_eq!((world.lines("starts"), world.lines("overlaps")), (2, 0));
}

#[tokio::test]
async fn a_claim_and_a_read_wait_for_each_other_and_never_run_two_servers() {
    let world = World::new(vec![list(2)], vec![("200 OK", Some(claimed()))]);
    let entry = confirmed(RESET, 2);
    let read = read_once_within(
        &world.asked.binary,
        &world.asked.home,
        None,
        &world.asked.token,
        1,
        BUDGET,
    );
    let (read, claim) = tokio::join!(read, world.claim(&entry));
    assert!(matches!(read, BankedOutcome::Ok { .. }), "{read:?}");
    assert_eq!(claim, ClaimOutcome::Accepted);
    assert_eq!((world.lines("starts"), world.lines("overlaps")), (2, 0));
}

#[tokio::test]
async fn a_claim_that_waits_past_its_limit_is_busy_and_not_sent() {
    let world = World::new(vec![list(2)], vec![("200 OK", Some(claimed()))]);
    let parent = world.asked.home.join(".cache/ai-account-center/agy-usage");
    fs::create_dir_all(&parent).unwrap();
    for part in [
        ".cache",
        ".cache/ai-account-center",
        ".cache/ai-account-center/agy-usage",
    ] {
        fs::set_permissions(
            world.asked.home.join(part),
            fs::Permissions::from_mode(0o700),
        )
        .unwrap();
    }
    let held = aac_files::lock_file(&parent.join("agy-banked.lock")).unwrap();
    let entry = confirmed(RESET, 2);
    let waited = world
        .claim_by(&entry, Duration::from_millis(400), wall_ms)
        .await;
    assert_eq!(waited, ClaimOutcome::NotSent("busy"));
    assert_eq!(world.lines("starts"), 0);
    drop(held);
    assert_eq!(world.claim(&entry).await, ClaimOutcome::Accepted);
}

#[tokio::test]
async fn a_computer_that_slept_past_the_limit_or_whose_clock_went_back_sends_nothing() {
    let limit = BUDGET.as_millis() as i64;
    for (woke_after, outcome, claims) in [
        (limit, ClaimOutcome::Accepted, 1),
        (limit + 1, ClaimOutcome::NotSent("late"), 0),
        (-1, ClaimOutcome::NotSent("late"), 0),
    ] {
        let world = World::new(vec![list(2)], vec![("200 OK", Some(claimed()))]);
        let looks = std::cell::Cell::new(0);
        let clock = || match looks.replace(looks.get() + 1) {
            0 => 1_000_000,
            _ => 1_000_000 + woke_after,
        };
        let sent = world.claim_by(&confirmed(RESET, 2), BUDGET, clock).await;
        assert_eq!(sent, outcome, "awake again after {woke_after} ms");
        assert_eq!(world.server.claims().len(), claims);
    }
}

#[tokio::test]
async fn the_verb_answers_with_fixed_words_only_and_refuses_an_inexact_request() {
    let world = World::new(
        vec![list(2)],
        vec![("400 Bad Request", refusal("invalid_argument"))],
    );
    let request = json!({
        "profileId": "fixture",
        "credentialBase64": base64_of(&world.asked.token),
        "home": world.asked.home,
        "agyBinary": world.asked.binary,
        "resetId": RESET, "left": 2, "expiresAtMs": EXPIRES_MS, "requestId": REQUEST
    });
    let answer = run_verb(&request, 22_000).await.unwrap();
    assert_eq!(answer, json!({"outcome": "refused", "reason": "refused"}));
    for (field, value) in [
        ("resetId", json!("two words")),
        ("requestId", json!("")),
        ("left", json!("2")),
        ("expiresAtMs", json!("soon")),
        ("other", json!(1)),
    ] {
        let mut inexact = request.clone();
        inexact[field] = value;
        let failure = run_verb(&inexact, 22_000).await.unwrap_err();
        assert_eq!(failure.cause, aac_core::Cause::Refused, "{field}");
    }
    assert_eq!(world.server.claims().len(), 1);
}

fn base64_of(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}
