//! Exercise the shipped public boot without a compatibility worker or provider.
#![cfg(unix)]
#![allow(clippy::unwrap_used)]

#[path = "support/saved_reading.rs"]
mod saved_reading;

use futures_util::StreamExt;
use reqwest::{Client, Response, StatusCode, header};
use serde_json::{Value, json};
use std::{
    fmt::Write as _, fs, os::unix::fs::PermissionsExt, path::Path, process::Stdio, time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, BufReader},
    process::Command,
};

use tokio_tungstenite::{connect_async, tungstenite::client::IntoClientRequest};

fn host_alias(machine: &str) -> &'static str {
    aac_status::computers::registry()[machine]["sshAlias"]
        .as_str()
        .expect("fixture peer alias")
}

fn file(root: &Path, name: &str, body: Value) {
    let file = root.join(name);
    fs::write(&file, body.to_string()).unwrap();
    fs::set_permissions(file, fs::Permissions::from_mode(0o600)).unwrap();
}

async fn json_reply(response: Response, status: StatusCode, no_store: bool) -> Value {
    assert_eq!(response.status(), status);
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "application/json; charset=utf-8"
    );
    assert_eq!(
        response
            .headers()
            .get(header::CACHE_CONTROL)
            .and_then(|value| value.to_str().ok()),
        no_store.then_some("no-store")
    );
    serde_json::from_slice(&response.bytes().await.unwrap()).unwrap()
}

#[tokio::test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "the fixture is a Linux-hosted dashboard; elsewhere that OS's own computer is the dashboard's (vm-ssh placement), so its aliased Mac is no longer remote"
)]
async fn the_public_boot_serves_accounts_recheck_and_app_jobs_without_the_worker() {
    public_transport_fixture(false, false).await;
}

#[tokio::test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "the fixture is a Linux-hosted dashboard; elsewhere that OS's own computer is the dashboard's (vm-ssh placement), so its aliased Mac is no longer remote"
)]
async fn the_lifecycle_session_probe_reaches_the_pinned_agent() {
    public_transport_fixture(true, false).await;
}

#[tokio::test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "the fixture is a Linux-hosted dashboard; elsewhere that OS's own computer is the dashboard's (vm-ssh placement), so its aliased Mac is no longer remote"
)]
async fn public_usage_reads_populated_history_on_both_hosts() {
    public_transport_fixture(false, true).await;
}

async fn public_transport_fixture(agent_on: bool, history_only: bool) {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().canonicalize().unwrap();
    let password = "fixture-public-password";
    let windows_profile = if history_only {
        "C:/Users/fixture/AppData/Roaming/Claude-fixture/"
    } else {
        r"C:\Users\fixture\AppData\Roaming\Claude-fixture"
    };
    file(
        &root,
        "config.yaml",
        json!({
            "dashboard_auth": {"enabled":true, "username":"fixture-admin",
                "password_hash":bcrypt::hash(password, 4).unwrap()},
            "agentTransportSsh":{"identityFile":root.join("fixture-key"),
                "knownHostsFile":root.join("fixture-known-hosts")}
        }),
    );
    file(
        &root,
        "account-usage-accounts.json",
        json!({"version":2,"accounts":[
            {"id":"cursor:usage","provider":"cursor","platform":"ubuntu","label":"Fixture",
             "credential":{"kind":"discover"}}
        ]}),
    );
    file(
        &root,
        "claude-desktop-profiles.json",
        json!({"version":1,"profiles":[{
            "id":"fixture-mac","email":"fixture@example.invalid",
            "mac":{"launcherName":"Claude Fixture","launcherPath":"/Applications/Claude Fixture.app",
                "profilePath":"/Users/fixture/Library/Application Support/Claude-fixture",
                "sshHost":host_alias("mac")}
        },{
            "id":"fixture-win","email":"windows@example.invalid",
            "windows":{"launcherName":"Claude Fixture","profilePath":windows_profile,
                "sshHost":host_alias("windows"),"isDefault":false}
        }]}),
    );
    fs::write(root.join("fixture-key"), "test identity").unwrap();
    fs::write(root.join("fixture-known-hosts"), "test host pin").unwrap();
    fs::set_permissions(root.join("fixture-key"), fs::Permissions::from_mode(0o600)).unwrap();
    let run = root.join("run");
    fs::create_dir(&run).unwrap();
    fs::set_permissions(&run, fs::Permissions::from_mode(0o700)).unwrap();
    file(
        &root,
        "fixture-computers.json",
        aac_status::computers::registry().clone(),
    );
    let ssh = root.join("ssh");
    aac_test_support::write_executable(&ssh, r#"#!/usr/bin/python3
import base64
import json
from pathlib import Path
import re
import shlex
import sys

root = Path(__file__).parent
computers = json.loads((root / "fixture-computers.json").read_text(encoding="utf-8"))
mac = computers["mac"]["sshAlias"]
windows = computers["windows"]["sshAlias"]
args = sys.argv[1:]
if args[0] == "-G":
    sys.exit(0)
assert args[-3] == "--"
assert "StrictHostKeyChecking=yes" in args
host, command = args[-2:]
assert host in {mac, windows, "nas1-agent", "alexis-windows"}
if command.startswith("powershell.exe"):
    assert len(command) < 8191
    outer = base64.b64decode(command.rsplit(" ", 1)[1]).decode("utf-16-le")
    command = base64.b64decode(re.search(r"'-EncodedCommand' '([A-Za-z0-9+/=]+)'", outer)[1]).decode("utf-16-le")
    if "$encoded = [Console]::In.ReadToEnd()" in command:
        command = base64.b64decode(sys.stdin.buffer.read(), validate=True).decode("utf-16-le")
agent_program = shlex.split(command)[-1] if host == mac else ""
if "case 'probe'" in agent_program:
    assert host == mac
    print(json.dumps({"name":"aac-agent","version":"0.1.0","protocol":1,"target":"aarch64-apple-darwin"}))
elif "case 'run'" in agent_program:
    request = json.loads(sys.stdin.buffer.readline())
    if request["verb"] == "claude-host":
        assert host == mac
        if request["args"]["op"] == "open":
            (root / "agent-open").write_text(host)
            sys.exit(1)
        assert request["args"]["op"] == "session"
        assert request["args"]["launcher"]["sshHost"] == host
        receipt = "pending-session" if request["args"]["launcher"]["profilePath"].endswith("Claude-pending") else "agent-session"
        (root / receipt).write_text(host)
        value = {"signedIn":False}
    else:
        value = {"fallback":"python"}
    print(json.dumps({"type":"result","protocol":1,"id":request["id"],"value":value}))
elif command.startswith('/usr/bin/python3 -c '):
    assert host == mac
    envelope = json.load(sys.stdin)
    assert envelope["request"] == {
        "op": "session",
        "profilePath": "/Users/fixture/Library/Application Support/Claude-fixture",
        "launcherName": "Claude Fixture",
    }
    (root / "host-session").write_text(host)
    print('{"signedIn":false}')
elif "aac-desktop-history" in command or "[IO.File]::ReadAllText($history)" in command:
    reader = "route"
    if host == mac:
        _, _, script, _, path = shlex.split(command)
        # The background collector receives a directory and appends the filename itself.
        # It can run concurrently with the route, which receives the full file path.
        if '$1/plan-usage-history.json' in script:
            reader = "collector"
        expected = "/Users/fixture/Library/Application Support/Claude-fixture/plan-usage-history.json"
    else:
        if "$history = '" in command:
            path = command.split("$history = '", 1)[1].split("'", 1)[0]
        else:
            path = base64.b64decode(sys.stdin.buffer.read(), validate=True).decode()
        expected = r"C:\Users\fixture\AppData\Roaming\Claude-fixture\plan-usage-history.json"
    (root / f"{host}-{reader}-history").write_text(path)
    # The fake models a populated file at the exact path, and no file at the directory.
    if path == expected:
        print(json.dumps({"version":2,"samples":[{"t":1795123200000,"u":{"fh":25 if host == mac else 42}}]}))
    else:
        print("CCS_DESKTOP_USAGE_MISSING")
else:
    if host == mac:
        argv = shlex.split(command)
        assert argv[:2] == ["/bin/sh", "-c"]
        assert "/Applications/Claude Fixture.app" in argv[2]
    else:
        assert host == windows
        assert "Start-ScheduledTask" in command and "fixture-win" in command
    (root / (host + "-open")).write_text(host)
"#, 0o700)
    .unwrap();
    if agent_on {
        let accounts = root.join("accounts");
        fs::create_dir(&accounts).unwrap();
        fs::set_permissions(&accounts, fs::Permissions::from_mode(0o700)).unwrap();
        file(
            &accounts,
            "claude-pending.json",
            json!({"version":1,"profiles":[{
                "id":"fixture-pending","label":"Pending fixture","createdAt":"2026-11-19T20:00:00.000Z",
                "mac":{"launcherName":"Claude Pending","launcherPath":"/Applications/Claude Pending.app",
                    "profilePath":"/Users/fixture/Library/Application Support/Claude-pending",
                    "sshHost":host_alias("mac")},
                "windows":{"launcherName":"Claude Pending","profilePath":"C:\\Users\\fixture\\AppData\\Roaming\\Claude-pending",
                    "sshHost":host_alias("windows")}
            }]}),
        );
        file(
            &root,
            "agent-catalog.json",
            json!({"artifacts":[{
                "file":ssh,"target":"aarch64-apple-darwin","version":"0.1.0",
                "sha256":aac_core::sha256_hex(fs::read(&ssh).unwrap())
            }]}),
        );
    }
    let package = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let path = std::env::join_paths([root.clone(), "/usr/bin".into(), "/bin".into()]).unwrap();
    let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = socket.local_addr().unwrap();
    drop(socket);
    let mut child = Command::new(env!("CARGO_BIN_EXE_ai-account-center"))
        .args(["dashboard", "--no-open", "--host", "127.0.0.1", "--port"])
        .arg(address.port().to_string())
        .env("PATH", path)
        .env("CCS_HOME", &root)
        .env("CCS_DIR", &root)
        .env("AAC_AGENT_TRANSPORT", if agent_on { "on" } else { "off" })
        .env("AAC_AGENT_PACKAGE_ROOT", package)
        .env("AAC_AGENT_CATALOG", root.join("agent-catalog.json"))
        .env("CCS_CLAUDE_HOST_LIFECYCLE", "on")
        .env("AAC_RUST_GROUP_COLLECTION", "on")
        .env("AAC_RUST_GROUP_WRITES", "on")
        .env("AAC_RUST_GROUP_APP_UPDATES", "on")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let base = format!("http://{address}");
    let mut output = BufReader::new(child.stdout.take().unwrap()).lines();
    tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(line) = output.next_line().await.unwrap() {
            if line == format!("aac-http public listening on {address}") {
                return;
            }
        }
        panic!("public fixture exited before listening");
    })
    .await
    .unwrap();

    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let credentials = json!({"username":"fixture-admin", "password":password});
    let login = client
        .post(format!("{base}/api/auth/login"))
        .header(header::ORIGIN, &base)
        .header(header::CONTENT_TYPE, "application/json")
        .body(credentials.to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(login.status(), StatusCode::OK);
    let cookie = login.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    let dashboard = format!("{base}/api/accounts/dashboard?platform=windows");
    let get = || client.get(&dashboard).header(header::COOKIE, cookie);
    let read_mac = async || {
        client
            .get(format!("{base}/api/accounts/dashboard?platform=mac"))
            .header(header::COOKIE, cookie)
            .send()
            .await
            .unwrap()
    };
    let mac_profile = |dashboard: &Value| {
        dashboard["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == "claude:fixture-mac")
            .unwrap()
            .clone()
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let response = read_mac().await;
            if response.status() != StatusCode::SERVICE_UNAVAILABLE {
                let profile = mac_profile(&json_reply(response, StatusCode::OK, true).await);
                if profile["status"] == "needs_sign_in" {
                    return;
                }
                assert_eq!(profile["status"], "unavailable", "before the first read");
                assert_eq!(profile["windows"], json!([]), "before the first read");
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("the first live read says that the Mac needs a sign-in");
    let current = get().send().await.unwrap();
    let tag = current.headers()[header::ETAG].clone();
    let accounts = json_reply(current, StatusCode::OK, true).await;
    let row = accounts["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "cursor:usage")
        .unwrap()
        .clone();
    assert_eq!(row["status"], "unavailable");
    if !agent_on && !history_only {
        let current = get()
            .header(header::IF_NONE_MATCH, tag.clone())
            .send()
            .await
            .unwrap();
        assert_eq!(current.status(), StatusCode::NOT_MODIFIED);
        assert!(current.bytes().await.unwrap().is_empty());
        let reload = get()
            .header(header::IF_NONE_MATCH, tag)
            .header(header::CACHE_CONTROL, "no-cache")
            .send()
            .await
            .unwrap();
        assert_eq!(reload.status(), StatusCode::OK);
    }
    let profile = mac_profile(&json_reply(read_mac().await, StatusCode::OK, true).await);
    if agent_on {
        assert_eq!(
            profile["signInNeeded"],
            json!(["mac"]),
            "agent-on Mac sign-in probe"
        );
        assert_eq!(profile["status"], "needs_sign_in");
    } else {
        assert_eq!(
            profile["signInNeeded"],
            Value::Null,
            "agent-off Mac sign-in probe: {profile}"
        );
        assert_eq!(
            profile["status"], "needs_sign_in",
            "agent-off status: {profile}"
        );
        assert!(!root.join("host-session").exists());
    }
    if agent_on {
        assert_eq!(
            fs::read_to_string(root.join("agent-session"))
                .ok()
                .as_deref(),
            Some(host_alias("mac")),
            "agent-on lifecycle session reached the pinned agent"
        );
        assert!(!root.join("host-session").exists());
        let recheck = client
            .post(format!(
                "{base}/api/accounts/claude:fixture-pending/recheck"
            ))
            .header(header::COOKIE, cookie)
            .header(header::ORIGIN, &base)
            .header(header::CONTENT_TYPE, "application/json")
            .body(r#"{"platform":"mac"}"#)
            .send()
            .await
            .unwrap();
        let state = json_reply(recheck, StatusCode::OK, true).await;
        assert_eq!(state["account"]["status"], "needs_sign_in");
        assert_eq!(
            fs::read_to_string(root.join("pending-session")).unwrap(),
            host_alias("mac")
        );
        let uncertain = client
            .post(format!(
                "{base}/api/claude/desktop-profiles/fixture-mac/open"
            ))
            .header(header::COOKIE, cookie)
            .header(header::ORIGIN, &base)
            .header(header::CONTENT_TYPE, "application/json")
            .body(r#"{"platform":"mac"}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(uncertain.status(), StatusCode::BAD_GATEWAY);
        assert_eq!(
            fs::read_to_string(root.join("agent-open")).unwrap(),
            host_alias("mac")
        );
        assert!(
            !root.join(format!("{}-open", host_alias("mac"))).exists(),
            "indeterminate Open replayed via fixed SSH"
        );
        child.kill().await.unwrap();
        return;
    }

    assert!(
        !root.join("host-session").exists(),
        "agent-off Claude host call replayed through the packaged helper"
    );
    if history_only {
        for (platform, id, percent, host, expected_path) in [
            (
                "mac",
                "fixture-mac",
                25,
                host_alias("mac"),
                "/Users/fixture/Library/Application Support/Claude-fixture/plan-usage-history.json",
            ),
            (
                "windows",
                "fixture-win",
                42,
                host_alias("windows"),
                r"C:\Users\fixture\AppData\Roaming\Claude-fixture\plan-usage-history.json",
            ),
        ] {
            let response = client
                .get(format!(
                    "{base}/api/claude/desktop-profiles/usage?platform={platform}"
                ))
                .header(header::COOKIE, cookie)
                .send()
                .await
                .unwrap();
            let usage = json_reply(response, StatusCode::OK, false).await;
            let profile = usage["profiles"]
                .as_array()
                .unwrap()
                .iter()
                .find(|profile| profile["id"] == id)
                .unwrap();
            assert_eq!(profile["status"], "cached", "populated {platform} history");
            assert_eq!(profile["utilization"]["fiveHour"], percent);
            let receipt = root.join(format!("{host}-route-history"));
            let recorded = fs::read_to_string(&receipt)
                .unwrap_or_else(|error| panic!("history receipt for {host}: {error}"));
            assert_eq!(recorded, expected_path, "{platform} route history path");
        }
        child.kill().await.unwrap();
        return;
    }
    for (platform, profile_id, host) in [
        ("mac", "fixture-mac", host_alias("mac")),
        ("windows", "fixture-win", host_alias("windows")),
    ] {
        let response = client
            .post(format!(
                "{base}/api/claude/desktop-profiles/{profile_id}/open"
            ))
            .header(header::COOKIE, cookie)
            .header(header::ORIGIN, &base)
            .header(header::CONTENT_TYPE, "application/json")
            .body(json!({"platform":platform}).to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            StatusCode::OK,
            "agent-off {platform} Open"
        );
        assert_eq!(
            fs::read_to_string(root.join(format!("{host}-open"))).unwrap(),
            host
        );
        let response = client
            .get(format!(
                "{base}/api/claude/desktop-profiles/usage?platform={platform}"
            ))
            .header(header::COOKIE, cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(root.join(format!("{host}-route-history")).is_file());
    }
    let invalid = client
        .get(format!("{base}/api/accounts/dashboard?fixture=invalid"))
        .header(header::COOKIE, cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(
        json_reply(invalid, StatusCode::BAD_REQUEST, false).await,
        json!({"error":"Select a valid desktop platform and refresh value."})
    );
    let recheck_path = |id: &str| format!("{base}/api/accounts/{id}/recheck");
    let post = |url: String| {
        client
            .post(url)
            .header(header::CONTENT_TYPE, "application/json")
            .body("{}")
    };
    let signed = |url: String| post(url).header(header::COOKIE, cookie);
    let origin = |url: String| signed(url).header(header::ORIGIN, &base);
    let url = recheck_path("cursor:usage");
    let signed_out = post(url.clone()).send().await.unwrap();
    assert_eq!(
        json_reply(signed_out, StatusCode::UNAUTHORIZED, true).await["code"],
        "auth_required"
    );
    let no_origin = signed(url.clone()).send().await.unwrap();
    assert_eq!(
        json_reply(no_origin, StatusCode::FORBIDDEN, true).await["code"],
        "origin_required"
    );
    let wrong_origin = signed(url.clone())
        .header(header::ORIGIN, "https://wrong.invalid")
        .send()
        .await
        .unwrap();
    assert_eq!(
        json_reply(wrong_origin, StatusCode::FORBIDDEN, true).await["code"],
        "origin_required"
    );
    let wrong_body = origin(url.clone())
        .body(r#"{"refresh":true}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(
        json_reply(wrong_body, StatusCode::BAD_REQUEST, true).await["code"],
        "invalid_body"
    );
    let unknown = origin(recheck_path("zai:acct:00000000"))
        .send()
        .await
        .unwrap();
    assert_eq!(
        json_reply(unknown, StatusCode::NOT_FOUND, true).await,
        json!({"error":"That account was not found.","code":"unknown_account"})
    );

    let refreshed = origin(url.clone()).send().await.unwrap();
    let mut expected = row;
    let object = expected.as_object_mut().unwrap();
    object.shift_remove("hidden");
    object.shift_remove("trayHidden");
    assert_eq!(
        json_reply(refreshed, StatusCode::OK, true).await,
        json!({"account": expected})
    );
    let limited = origin(url).send().await.unwrap();
    assert_eq!(limited.headers()[header::RETRY_AFTER], "10");
    assert_eq!(
        json_reply(limited, StatusCode::TOO_MANY_REQUESTS, true).await,
        json!({
            "error":"This account was checked a moment ago. Try again shortly.",
            "code":"rate_limited", "retryAfterSeconds":10,
        })
    );

    let status = client
        .get(format!("{base}/api/app-updates/status"))
        .header(header::COOKIE, cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(
        json_reply(status, StatusCode::OK, true).await,
        json!({"job":null})
    );
    let cancel = origin(format!("{base}/api/app-updates/cancel"))
        .send()
        .await
        .unwrap();
    assert_eq!(
        json_reply(cancel, StatusCode::OK, true).await,
        json!({"job":null,"cancelling":false})
    );

    let retry_url = format!("{base}/api/app-updates/retry");
    let retry = origin(retry_url.clone()).send().await.unwrap();
    assert_eq!(
        json_reply(retry, StatusCode::CONFLICT, true).await,
        json!({"error":"There is nothing to retry.","job":null})
    );
    let retry_no_origin = signed(retry_url.clone()).send().await.unwrap();
    assert_eq!(retry_no_origin.status(), StatusCode::FORBIDDEN);
    let retry_no_type = client
        .post(retry_url.clone())
        .header(header::COOKIE, cookie)
        .header(header::ORIGIN, &base)
        .body("{}")
        .send()
        .await
        .unwrap();
    assert_eq!(retry_no_type.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let retry_bad_body = origin(retry_url)
        .body(r#"{"host":"foreign"}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(retry_bad_body.status(), StatusCode::BAD_REQUEST);

    let trash_dir = root.join("accounts");
    if !trash_dir.exists() {
        fs::create_dir(&trash_dir).unwrap();
        fs::set_permissions(&trash_dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let purge_id = "tr_0123456789abcdef";
    file(
        &trash_dir,
        "trash.json",
        json!({"version":1,"entries":[{
            "trashId":purge_id,"provider":"claude","accountId":"claude:work","label":"Work",
            "source":"inventory","hosts":{},"entry":{"id":"work","email":"person@example.test"},
            "trashedAt":"2026-11-19T00:00:00Z","purgeAfter":"2026-12-19T00:00:00Z",
            "state":"trashed"
        }]}),
    );
    let purge_url = format!("{base}/api/accounts/trash/{purge_id}/purge");
    let post = |cookie: &str, body: String| {
        client
            .post(&purge_url)
            .header(header::COOKIE, cookie)
            .header(header::ORIGIN, &base)
            .header(header::CONTENT_TYPE, "application/json")
            .body(body)
    };
    let issue = client
        .post(&purge_url)
        .header(header::COOKIE, cookie)
        .header(header::ORIGIN, &base)
        .header(header::CONTENT_TYPE, "application/json")
        .body("{}")
        .send()
        .await
        .unwrap();
    let issued_status = issue.status();
    let issued_text = issue.text().await.expect("issue body");
    assert_eq!(issued_status, StatusCode::OK, "issue: {issued_text}");
    let confirmation: Value = serde_json::from_str(&issued_text).expect("issue JSON");
    assert_eq!(confirmation["confirmation"]["expectsTyped"], "DELETE");
    let first = confirmation["confirmation"]["token"]
        .as_str()
        .expect("issued token")
        .to_owned();
    assert_eq!(first.len(), 43);
    let second = client
        .post(format!("{base}/api/auth/login"))
        .header(header::ORIGIN, &base)
        .header(header::CONTENT_TYPE, "application/json")
        .body(credentials.to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(second.status(), StatusCode::OK);
    let other_cookie = second.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let typed = json!({"confirmationToken": first, "confirm": "DELETE"}).to_string();
    for (holder, label) in [
        (other_cookie.as_str(), "another session"),
        (cookie, "the issuing session"),
    ] {
        let reply = post(holder, typed.clone()).send().await.unwrap();
        let status = reply.status();
        let text = reply.text().await.expect("stale body");
        let body: Value = serde_json::from_str(&text).expect("stale JSON");
        assert_eq!(status, StatusCode::CONFLICT, "{label}: {text}");
        assert_eq!(body["code"], "confirmation_stale", "{label}: {body}");
    }
    let issue = post(cookie, "{}".to_string()).send().await.unwrap();
    let issued_status = issue.status();
    let issued_text = issue.text().await.expect("second issue body");
    assert_eq!(issued_status, StatusCode::OK, "second issue: {issued_text}");
    let confirmation: Value = serde_json::from_str(&issued_text).expect("second issue JSON");
    let second_token = confirmation["confirmation"]["token"]
        .as_str()
        .expect("second token")
        .to_owned();
    assert_ne!(second_token, first);
    let untyped = json!({"confirmationToken": second_token, "confirm": "delete"}).to_string();
    let refused = post(cookie, untyped).send().await.unwrap();
    let status = refused.status();
    let text = refused.text().await.expect("untyped body");
    let body: Value = serde_json::from_str(&text).expect("untyped JSON");
    assert_eq!(status, StatusCode::BAD_REQUEST, "untyped: {text}");
    assert_eq!(body["code"], "invalid_body", "untyped: {body}");
    let purged = post(
        cookie,
        json!({"confirmationToken": second_token, "confirm": "DELETE"}).to_string(),
    )
    .send()
    .await
    .unwrap();
    let purged_status = purged.status();
    let purged_text = purged.text().await.expect("purged body");
    assert_eq!(purged_status, StatusCode::OK, "purged: {purged_text}");
    let purged_body: Value = serde_json::from_str(&purged_text).expect("purged JSON");
    assert_eq!(
        purged_body,
        json!({"purged":true,"trashId":purge_id}),
        "purged: {purged_body}"
    );
    let trash: Value =
        serde_json::from_slice(&fs::read(trash_dir.join("trash.json")).unwrap()).unwrap();
    assert_eq!(trash["entries"], json!([]), "{trash}");

    let mut request = format!("ws://{address}/ws").into_client_request().unwrap();
    request
        .headers_mut()
        .insert(header::ORIGIN, base.parse().unwrap());
    request
        .headers_mut()
        .insert(header::COOKIE, cookie.parse().unwrap());
    let (mut websocket, _) = connect_async(request).await.unwrap();
    let start = origin(format!("{base}/api/app-updates/start"))
        .send()
        .await
        .unwrap();
    let job = json_reply(start, StatusCode::ACCEPTED, true).await;
    let id = job["job"]["id"].as_str().unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        let mut running = false;
        loop {
            let event = websocket
                .next()
                .await
                .unwrap()
                .unwrap()
                .into_text()
                .unwrap();
            let event: Value = serde_json::from_str(&event).unwrap();
            if event["type"] != "app-update-job" || event["job"]["id"] != id {
                continue;
            }
            assert!(event["job"].get("results").is_none());
            if event["job"]["state"] != "running" {
                assert!(running);
                break;
            }
            running = true;
        }
    })
    .await
    .unwrap();
    drop(websocket);

    let pid = child.id().unwrap();
    assert!(
        Command::new("/bin/kill")
            .args(["-TERM", &pid.to_string()])
            .status()
            .await
            .unwrap()
            .success()
    );
    assert!(
        tokio::time::timeout(Duration::from_secs(5), child.wait())
            .await
            .unwrap()
            .unwrap()
            .success()
    );
}

struct HomeDashboard {
    child: tokio::process::Child,
    client: Client,
    base: String,
    context: Value,
}

impl HomeDashboard {
    async fn start(root: &Path) -> Self {
        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = socket.local_addr().unwrap();
        drop(socket);
        let package = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        let path = std::env::join_paths([root, Path::new("/usr/bin"), Path::new("/bin")]).unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_ai-account-center"))
            .args(["dashboard", "--no-open", "--host", "127.0.0.1", "--port"])
            .arg(address.port().to_string())
            .envs(
                [
                    "CCS_HOME",
                    "CCS_DIR",
                    "HOME",
                    "CODEX_HOME",
                    "CLAUDE_CONFIG_DIR",
                ]
                .map(|key| (key, root)),
            )
            .env("AAC_RUST_GROUP_HOME", "on")
            .env("AAC_RUST_GROUP_COLLECTION", "on")
            .env("AAC_RUST_GROUP_RENEWAL", "off")
            .env("AAC_AGENT_TRANSPORT", "off")
            .env("AAC_AGENT_PACKAGE_ROOT", package)
            .env("AAC_CURSOR_BILLING_ENABLED", "0")
            .env("AAC_STORE_SHARE_BACKUP_DIR", "off")
            .env("AAC_STATUS_DOORBELL", "off")
            .env("AAC_AGENT_REPORTS_DIR", root.join("reports"))
            .env("AAC_PM_MAIL_REGISTRY_DIR", root.join("mail"))
            .env("PATH", path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap()).lines();
        tokio::time::timeout(Duration::from_secs(10), async {
            while let Some(line) = output.next_line().await.unwrap() {
                if line == format!("aac-http public listening on {address}") {
                    return;
                }
            }
            panic!("public fixture exited before listening");
        })
        .await
        .unwrap();
        let base = format!("http://{address}");
        let client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();
        let cases: Value =
            serde_json::from_str(include_str!("../../../tests/spec/views/home/cases.json"))
                .unwrap();
        Self {
            child,
            client,
            base,
            context: cases["cases"][0]["ctx"].clone(),
        }
    }

    fn context(&self, platform: &str) -> String {
        let mut context = self.context.clone();
        context["platform"] = json!(platform);
        url::form_urlencoded::byte_serialize(context.to_string().as_bytes())
            .collect::<String>()
            .replace('+', "%20")
    }

    async fn read(&self, platform: &str, path: &str) -> Value {
        let reply = self
            .client
            .get(format!("{}{path}", self.base))
            .header("x-aac-home-context", self.context(platform))
            .send()
            .await
            .unwrap();
        json_reply(reply, StatusCode::OK, true).await
    }
}

#[tokio::test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "the fixture is a Linux-hosted dashboard; elsewhere that OS's own computer is the dashboard's (vm-ssh placement), so its aliased Mac is no longer remote"
)]
async fn a_start_answers_every_page_while_a_computer_is_slow() {
    for saved in [true, false] {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().canonicalize().unwrap();
        file(
            &root,
            "account-usage-accounts.json",
            json!({"version":2,"accounts":[
                {"id":"cursor:usage","provider":"cursor","platform":"ubuntu","label":"Fixture",
                 "credential":{"kind":"discover"}},
                saved_reading::source()
            ]}),
        );
        file(
            &root,
            "claude-desktop-profiles.json",
            json!({"version":1,"profiles":[{
                "id":"fixture-mac","email":"fixture@example.invalid",
                "mac":{"launcherName":"Claude Fixture",
                    "launcherPath":"/Applications/Claude Fixture.app",
                    "profilePath":"/Users/fixture/Library/Application Support/Claude-fixture",
                    "sshHost":host_alias("mac")}
            }]}),
        );
        let sampled_at = saved.then(|| {
            let now = i64::try_from(aac_store::engine::now_ms()).unwrap();
            let sampled_at = aac_num::ecma::to_iso_string(now - 7_200_000).unwrap();
            saved_reading::save(&root, &sampled_at, now).unwrap();
            sampled_at
        });
        file(
            &root,
            "config.yaml",
            json!({"agentTransportSsh":{"identityFile":root.join("fixture-key"),
                "knownHostsFile":root.join("fixture-known-hosts")}}),
        );
        for name in ["fixture-key", "fixture-known-hosts"] {
            fs::write(root.join(name), "fixture").unwrap();
            fs::set_permissions(root.join(name), fs::Permissions::from_mode(0o600)).unwrap();
        }
        fs::create_dir(root.join("run")).unwrap();
        fs::set_permissions(root.join("run"), fs::Permissions::from_mode(0o700)).unwrap();
        let pipes = [root.join("asked"), root.join("slow-computer")];
        let made = Command::new("mkfifo").args(&pipes).status().await.unwrap();
        assert!(made.success());
        let [asked, answer] = pipes.map(|pipe| {
            let both_ends = fs::OpenOptions::new().read(true).write(true).open(pipe);
            both_ends.unwrap()
        });
        let mut asked = tokio::net::unix::pipe::Receiver::from_file(asked).unwrap();
        aac_test_support::write_executable(
            root.join("ssh"),
            r#"#!/bin/sh
[ "$1" = -G ] && exit 0
root=$(dirname "$0")
case "$*" in
*'$1/plan-usage-history.json'*) mkdir "$root/once" 2>/dev/null || exit 1
    echo asked >"$root/asked"
    exec cat "$root/slow-computer" ;;
esac
exit 1
"#,
            0o700,
        )
        .unwrap();

        let mut dashboard = HomeDashboard::start(&root).await;
        let account = |shown: &Value, id: &str| {
            shown["accounts"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["id"] == id)
                .unwrap()
                .clone()
        };
        let as_saved = |shown: &Value, unread: &[&str]| {
            let measured = account(shown, "zai:usage");
            match &sampled_at {
                Some(at) => {
                    assert_eq!(measured["status"], "cached", "{measured}");
                    assert_eq!(measured["cacheReason"], "refresh_pending", "{measured}");
                    assert_eq!(measured["sampledAt"], json!(at), "{measured}");
                    assert_eq!(measured["windows"][0]["usedPercent"], 25, "{measured}");
                }
                None => {
                    assert_eq!(measured["status"], "unavailable", "{measured}");
                    assert_eq!(measured["windows"], json!([]), "{measured}");
                }
            }
            for id in unread {
                let unread = account(shown, id);
                assert_eq!(unread["status"], "unavailable", "{unread}");
                assert_eq!(unread["windows"], json!([]), "{unread}");
            }
        };
        let first = dashboard.read("mac", "/api/views/home?platform=mac").await;
        let unread = ["cursor:usage", "claude:fixture-mac"];
        as_saved(&first["dashboard"], &unread);
        let mut line = [0; 6];
        tokio::time::timeout(Duration::from_secs(10), asked.read_exact(&mut line))
            .await
            .expect("the first collection asks the slow computer")
            .unwrap();
        for (platform, unread) in [("mac", &unread[..]), ("windows", &unread[..1])] {
            let home = dashboard
                .read(platform, &format!("/api/views/home?platform={platform}"))
                .await;
            assert_eq!(home["view"]["version"], 3, "{}", home["decline"]);
            as_saved(&home["dashboard"], unread);
            as_saved(
                &dashboard
                    .read(
                        platform,
                        &format!("/api/accounts/dashboard?platform={platform}"),
                    )
                    .await,
                unread,
            );
            let at = home["dashboard"]["updatedAt"].as_str().unwrap();
            for id in ["zai:usage", "cursor:usage"] {
                let query = url::form_urlencoded::Serializer::new(String::new())
                    .append_pair("platform", platform)
                    .append_pair("id", id)
                    .append_pair("at", at)
                    .finish();
                let view = dashboard
                    .read(platform, &format!("/api/views/details?{query}"))
                    .await;
                assert_eq!(view["id"], id);
                let measured = saved && id == "zai:usage";
                assert_eq!(view["meters"] != json!([]), measured, "{view}");
                assert_eq!(view["state"] == "Unavailable", !measured, "{view}");
            }
        }
        dashboard.child.kill().await.unwrap();
        drop(answer);
    }
}

#[tokio::test]
async fn home_details_serves_the_dashboard_generation_without_inventing_usage() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().canonicalize().unwrap();
    file(
        &root,
        "account-usage-accounts.json",
        json!({"version":2,"accounts":[
            {"id":"cursor:usage","provider":"cursor","platform":"ubuntu","label":"Fixture",
             "credential":{"kind":"discover"}}
        ]}),
    );
    let mut dashboard = HomeDashboard::start(&root).await;
    let HomeDashboard { client, base, .. } = &dashboard;
    let context = &dashboard.context("mac");
    let home = client
        .get(format!("{base}/api/views/home?platform=mac&refresh=true"))
        .header("x-aac-home-context", context)
        .send()
        .await
        .unwrap();
    let home = json_reply(home, StatusCode::OK, true).await;
    let at = home["dashboard"]["updatedAt"].as_str().unwrap();
    assert_eq!(home["view"]["version"], 3);
    let details = |id: &str, at: &str| {
        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("platform", "mac")
            .append_pair("id", id)
            .append_pair("at", at)
            .finish();
        client
            .get(format!("{base}/api/views/details?{query}"))
            .header("x-aac-home-context", context)
    };
    let reply = details("cursor:usage", at).send().await.unwrap();
    assert_eq!(reply.status(), StatusCode::OK);
    assert_eq!(reply.headers()["x-aac-view"], "details@1");
    let view = json_reply(reply, StatusCode::OK, true).await;
    assert_eq!(view["id"], "cursor:usage");
    assert_eq!(view["state"], "Unavailable");
    assert_eq!(view["meters"], json!([]));
    for (id, at) in [("missing:fixture", at), ("cursor:usage", "stale")] {
        let reply = details(id, at).send().await.unwrap();
        assert_eq!(reply.status(), StatusCode::NOT_FOUND);
        assert_eq!(reply.headers()[header::CACHE_CONTROL], "no-store");
    }
    dashboard.child.kill().await.unwrap();
}

#[tokio::test]
async fn collection_off_answers_accounts_and_recheck_without_the_worker() {
    for env_override in [false, true] {
        rust_answers_disabled_collection(env_override, false, false).await;
    }
}

#[tokio::test]
async fn collection_off_preserves_the_saved_quota_reading() {
    rust_answers_disabled_collection(true, true, false).await;
}

#[tokio::test]
async fn public_auth_and_store_share_the_resolved_ccs_home() {
    rust_answers_disabled_collection(true, true, true).await;
}

async fn rust_answers_disabled_collection(env_override: bool, check_history: bool, linked: bool) {
    let fixture = tempfile::tempdir().unwrap();
    let home = fixture.path().canonicalize().unwrap();
    let root = if linked {
        let root = home.join("private");
        fs::create_dir(&root).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
        std::os::unix::fs::symlink(&root, home.join(".ccs")).unwrap();
        root
    } else {
        home.clone()
    };
    let password = "fixture-public-password";
    file(
        &root,
        "config.yaml",
        json!({
            "dashboard_auth":{"enabled":true,"username":"fixture-admin",
                "password_hash":bcrypt::hash(password, 4).unwrap()},
            "rustService":{"groups":{"collection":if env_override {"on"} else {"off"}}}
        }),
    );
    if check_history {
        seed_quota_history(&root);
    }
    let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = socket.local_addr().unwrap();
    drop(socket);
    let mut command = Command::new(env!("CARGO_BIN_EXE_ai-account-center"));
    command
        .args(["dashboard", "--no-open", "--host", "127.0.0.1", "--port"])
        .arg(address.port().to_string())
        .env("CCS_HOME", &home)
        .env("HOME", &home)
        .env("AAC_STORE_SHARE_BACKUP_DIR", "off")
        .env("AAC_STATUS_DOORBELL", "off")
        .env("AAC_TS_SIDECAR", root.join("worker-must-not-start.js"))
        .env("AAC_AGENT_TRANSPORT", "off")
        .env("AAC_RUST_GROUP_HOME", "off")
        .env("AAC_RUST_GROUP_USAGESNAPSHOT", "off")
        .env("AAC_RUST_GROUP_ANALYTICS_WRITERS", "off")
        .env("AAC_RUST_CUT_NATIVE_ROUTES", "on")
        .env_remove("AAC_RUST_GROUP_COLLECTION")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .kill_on_drop(true);
    if linked {
        command.env_remove("CCS_DIR");
    } else {
        command.env("CCS_DIR", &root);
    }
    if env_override {
        command.env("AAC_RUST_GROUP_COLLECTION", "off");
    }
    if check_history {
        command.env("AAC_RUST_STORE", "on");
    }
    let mut child = command.spawn().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap()).lines();
    tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(line) = output.next_line().await.unwrap() {
            if line == format!("aac-http public listening on {address}") {
                return;
            }
        }
        panic!("public fixture exited before listening");
    })
    .await
    .unwrap();

    assert!(
        aac_files::OwnedStore::claim_collection(&root).is_ok(),
        "disabled collection leaves the lease unclaimed"
    );
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let base = format!("http://{address}");
    let login = client
        .post(format!("{base}/api/auth/login"))
        .header(header::ORIGIN, &base)
        .header(header::CONTENT_TYPE, "application/json")
        .body(json!({"username":"fixture-admin","password":password}).to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(login.status(), StatusCode::OK);
    let cookie = login.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    for (method, path) in [
        (
            reqwest::Method::GET,
            "/api/accounts/dashboard?platform=windows",
        ),
        (reqwest::Method::HEAD, "/api/accounts/dashboard"),
        (reqwest::Method::POST, "/api/accounts/fixture:usage/recheck"),
    ] {
        let response = client
            .request(method.clone(), format!("{base}{path}"))
            .header(header::COOKIE, cookie)
            .header(header::ORIGIN, &base)
            .header(header::CONTENT_TYPE, "application/json")
            .body(if method == reqwest::Method::POST {
                "{}"
            } else {
                ""
            })
            .send()
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            StatusCode::SERVICE_UNAVAILABLE,
            "{method} {path}"
        );
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        if method == reqwest::Method::HEAD {
            assert!(response.bytes().await.unwrap().is_empty());
        } else {
            let body: Value = serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
            assert_eq!(
                body,
                json!({
                    "error":"Account usage collection is unavailable.",
                    "code":"collection_unavailable"
                })
            );
        }
    }
    if check_history {
        check_saved_quota_history(&client, &base, cookie).await;
    }
    let settings = client
        .get(format!("{base}/api/accounts/settings"))
        .header(header::COOKIE, cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(
        json_reply(settings, StatusCode::OK, true).await,
        json!({"refreshIntervalSeconds":60})
    );
    child.kill().await.unwrap();
    assert!(aac_files::OwnedStore::claim_collection(&root).is_ok());
}

fn seed_quota_history(root: &Path) {
    file(
        root,
        "account-usage-accounts.json",
        json!({"version":2,"accounts":[{
            "id":"fixture-account","provider":"zai","platform":"ubuntu","label":"Fixture",
            "credential":{"kind":"discover"}
        }]}),
    );
    let now = i64::try_from(aac_store::engine::now_ms()).unwrap();
    let sampled_at = aac_num::ecma::to_iso_string(now - 60_000).unwrap();
    let engine =
        aac_store::ops::open_engine(root.join("store").to_str().unwrap(), None, None).unwrap();
    let reading = json!({
        "id":"fixture-account","provider":"zai","email":"fixture@example.invalid",
        "platform":"ubuntu","source":"Saved fixture","status":"ok","sampledAt":sampled_at,
        "windows":[{"key":"five_hour","label":"5-hour limit","kind":"rate_limit","usedPercent":37}]
    });
    let recorded = aac_store::sampler::record_sample(&engine, &[reading], now).unwrap();
    assert_eq!(recorded.sampled, 1);
}

async fn check_saved_quota_history(client: &Client, base: &str, cookie: &str) {
    let history = client
        .get(format!(
            "{base}/api/usage/history?provider=zai&resolution=raw"
        ))
        .header(header::COOKIE, cookie)
        .send()
        .await
        .unwrap();
    let history = json_reply(history, StatusCode::OK, true).await;
    assert_eq!(history["series"].as_array().unwrap().len(), 1);
    assert_eq!(history["series"][0]["points"][0][2], 37);
    let analytics = client
        .get(format!(
            "{base}/api/accounts/analytics?platform=windows&range=7d&provider=zai&account=fixture-account&tz=UTC"
        ))
        .header(header::COOKIE, cookie)
        .send()
        .await
        .unwrap();
    let analytics = json_reply(analytics, StatusCode::OK, true).await;
    assert_eq!(
        (
            &analytics["history"]["status"],
            &analytics["history"]["sampleCount"]
        ),
        (&json!("unavailable"), &json!(1)),
        "Analytics must report unavailable coverage alongside the stored sample"
    );
    assert_eq!(analytics["summary"]["availableAccounts"], 0);
    assert_eq!(analytics["stale"], true);
    let account = &analytics["accounts"][0];
    assert_eq!(account["id"], "fixture-account");
    assert_eq!(account["status"], "unavailable");
    assert_eq!(account["windows"][0]["usedPercent"], Value::Null);
    assert_eq!(account["windows"][0]["points"][0]["usedPercent"], 37);

    let mut context = json!({
        "probe": aac_num::intl::probe(aac_num::intl::STYLES[1]),
        "zone": {"from":0,"to":aac_num::ecma::MAX_TIME,"offsets":[[0,0]]},
        "zoneName":"UTC\u{00a0}",
        "page":{"range":"7d"}
    });
    let mut encoded = String::new();
    for byte in context.to_string().bytes() {
        write!(encoded, "%{byte:02X}").unwrap();
    }
    context["probe"] = json!(aac_num::intl::probe(aac_num::intl::STYLES[0]));
    context["zoneName"] = json!("UTC (100% fixture)");
    let url = format!(
        "{base}/api/views/analytics?platform=windows&range=7d&provider=zai&account=fixture-account&tz=UTC"
    );
    for context_header in [encoded, context.to_string()] {
        let view = client
            .get(&url)
            .header(header::COOKIE, cookie)
            .header("x-aac-analytics-context", &context_header)
            .send()
            .await
            .unwrap();
        let view = json_reply(view, StatusCode::OK, true).await;
        assert_eq!(view["view"]["version"], 7);

        let head = client
            .head(&url)
            .header(header::COOKIE, cookie)
            .header("x-aac-analytics-context", &context_header)
            .send()
            .await
            .unwrap();
        assert_eq!(head.status(), StatusCode::OK);
        assert!(head.bytes().await.unwrap().is_empty());
    }

    let request = || {
        client
            .post(&url)
            .header(header::COOKIE, cookie)
            .header(header::CONTENT_TYPE, "application/json")
    };
    let mut malformed = Vec::new();
    let mut invalid = context.clone();
    invalid["dashboard"] = json!("not an object");
    malformed.push(("dashboard", invalid));
    let mut invalid = context.clone();
    invalid["dashboard"] = json!({"accounts": "not an array"});
    malformed.push(("dashboard.accounts", invalid));
    let mut invalid = context.clone();
    invalid["zone"] = json!([0, aac_num::ecma::MAX_TIME, [[0, 0]]]);
    malformed.push(("zone", invalid));
    let mut failures = Vec::new();
    for (field, invalid) in malformed {
        let encoded = invalid.to_string();
        let legacy = client
            .get(&url)
            .header(header::COOKIE, cookie)
            .header("x-aac-analytics-context", &encoded)
            .send()
            .await
            .unwrap();
        if legacy.status() == StatusCode::BAD_REQUEST {
            assert_eq!(
                json_reply(legacy, StatusCode::BAD_REQUEST, true).await["code"],
                "analytics_context_invalid",
                "{field}"
            );
        } else {
            failures.push((reqwest::Method::GET, field, legacy.status()));
        }

        let head = client
            .head(&url)
            .header(header::COOKIE, cookie)
            .header("x-aac-analytics-context", &encoded)
            .send()
            .await
            .unwrap();
        if head.status() != StatusCode::BAD_REQUEST {
            failures.push((reqwest::Method::HEAD, field, head.status()));
        }

        let reply = request()
            .header(header::ORIGIN, base)
            .body(encoded)
            .send()
            .await
            .unwrap();
        if reply.status() == StatusCode::BAD_REQUEST {
            let error = json_reply(reply, StatusCode::BAD_REQUEST, true).await;
            assert_eq!(
                error,
                json!({
                    "code": "analytics_context_invalid",
                    "error": "The page context is not the shape this view needs."
                }),
                "{field}"
            );
        } else {
            failures.push((reqwest::Method::POST, field, reply.status()));
        }
    }
    assert!(
        failures.is_empty(),
        "malformed Analytics contexts: {failures:?}"
    );

    context["dashboard"] = json!({"notes":"x".repeat(110 * 1024)});
    let view = request()
        .header(header::ORIGIN, base)
        .body(context.to_string())
        .send()
        .await
        .unwrap();
    let view = json_reply(view, StatusCode::OK, true).await;
    assert_eq!(view["view"]["version"], 7);
    assert_eq!(view["facts"]["key"], "7d");
    for origin in [None, Some("https://other.example.invalid")] {
        let mut denied = request();
        if let Some(origin) = origin {
            denied = denied.header(header::ORIGIN, origin);
        }
        let denied = denied.body("{}").send().await.unwrap();
        assert_eq!(
            json_reply(denied, StatusCode::FORBIDDEN, true).await["code"],
            "origin_required"
        );
    }
    let oversized = request()
        .header(header::ORIGIN, base)
        .body(" ".repeat(4 * 1024 * 1024 + 1))
        .send()
        .await
        .unwrap();
    assert_eq!(
        json_reply(oversized, StatusCode::PAYLOAD_TOO_LARGE, true).await["code"],
        "analytics_context_too_large"
    );
}
