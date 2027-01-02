//! The `agy-banked` read against fake `agy` binaries: one server, one call, one stop.
#![allow(clippy::unwrap_used)]
#![cfg(target_os = "linux")]

use aac_agent::agy_banked::{BankedOutcome, read_once_within};
use serde_json::{Value, json};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

const CSRF: &str = "invented-csrf-token-value-123456";
const READ_AT: i64 = 1_798_300_000_000;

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

fn fake_agy(dir: &Path, body: &str) -> PathBuf {
    let bin_dir = dir.join("bin");
    fs::create_dir_all(&bin_dir).unwrap();
    fs::set_permissions(&bin_dir, fs::Permissions::from_mode(0o755)).unwrap();
    let bin = bin_dir.join("agy");
    aac_test_support::write_executable(&bin, body, 0o700).unwrap();
    bin
}

fn answer_on(port_file: &Path, payload: Value) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    fs::write(port_file, port.to_string()).unwrap();
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let mut seen = Vec::new();
        let mut chunk = [0u8; 2048];
        while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => seen.extend_from_slice(&chunk[..n]),
            }
        }
        let head = String::from_utf8_lossy(&seen).to_ascii_lowercase();
        let body = payload.to_string();
        let status = if head.contains("x-codeium-csrf-token: invented-csrf-token-value-123456")
            && head
                .contains("/exa.language_server_pb.languageserverservice/retrieveuserquotasummary")
        {
            "200 OK"
        } else {
            "403 Forbidden"
        };
        let reply = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(reply.as_bytes());
    });
    port
}

fn publishing_script(port: u16, pid_file: &Path, started_file: &Path) -> String {
    format!(
        "#!/bin/sh\nif [ \"$1\" != \"server\" ] || [ \"$2\" != \"run\" ]; then\n  echo 'unexpected argument' >&2\n  exit 2\nfi\necho \"$$\" > \"{pid}\"\necho 'Authenticated as person@example.test' >&2\nmkdir -p \"$HOME/.gemini/antigravity-cli/daemon\"\ncat > \"$HOME/.gemini/antigravity-cli/daemon/cli-server.json\" <<'JSON'\n{{\"port\":{port},\"csrfToken\":\"{CSRF}\",\"pid\":1,\"version\":\"1.6.4\"}}\nJSON\necho 'Server listening'\ntouch \"{started}\"\nsleep 60\n",
        pid = pid_file.display(),
        started = started_file.display()
    )
}

fn started_script(marker: &Path) -> String {
    format!(
        "#!/bin/sh\necho 'Server listening'\ntouch \"{}\"\nsleep 60\n",
        marker.display()
    )
}

fn staged_left(home: &Path) -> usize {
    let parent = home
        .join(".cache")
        .join("ai-account-center")
        .join("agy-usage");
    match fs::read_dir(&parent) {
        Ok(entries) => entries
            .flatten()
            .filter(|entry| entry.path().is_dir())
            .count(),
        Err(_) => 0,
    }
}

fn pid_in(path: &Path) -> Option<u32> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

fn dead_within(pid: u32, limit: Duration) -> bool {
    let started = std::time::Instant::now();
    while started.elapsed() < limit {
        if not_running(pid) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    not_running(pid)
}

fn not_running(pid: u32) -> bool {
    aac_files::process::is_dead(pid)
        || std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
            stat.rsplit(')')
                .next()
                .is_some_and(|rest| rest.trim_start().starts_with('Z'))
        })
}

fn summary_with_list() -> Value {
    json!({"response": {
    "groups": [],
    "bankedResets": [
        {"resetId": "reset-one", "displayLabel": "Weekly reset", "remainingCount": 2,
         "claimable": true, "expireTime": "2027-01-05T00:00:00Z", "bucketIds": ["weekly"]},
        {"resetId": "reset-two", "displayLabel": "Daily reset", "remainingCount": 1,
         "claimable": false, "expireTime": "2027-01-02T00:00:00Z",
         "ineligibleReason": "QUOTA_SUMMARY_BANKED_RESET_INELIGIBLE_REASON_USAGE_BELOW_THRESHOLD",
         "bucketIds": ["daily"]}
    ]}})
}

#[tokio::test]
async fn one_read_answers_the_list_and_leaves_no_server_and_no_home() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let pid_file = dir.path().join("server.pid");
    let port_file = dir.path().join("port");
    let payload = summary_with_list();
    let port = answer_on(&port_file, payload);
    let started_file = dir.path().join("started");
    let bin = fake_agy(
        dir.path(),
        &publishing_script(port, &pid_file, &started_file),
    );
    let outcome = read_once_within(
        &bin,
        &home,
        None,
        &credential_bytes(),
        READ_AT,
        Duration::from_secs(20),
    )
    .await;
    let BankedOutcome::Ok {
        resets,
        windows,
        read_at_ms,
    } = outcome
    else {
        panic!("the list was not read: {outcome:?}");
    };
    assert_eq!(read_at_ms, READ_AT);
    assert_eq!(resets.len(), 2);
    assert_eq!(windows, Vec::<Value>::new());
    assert_eq!(resets[0]["resetId"], "reset-one");
    assert_eq!(resets[1]["reason"], "usage-below-threshold");
    let text = serde_json::to_string(&resets).unwrap();
    assert!(!text.contains('@'), "an address reached the rows: {text}");
    let server = pid_in(&pid_file).expect("the fake server recorded its pid");
    assert!(
        dead_within(server, Duration::from_secs(3)),
        "the server {server} outlived the read"
    );
    assert_eq!(staged_left(&home), 0, "a staged home was left behind");
}

async fn second_read_beside(first_lasts: Duration, second_waits: Duration) -> BankedOutcome {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let started_file = dir.path().join("started");
    let slow = fake_agy(dir.path(), &started_script(&started_file));
    let first_home = home.clone();
    let first = tokio::spawn(async move {
        read_once_within(
            &slow,
            &first_home,
            None,
            &credential_bytes(),
            READ_AT,
            first_lasts,
        )
        .await
    });
    while !started_file.exists() {
        assert!(
            !first.is_finished(),
            "the first read never started a server"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let second_dir = dir.path().join("second");
    let port = answer_on(&dir.path().join("port"), summary_with_list());
    fs::create_dir_all(&second_dir).unwrap();
    let quick = fake_agy(
        &second_dir,
        &publishing_script(port, &second_dir.join("pid"), &second_dir.join("started")),
    );
    let second = read_once_within(
        &quick,
        &home,
        None,
        &credential_bytes(),
        READ_AT,
        second_waits,
    )
    .await;
    assert_eq!(
        first.await.unwrap(),
        BankedOutcome::Failed { code: "start" }
    );
    second
}

#[tokio::test]
async fn a_second_read_on_the_same_computer_is_busy_when_the_first_outlasts_its_wait() {
    assert_eq!(
        second_read_beside(Duration::from_secs(3), Duration::from_millis(500)).await,
        BankedOutcome::Failed { code: "busy" }
    );
}

#[tokio::test]
async fn a_second_read_on_the_same_computer_waits_for_the_first_and_then_reads() {
    let second = second_read_beside(Duration::from_secs(1), Duration::from_secs(20)).await;
    assert!(matches!(second, BankedOutcome::Ok { .. }), "{second:?}");
}

#[tokio::test]
async fn a_server_that_says_nothing_on_its_own_output_is_a_start_failure_and_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let pid_file = dir.path().join("server.pid");
    let silent = format!(
        "#!/bin/sh\necho \"$$\" > \"{}\"\nsleep 60\n",
        pid_file.display()
    );
    let bin = fake_agy(dir.path(), &silent);
    let outcome = read_once_within(
        &bin,
        &home,
        None,
        &credential_bytes(),
        READ_AT,
        Duration::from_secs(2),
    )
    .await;
    assert_eq!(outcome, BankedOutcome::Failed { code: "start" });
    let server = pid_in(&pid_file).expect("the fake server recorded its pid");
    assert!(
        dead_within(server, Duration::from_secs(3)),
        "the server {server} outlived a failed read"
    );
    assert_eq!(staged_left(&home), 0, "a staged home was left behind");
}

#[tokio::test]
async fn a_server_that_wrote_its_file_but_says_nothing_is_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let pid_file = dir.path().join("server.pid");
    let port_file = dir.path().join("port");
    let port = answer_on(&port_file, summary_with_list());
    let quiet = format!(
        "#!/bin/sh\necho \"$$\" > \"{pid}\"\nmkdir -p \"$HOME/.gemini/antigravity-cli/daemon\"\nprintf '%s' '{{\"port\":{port},\"csrfToken\":\"{CSRF}\",\"pid\":1}}' > \"$HOME/.gemini/antigravity-cli/daemon/cli-server.json\"\nsleep 60\n",
        pid = pid_file.display()
    );
    let bin = fake_agy(dir.path(), &quiet);
    let outcome = read_once_within(
        &bin,
        &home,
        None,
        &credential_bytes(),
        READ_AT,
        Duration::from_secs(2),
    )
    .await;
    assert_eq!(
        outcome,
        BankedOutcome::Failed { code: "start" },
        "a server that says nothing was read anyway"
    );
}

#[tokio::test]
async fn a_server_left_by_a_killed_agent_is_ended_before_the_next_read() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let parent = home
        .join(".cache")
        .join("ai-account-center")
        .join("agy-usage");
    fs::create_dir_all(&parent).unwrap();
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).unwrap();
    let mut agent = std::process::Command::new("/bin/true").spawn().unwrap();
    let killed_agent = agent.id();
    agent.wait().unwrap();
    let left_home = parent.join(format!("aac-agy-usage-{killed_agent}-left"));
    let known = left_home.join(".gemini/antigravity-cli/daemon");
    fs::create_dir_all(&known).unwrap();
    let mut left = {
        use std::os::unix::process::CommandExt as _;
        std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg("sleep 60")
            .env("AAC_TEST_STAGED_HOME", &left_home)
            .process_group(0)
            .spawn()
            .unwrap()
    };
    fs::write(
        known.join("cli-server.json"),
        json!({"pid": left.id(), "port": 1, "csrfToken": "invented-csrf-token-value-123456"})
            .to_string(),
    )
    .unwrap();

    let pid_file = dir.path().join("server.pid");
    let port_file = dir.path().join("port");
    let started_file = dir.path().join("started");
    let port = answer_on(&port_file, summary_with_list());
    let bin = fake_agy(
        dir.path(),
        &publishing_script(port, &pid_file, &started_file),
    );
    let outcome = read_once_within(
        &bin,
        &home,
        None,
        &credential_bytes(),
        READ_AT,
        Duration::from_secs(20),
    )
    .await;
    assert!(
        matches!(outcome, BankedOutcome::Ok { .. }),
        "the read with a leftover server answered {outcome:?}"
    );
    assert!(
        dead_within(left.id(), Duration::from_secs(3)),
        "the server a killed agent left behind outlived the next read"
    );
    let _ = left.wait();
}

#[tokio::test]
async fn a_refused_call_is_a_status_failure_not_a_list() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let pid_file = dir.path().join("server.pid");
    let port_file = dir.path().join("port");
    let port = answer_on(&port_file, json!({"code": "permission_denied"}));
    let started_file = dir.path().join("started");
    let script = publishing_script(port, &pid_file, &started_file)
        .replace(CSRF, "another-csrf-token-value-0000");
    let bin = fake_agy(dir.path(), &script);
    let outcome = read_once_within(
        &bin,
        &home,
        None,
        &credential_bytes(),
        READ_AT,
        Duration::from_secs(20),
    )
    .await;
    assert_eq!(outcome, BankedOutcome::Failed { code: "status" });
}

async fn a_leftover_is_ended(usage_first: bool) -> bool {
    use std::os::unix::process::CommandExt as _;
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let parent = home.join(".cache/ai-account-center/agy-usage");
    fs::create_dir_all(&parent).unwrap();
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).unwrap();
    let mut agent = std::process::Command::new("/bin/true").spawn().unwrap();
    let killed_agent = agent.id();
    agent.wait().unwrap();
    let left_home = parent.join(format!("aac-agy-usage-{killed_agent}-left"));
    let known = left_home.join(".gemini/antigravity-cli/daemon");
    fs::create_dir_all(&known).unwrap();
    let mut left = std::process::Command::new("/bin/sleep")
        .arg("60")
        .env("HOME", &left_home)
        .process_group(0)
        .spawn()
        .unwrap();
    fs::write(
        known.join("cli-server.json"),
        json!({"pid": left.id(), "port": 1, "csrfToken": CSRF}).to_string(),
    )
    .unwrap();
    let port = answer_on(&dir.path().join("port"), summary_with_list());
    let bin = fake_agy(
        dir.path(),
        &publishing_script(port, &dir.path().join("pid"), &dir.path().join("started")),
    );
    if usage_first {
        let _ = aac_agent::agy_usage::run_agy_usage_with_runtime_dir(
            &bin,
            &home,
            None,
            &credential_bytes(),
            5_000,
        );
        println!(
            "DATA home still there after a usage read: {}",
            left_home.exists()
        );
    }
    let outcome = read_once_within(
        &bin,
        &home,
        None,
        &credential_bytes(),
        READ_AT,
        Duration::from_secs(20),
    )
    .await;
    assert!(matches!(outcome, BankedOutcome::Ok { .. }), "{outcome:?}");
    let ended = dead_within(left.id(), Duration::from_secs(3));
    let _ = left.kill();
    let _ = left.wait();
    ended
}

#[tokio::test]
async fn r1agb_6a_a_leftover_server_is_ended_also_when_a_usage_read_came_first() {
    assert!(a_leftover_is_ended(true).await);
}

#[tokio::test]
async fn r1agb_6b_a_leftover_server_is_ended_when_the_list_read_comes_first() {
    assert!(a_leftover_is_ended(false).await);
}
