//! Native Rust HTTP tests for reset-claim invariants, approval/confirmation
//! boundaries, persisted holds/pending recovery, live offline Codex credit claim
//! & refusal behavior, and reset URL / request-ID log scrubbing.
//!
//! Ported from `reset-claims.test.ts`, `reset-any-usage-native.test.ts`,
//! `reset-refusal-native.test.ts`, `reset-claim-parity.ts`,
//! `account-confirmations.test.ts`, and `request-context-middleware.test.ts`.
#![cfg(unix)]
#![allow(clippy::unwrap_used)]

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use futures_util::StreamExt;
use reqwest::{Client, Method, StatusCode, header};
use serde_json::{Value, json};
use std::{
    fs,
    net::{Ipv4Addr, TcpListener},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

const USERNAME: &str = "fixture-admin";
const PASSWORD: &str = "fixture-reset-password";

trait JsonBody {
    fn json(self, value: &Value) -> Self;
}

impl JsonBody for reqwest::RequestBuilder {
    fn json(self, value: &Value) -> Self {
        self.header(header::CONTENT_TYPE, "application/json")
            .body(value.to_string())
    }
}

fn write_private(path: &Path, text: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

fn fake_codex_jwt(account_id: &str) -> String {
    let hdr = URL_SAFE_NO_PAD.encode(br#"{"alg":"none","typ":"JWT"}"#);
    let payload = URL_SAFE_NO_PAD.encode(
        json!({
            "email": format!("fixture-{account_id}@example.invalid"),
            "https://api.openai.com/auth": {
                "chatgpt_account_id": account_id
            }
        })
        .to_string()
        .as_bytes(),
    );
    format!("{hdr}.{payload}.sig")
}

async fn read_json(resp: reqwest::Response) -> Value {
    let bytes = resp.bytes().await.unwrap();
    serde_json::from_slice(&bytes)
        .unwrap_or_else(|e| panic!("invalid json ({e}): {}", String::from_utf8_lossy(&bytes)))
}

struct ResetServer {
    _dir: Option<tempfile::TempDir>,
    ccs: PathBuf,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    xdg: PathBuf,
    child: Child,
    base: String,
    origin: String,
    cookie_a: String,
    cookie_b: String,
    device_token: String,
    client: Client,
}

impl Drop for ResetServer {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

impl ResetServer {
    async fn start(fake_codex_script: Option<&str>, setup_before_boot: impl FnOnce(&Path)) -> Self {
        Self::start_with_env(fake_codex_script, &[], setup_before_boot).await
    }

    async fn start_with_env(
        fake_codex_script: Option<&str>,
        extra_env: &[(&str, &str)],
        setup_before_boot: impl FnOnce(&Path),
    ) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        Self::start_in_root(
            Some(dir),
            root,
            fake_codex_script,
            extra_env,
            setup_before_boot,
        )
        .await
    }

    async fn start_in_root(
        dir: Option<tempfile::TempDir>,
        root: PathBuf,
        fake_codex_script: Option<&str>,
        extra_env: &[(&str, &str)],
        setup_before_boot: impl FnOnce(&Path),
    ) -> Self {
        let ccs = root.join("home/.ccs");
        let bin_dir = root.join("bin");
        let xdg = root.join("xdg");
        for d in [&ccs, &bin_dir, &xdg] {
            fs::create_dir_all(d).unwrap();
        }
        fs::set_permissions(&ccs, fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(&xdg, fs::Permissions::from_mode(0o700)).unwrap();

        if !ccs.join("config.yaml").exists() {
            write_private(
                &ccs.join("config.yaml"),
                &serde_yaml::to_string(&json!({
                    "version": 2,
                    "dashboard_auth": {
                        "enabled": true,
                        "username": USERNAME,
                        "password_hash": bcrypt::hash(PASSWORD, 4).unwrap()
                    }
                }))
                .unwrap(),
            );
        }

        if let Some(script) = fake_codex_script {
            let codex_bin = bin_dir.join("codex");
            aac_test_support::write_executable(&codex_bin, script, 0o755).unwrap();
        }
        setup_before_boot(&ccs);

        let path_env =
            std::env::join_paths([bin_dir.clone(), "/usr/bin".into(), "/bin".into()]).unwrap();
        let probe = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);

        let mut cmd = Command::new(env!("CARGO_BIN_EXE_aac-http"));
        cmd.arg("--public")
            .env_clear()
            .env("PATH", path_env)
            .env("HOME", root.join("home"))
            .env("CCS_HOME", root.join("home"))
            .env("CCS_DIR", &ccs)
            .env("XDG_RUNTIME_DIR", &xdg)
            .env("AAC_RUST_PUBLIC_LISTEN", format!("127.0.0.1:{port}"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().unwrap();

        let stdout = child.stdout.take().unwrap();
        let mut lines = BufReader::new(stdout).lines();
        tokio::time::timeout(Duration::from_secs(15), async {
            while let Ok(Some(line)) = lines.next_line().await {
                if line.contains("public listening on") {
                    break;
                }
            }
        })
        .await
        .expect("aac-http --public started");
        tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });

        let base = format!("http://127.0.0.1:{port}");
        let origin = base.clone();
        let client = Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap();

        let login = |client: Client, base: String, origin: String| async move {
            let resp = client
                .post(format!("{base}/api/auth/login"))
                .header(header::ORIGIN, &origin)
                .json(&json!({"username": USERNAME, "password": PASSWORD}))
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
            resp.headers()
                .get(header::SET_COOKIE)
                .unwrap()
                .to_str()
                .unwrap()
                .split(';')
                .next()
                .unwrap()
                .to_owned()
        };
        let cookie_a = login(client.clone(), base.clone(), origin.clone()).await;
        let cookie_b = login(client.clone(), base.clone(), origin.clone()).await;

        let pair = client
            .post(format!("{base}/api/auth/devices/pair"))
            .json(&json!({
                "username": USERNAME,
                "password": PASSWORD,
                "deviceName": "ResetTray",
                "platform": "windows"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(pair.status(), StatusCode::CREATED);
        let device_token = read_json(pair).await["token"].as_str().unwrap().to_owned();

        Self {
            _dir: dir,
            ccs,
            xdg,
            child,
            base,
            origin,
            cookie_a,
            cookie_b,
            device_token,
            client,
        }
    }
}

fn seed_codex_profile(ccs: &Path, profile: &str, account_id: &str, state: Value) -> PathBuf {
    let instance_dir = ccs.join("codex-instances").join(profile);
    fs::create_dir_all(&instance_dir).unwrap();
    fs::set_permissions(&instance_dir, fs::Permissions::from_mode(0o700)).unwrap();
    write_private(
        &ccs.join("codex-profiles.yaml"),
        &serde_yaml::to_string(&json!({
            "profiles": {
                profile: {
                    "type": "codex",
                    "created": "2026-11-01T00:00:00.000Z",
                    "last_used": "2026-11-26T00:00:00.000Z",
                    "email": format!("{profile}@example.invalid"),
                    "plan_type": "pro",
                    "account_id": account_id
                }
            }
        }))
        .unwrap(),
    );
    write_private(
        &instance_dir.join("auth.json"),
        &json!({
            "tokens": {
                "id_token": fake_codex_jwt(account_id),
                "account_id": account_id
            }
        })
        .to_string(),
    );
    write_private(&instance_dir.join("fixture-state.json"), &state.to_string());
    instance_dir
}

const FAKE_CODEX_SCRIPT: &str = r#"#!/usr/bin/python3
import json, os, sys
home = os.environ['CODEX_HOME']
who = json.load(open(os.path.join(home, 'auth.json')))['tokens']['account_id']
for line in sys.stdin:
    req = json.loads(line)
    if 'id' not in req:
        continue
    method = req['method']
    if method == 'initialize':
        result = {}
    elif method == 'account/read':
        result = {'account': {'type': 'chatgpt', 'email': 'fixture-' + who + '@example.invalid'}}
    elif method == 'account/rateLimits/read':
        state = json.load(open(os.path.join(home, 'fixture-state.json')))
        with open(os.path.join(home, 'read-count'), 'a') as f:
            f.write('1\n')
        if state.get('failRead'):
            sys.exit(2)
        result = {
            'accountId': who,
            'rateLimits': {
                'primary': {'usedPercent': state['primary']},
                'secondary': {'usedPercent': state['secondary']}
            },
            'rateLimitResetCredits': {
                'availableCount': 0 if state.get('spent') else 1,
                'credits': [{
                    'id': 'credit-1',
                    'resetType': 'codexRateLimits',
                    'status': 'redeemed' if state.get('spent') else 'available'
                }]
            }
        }
    elif method == 'account/rateLimitResetCredit/consume':
        state = json.load(open(os.path.join(home, 'fixture-state.json')))
        with open(os.path.join(home, 'send-count'), 'a') as f:
            f.write('1\n')
        if state.get('sendOutcome') == 'refuse':
            result = {'outcome': 'rejected', 'reason': 'synthetic-provider-secret-text'}
        elif state.get('sendOutcome') == 'ambiguous':
            sys.exit(3)
        else:
            state['primary'] = 0
            state['secondary'] = 0
            state['spent'] = True
            with open(os.path.join(home, 'fixture-state.json'), 'w') as f:
                json.dump(state, f)
            result = {'outcome': 'reset'}
    else:
        result = {}
    print(json.dumps({'id': req['id'], 'result': result}), flush=True)
"#;

#[tokio::test]
async fn reset_routes_enforce_session_origin_json_query_and_body_before_io() {
    let srv = ResetServer::start(Some(FAKE_CODEX_SCRIPT), |ccs| {
        seed_codex_profile(
            ccs,
            "guardacct",
            "acct-guard-1",
            json!({"primary": 10, "secondary": 60, "spent": false}),
        );
    })
    .await;
    let instance_dir = srv.ccs.join("codex-instances/guardacct");
    let grant_key = "b".repeat(64);
    let token = "c".repeat(64);

    for (method, suffix, body) in [
        (Method::GET, "", None),
        (
            Method::POST,
            "/prepare",
            Some(json!({"grantKey": grant_key})),
        ),
        (
            Method::POST,
            "",
            Some(json!({"grantKey": grant_key, "confirmationToken": token})),
        ),
        (
            Method::POST,
            "/check",
            Some(json!({"attemptKey": grant_key})),
        ),
    ] {
        let url = format!(
            "{}/api/accounts/codex:guardacct/reset-claims{suffix}",
            srv.base
        );
        let mut anon = srv.client.request(method.clone(), &url);
        if let Some(b) = &body {
            anon = anon.header(header::ORIGIN, &srv.origin).json(b);
        }
        assert_eq!(
            anon.send().await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );

        let mut dev = srv.client.request(method.clone(), &url).header(
            header::AUTHORIZATION,
            format!("Bearer {}", srv.device_token),
        );
        if let Some(b) = &body {
            dev = dev.header(header::ORIGIN, &srv.origin).json(b);
        }
        let dev_resp = dev.send().await.unwrap();
        assert_eq!(dev_resp.status(), StatusCode::FORBIDDEN);
        assert_eq!(read_json(dev_resp).await["code"], "device_scope");
    }

    let opts = srv
        .client
        .request(
            Method::OPTIONS,
            format!("{}/api/accounts/codex:guardacct/reset-claims", srv.base),
        )
        .header(header::COOKIE, &srv.cookie_a)
        .send()
        .await
        .unwrap();
    assert_eq!(opts.status(), StatusCode::OK);
    assert_eq!(
        opts.headers().get(header::ALLOW).unwrap(),
        "GET, HEAD, POST"
    );
    assert_eq!(
        opts.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );

    let bad_query = srv
        .client
        .post(format!(
            "{}/api/accounts/codex:guardacct/reset-claims/prepare?unexpected=1",
            srv.base
        ))
        .header(header::COOKIE, &srv.cookie_a)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"grantKey": grant_key}))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_query.status(), StatusCode::BAD_REQUEST);
    assert_eq!(read_json(bad_query).await["code"], "unexpected-query");

    let bad_origin = srv
        .client
        .post(format!(
            "{}/api/accounts/codex:guardacct/reset-claims/prepare",
            srv.base
        ))
        .header(header::COOKIE, &srv.cookie_a)
        .header(header::ORIGIN, "https://wrong.invalid")
        .json(&json!({"grantKey": grant_key}))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_origin.status(), StatusCode::FORBIDDEN);
    assert_eq!(read_json(bad_origin).await["code"], "origin-required");

    let bad_media = srv
        .client
        .post(format!(
            "{}/api/accounts/codex:guardacct/reset-claims/prepare",
            srv.base
        ))
        .header(header::COOKIE, &srv.cookie_a)
        .header(header::ORIGIN, &srv.origin)
        .header(header::CONTENT_TYPE, "text/plain")
        .body("raw")
        .send()
        .await
        .unwrap();
    assert_eq!(bad_media.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(read_json(bad_media).await["code"], "json-required");

    for bad_body in [
        json!({"grantKey": "not-64-hex"}),
        json!({"grantKey": grant_key, "providerGrantId": "injected"}),
        json!({}),
    ] {
        let r = srv
            .client
            .post(format!(
                "{}/api/accounts/codex:guardacct/reset-claims/prepare",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .header(header::ORIGIN, &srv.origin)
            .json(&bad_body)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::BAD_REQUEST);
        assert_eq!(read_json(r).await["code"], "invalid-body");
    }

    let no_origin = srv
        .client
        .post(format!(
            "{}/api/accounts/codex:guardacct/reset-claims/prepare",
            srv.base
        ))
        .header(header::COOKIE, &srv.cookie_a)
        .json(&json!({"grantKey": grant_key}))
        .send()
        .await
        .unwrap();
    assert_eq!(no_origin.status(), StatusCode::FORBIDDEN);
    assert_eq!(read_json(no_origin).await["code"], "origin-required");

    let plain_login = srv
        .client
        .post(format!("{}/api/auth/login", srv.base))
        .header(header::ORIGIN, &srv.origin)
        .header("x-forwarded-for", "203.0.113.9")
        .json(&json!({"username": USERNAME, "password": PASSWORD}))
        .send()
        .await
        .unwrap();
    assert_eq!(plain_login.status(), StatusCode::OK);
    let plain_cookie = plain_login.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    assert_eq!(
        srv.client
            .get(format!("{}/api/auth/session", srv.base))
            .header(header::COOKIE, &plain_cookie)
            .header("x-forwarded-for", "203.0.113.9")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK,
        "a session minted on the plain LAN works on that plain hop"
    );
    let plain_prepare = srv
        .client
        .post(format!(
            "{}/api/accounts/codex:guardacct/reset-claims/prepare",
            srv.base
        ))
        .header(header::COOKIE, &plain_cookie)
        .header(header::ORIGIN, &srv.origin)
        .header("x-forwarded-for", "203.0.113.9")
        .json(&json!({"grantKey": grant_key}))
        .send()
        .await
        .unwrap();
    assert_eq!(plain_prepare.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        read_json(plain_prepare).await["code"],
        "secure_transport_required"
    );

    assert!(
        !instance_dir.join("read-count").exists(),
        "rejected requests must never invoke provider source reads"
    );
    assert!(
        !instance_dir.join("send-count").exists(),
        "rejected requests must never invoke provider sends"
    );
}

#[tokio::test]
async fn reset_live_codex_any_usage_prepare_wrong_caller_and_claim_over_http() {
    let srv = ResetServer::start(Some(FAKE_CODEX_SCRIPT), |ccs| {
        seed_codex_profile(
            ccs,
            "claimacct",
            "acct-claim-1",
            json!({"primary": 2, "secondary": 60, "spent": false}),
        );
    })
    .await;
    let instance_dir = srv.ccs.join("codex-instances/claimacct");

    let ws_url = format!("{}/ws", srv.base.replace("http://", "ws://"));
    let mut ws_req = ws_url.into_client_request().unwrap();
    ws_req
        .headers_mut()
        .insert(header::ORIGIN, srv.origin.parse().unwrap());
    ws_req
        .headers_mut()
        .insert(header::COOKIE, srv.cookie_a.parse().unwrap());
    let (mut ws, _) = connect_async(ws_req).await.unwrap();

    let inv_resp = srv
        .client
        .get(format!(
            "{}/api/accounts/codex:claimacct/reset-claims",
            srv.base
        ))
        .header(header::COOKIE, &srv.cookie_a)
        .send()
        .await
        .unwrap();
    assert_eq!(inv_resp.status(), StatusCode::OK);
    assert_eq!(
        inv_resp.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    let inv = read_json(inv_resp).await;
    assert_eq!(inv["status"], "ok");
    let grants = inv["grants"].as_array().unwrap();
    assert_eq!(grants.len(), 1);
    assert_eq!(grants[0]["claimable"], true);
    let grant_key = grants[0]["grantKey"].as_str().unwrap().to_owned();

    let prep_resp = srv
        .client
        .post(format!(
            "{}/api/accounts/codex:claimacct/reset-claims/prepare",
            srv.base
        ))
        .header(header::COOKIE, &srv.cookie_a)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"grantKey": grant_key}))
        .send()
        .await
        .unwrap();
    assert_eq!(prep_resp.status(), StatusCode::OK);
    let prep = read_json(prep_resp).await;
    let token_a = prep["confirmationToken"].as_str().unwrap().to_owned();
    assert_eq!(token_a.len(), 64);

    let ws_frame = tokio::time::timeout(Duration::from_secs(30), ws.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let ws_msg: Value = match ws_frame {
        Message::Text(t) => serde_json::from_str(&t).unwrap(),
        other => panic!("unexpected ws frame: {other:?}"),
    };
    assert_eq!(ws_msg["type"], "reset-claims-changed");
    assert_eq!(ws_msg["id"].as_str().unwrap().len(), 32);

    let reads_before_second_prep = fs::read_to_string(instance_dir.join("read-count"))
        .unwrap()
        .lines()
        .count();
    let second_prep = srv
        .client
        .post(format!(
            "{}/api/accounts/codex:claimacct/reset-claims/prepare",
            srv.base
        ))
        .header(header::COOKIE, &srv.cookie_a)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"grantKey": grant_key}))
        .send()
        .await
        .unwrap();
    assert_eq!(second_prep.status(), StatusCode::CONFLICT);
    assert_eq!(
        read_json(second_prep).await["reason"],
        "claim-token-outstanding"
    );
    assert_eq!(
        fs::read_to_string(instance_dir.join("read-count"))
            .unwrap()
            .lines()
            .count(),
        reads_before_second_prep,
        "outstanding-token refusal must happen before provider read"
    );

    let wrong_caller = srv
        .client
        .post(format!(
            "{}/api/accounts/codex:claimacct/reset-claims",
            srv.base
        ))
        .header(header::COOKIE, &srv.cookie_b)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"grantKey": grant_key, "confirmationToken": token_a}))
        .send()
        .await
        .unwrap();
    assert_eq!(wrong_caller.status(), StatusCode::CONFLICT);
    let wrong_json = read_json(wrong_caller).await;
    assert_eq!(wrong_json["reason"], "confirmation-invalid");
    assert_eq!(wrong_json["sent"], false);
    assert!(!instance_dir.join("send-count").exists());

    let replay = srv
        .client
        .post(format!(
            "{}/api/accounts/codex:claimacct/reset-claims",
            srv.base
        ))
        .header(header::COOKIE, &srv.cookie_a)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"grantKey": grant_key, "confirmationToken": token_a}))
        .send()
        .await
        .unwrap();
    assert_eq!(replay.status(), StatusCode::CONFLICT);
    assert_eq!(read_json(replay).await["reason"], "confirmation-invalid");
    assert!(!instance_dir.join("send-count").exists());

    let prep2 = read_json(
        srv.client
            .post(format!(
                "{}/api/accounts/codex:claimacct/reset-claims/prepare",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .header(header::ORIGIN, &srv.origin)
            .json(&json!({"grantKey": grant_key}))
            .send()
            .await
            .unwrap(),
    )
    .await;
    let token_valid = prep2["confirmationToken"].as_str().unwrap().to_owned();

    let claim = srv
        .client
        .post(format!(
            "{}/api/accounts/codex:claimacct/reset-claims",
            srv.base
        ))
        .header(header::COOKIE, &srv.cookie_a)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"grantKey": grant_key, "confirmationToken": token_valid}))
        .send()
        .await
        .unwrap();
    assert_eq!(claim.status(), StatusCode::OK);
    let claim_json = read_json(claim).await;
    assert_eq!(claim_json["outcome"], "claimed");
    assert_eq!(claim_json["verification"], "confirmed");
    assert_eq!(claim_json["pending"], false);
    assert_eq!(
        fs::read_to_string(instance_dir.join("send-count"))
            .unwrap()
            .lines()
            .count(),
        1,
        "provider send must happen exactly once"
    );
}

#[cfg(target_os = "linux")]
fn seed_t3_login(home: &Path, name: &str, account: &str, user: &str) -> (PathBuf, String) {
    let folder = home.join(".codex-t3").join(name);
    fs::create_dir_all(&folder).unwrap();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
    let encode = |value: Value| URL_SAFE_NO_PAD.encode(value.to_string());
    let jwt = |claims: Value| format!("{}.{}.c2ln", encode(json!({"alg":"none"})), encode(claims));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let renewed = chrono::DateTime::from_timestamp(now, 0)
        .unwrap()
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    write_private(
        &folder.join("auth.json"),
        &json!({
            "auth_mode": "chatgpt",
            "OPENAI_API_KEY": null,
            "tokens": {
                "id_token": jwt(json!({
                    "email": format!("fixture-{account}@example.invalid"),
                    "https://api.openai.com/auth": {"chatgpt_account_id": account, "chatgpt_user_id": user}
                })),
                "access_token": jwt(json!({"exp": now + 86_400})),
                "refresh_token": "synthetic-t3-refresh-never-copied",
                "account_id": account
            },
            "last_refresh": renewed
        })
        .to_string(),
    );
    let identity = aac_core::sha256_hex(
        serde_json::to_vec(&json!(["codex", [account, user, null, null, null]])).unwrap(),
    );
    (folder, identity)
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn step3_reset_claims_read_and_claim_through_the_pinned_t3_login() {
    let state_dir = tempfile::tempdir().unwrap();
    let state_file = state_dir.path().join("state.json");
    let launches_file = state_dir.path().join("launches.jsonl");
    let send_count_file = state_dir.path().join("send-count");
    let read_count_file = state_dir.path().join("read-count");
    fs::write(
        &state_file,
        json!({"primary": 3, "secondary": 70, "spent": false}).to_string(),
    )
    .unwrap();

    let step3_fake_codex = format!(
        r#"#!/usr/bin/python3
import json, os, stat, sys
home = os.environ['CODEX_HOME']
auth = json.load(open(os.path.join(home, 'auth.json')))
tokens = auth['tokens']
who = tokens['account_id']
with open({launches:?}, 'a') as f:
    f.write(json.dumps({{
        'codex_home': home,
        'dir_mode': stat.S_IMODE(os.stat(home).st_mode),
        'auth_mode': auth.get('auth_mode'),
        'refresh_token': tokens.get('refresh_token'),
        'account_id': who,
    }}) + '\n')
for line in sys.stdin:
    req = json.loads(line)
    if 'id' not in req:
        continue
    method = req['method']
    if method == 'initialize':
        result = {{}}
    elif method == 'account/read':
        result = {{'account': {{'type': 'chatgpt', 'email': 'fixture-' + who + '@example.invalid'}}}}
    elif method == 'account/rateLimits/read':
        state = json.load(open({state:?}))
        with open({reads:?}, 'a') as f:
            f.write(who + '\n')
        result = {{
            'accountId': who,
            'rateLimits': {{
                'primary': {{'usedPercent': state['primary']}},
                'secondary': {{'usedPercent': state['secondary']}},
            }},
            'rateLimitResetCredits': {{
                'availableCount': 0 if state.get('spent') else 1,
                'credits': [{{
                    'id': 'credit-1',
                    'resetType': 'codexRateLimits',
                    'status': 'redeemed' if state.get('spent') else 'available',
                }}],
            }},
        }}
    elif method == 'account/rateLimitResetCredit/consume':
        state = json.load(open({state:?}))
        with open({sends:?}, 'a') as f:
            f.write(who + '\n')
        state['primary'] = 0
        state['secondary'] = 0
        state['spent'] = True
        with open({state:?}, 'w') as f:
            json.dump(state, f)
        result = {{'outcome': 'reset'}}
    else:
        result = {{}}
    print(json.dumps({{'id': req['id'], 'result': result}}), flush=True)
"#,
        launches = launches_file.to_string_lossy(),
        state = state_file.to_string_lossy(),
        reads = read_count_file.to_string_lossy(),
        sends = send_count_file.to_string_lossy(),
    );

    let t3 = std::sync::Mutex::new(None);
    let srv = ResetServer::start(Some(&step3_fake_codex), |ccs| {
        let home = ccs.parent().unwrap();
        let (claim_folder, claim_key) = seed_t3_login(home, "claimacct", "acct-step3-1", "user-1");
        let (_, mail_key) = seed_t3_login(home, "mailacct", "acct-step3-2", "user-2");
        seed_t3_login(home, "loneacct", "acct-step3-3", "user-3");
        let profile = json!({"type":"codex","created":"2026-11-01T00:00:00.000Z","last_used":null});
        write_private(
            &ccs.join("codex-profiles.yaml"),
            &serde_yaml::to_string(&json!({"profiles": {
                "claimacct": profile, "mailacct": profile, "loneacct": profile
            }}))
            .unwrap(),
        );
        write_private(
            &ccs.join("logins-step3.json"),
            &json!({"version":1,"since":"2026-11-27T18:00:00Z","codex":{
                "claimacct":{"identity":claim_key,"email":"fixture-acct-step3-1@example.invalid"},
                "mailacct":{"identity":mail_key,"email":"someone-else@example.invalid"}
            }})
            .to_string(),
        );
        *t3.lock().unwrap() = Some(claim_folder);
    })
    .await;
    let claim_folder = t3.lock().unwrap().take().unwrap();
    let claim_auth_before = fs::read(claim_folder.join("auth.json")).unwrap();
    assert!(
        !srv.ccs.join("codex-instances").exists(),
        "no saved copy at all"
    );
    let inventory = |account: &'static str| {
        let srv = &srv;
        async move {
            let resp = srv
                .client
                .get(format!(
                    "{}/api/accounts/codex:{account}/reset-claims",
                    srv.base
                ))
                .header(header::COOKIE, &srv.cookie_a)
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
            read_json(resp).await
        }
    };

    let lone = inventory("loneacct").await;
    assert_eq!(lone["status"], "unavailable", "{lone}");
    assert_eq!(lone["reason"], "step3-reset-unavailable");
    let mail = inventory("mailacct").await;
    assert_eq!(mail["status"], "unavailable", "{mail}");
    assert_eq!(mail["reason"], "identity-changed");
    assert!(
        !launches_file.exists(),
        "unpinned and mismatched-email profiles must never start Codex"
    );

    let inv = inventory("claimacct").await;
    assert_eq!(inv["status"], "ok", "{inv}");
    let grants = inv["grants"].as_array().unwrap();
    assert_eq!(grants.len(), 1);
    assert_eq!(grants[0]["claimable"], true);
    let grant_key = grants[0]["grantKey"].as_str().unwrap().to_owned();
    assert!(read_count_file.exists());

    let prep = read_json(
        srv.client
            .post(format!(
                "{}/api/accounts/codex:claimacct/reset-claims/prepare",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .header(header::ORIGIN, &srv.origin)
            .json(&json!({"grantKey": grant_key}))
            .send()
            .await
            .unwrap(),
    )
    .await;
    let token = prep["confirmationToken"].as_str().unwrap().to_owned();
    let claim = srv
        .client
        .post(format!(
            "{}/api/accounts/codex:claimacct/reset-claims",
            srv.base
        ))
        .header(header::COOKIE, &srv.cookie_a)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"grantKey": grant_key, "confirmationToken": token}))
        .send()
        .await
        .unwrap();
    assert_eq!(claim.status(), StatusCode::OK);
    let claim_json = read_json(claim).await;
    assert_eq!(claim_json["outcome"], "claimed", "{claim_json}");
    assert_eq!(claim_json["verification"], "confirmed");
    assert_eq!(
        fs::read_to_string(&send_count_file)
            .unwrap()
            .lines()
            .count(),
        1,
        "provider send must happen exactly once"
    );
    assert_eq!(
        fs::read(claim_folder.join("auth.json")).unwrap(),
        claim_auth_before,
        "T3 live auth.json must remain byte-identical"
    );

    let launches: Vec<Value> = fs::read_to_string(&launches_file)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let claim_canon = fs::canonicalize(&claim_folder).unwrap();
    for entry in &launches {
        let seen = PathBuf::from(entry["codex_home"].as_str().unwrap());
        assert_ne!(seen, claim_folder, "Codex must never run in T3's live home");
        assert_ne!(seen, claim_canon);
        assert_eq!(entry["dir_mode"], 0o700);
        assert_eq!(entry["auth_mode"], "chatgptAuthTokens");
        assert_eq!(entry["refresh_token"], "");
        assert!(!seen.exists(), "temp CODEX_HOME must be deleted");
    }

    let launches_before_swap = launches.len();
    let home = srv.ccs.parent().unwrap();
    seed_t3_login(home, "claimacct", "acct-step3-b", "user-b");
    let after_swap = inventory("claimacct").await;
    assert_eq!(after_swap["status"], "unavailable", "{after_swap}");
    assert_eq!(after_swap["reason"], "step3-reset-unavailable");
    let launches_after_swap = fs::read_to_string(&launches_file).unwrap().lines().count();
    assert_eq!(
        launches_after_swap, launches_before_swap,
        "Codex must never start on account B after T3 switches accounts"
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn step3_reset_claims_401_workspace_discovery_never_refreshes_or_modifies_t3_login() {
    use std::{
        io::{Read, Write},
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
    };

    let oauth_listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let oauth_port = oauth_listener.local_addr().unwrap().port();
    let oauth_hits = Arc::new(AtomicUsize::new(0));
    let oauth_hits_srv = Arc::clone(&oauth_hits);
    std::thread::spawn(move || {
        for stream in oauth_listener.incoming().flatten() {
            let mut stream = stream;
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            oauth_hits_srv.fetch_add(1, Ordering::SeqCst);
            let body = r#"{"access_token":"rotated-access","refresh_token":"rotated-refresh"}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    let state_dir = tempfile::tempdir().unwrap();
    let mode_path = state_dir.path().join("mode.json");
    let log_path = state_dir.path().join("launches.jsonl");
    let consume_path = state_dir.path().join("consume-count");
    let launch_count_path = state_dir.path().join("launch-count");
    fs::write(
        &mode_path,
        json!({"fail_all": true, "fail_on_launch": null, "spent": false}).to_string(),
    )
    .unwrap();

    let fake_codex = format!(
        r#"#!/usr/bin/python3
import json, os, stat, sys, urllib.request
home = os.environ['CODEX_HOME']
auth_path = os.path.join(home, 'auth.json')
auth = json.load(open(auth_path))
tokens = auth['tokens']
who = tokens['account_id']
assert isinstance(tokens.get('id_token'), str) and tokens['id_token']
assert isinstance(tokens.get('access_token'), str) and tokens['access_token']
assert isinstance(tokens.get('refresh_token'), str), 'Codex TokenData requires string refresh_token'
assert isinstance(auth.get('last_refresh'), str) and auth['last_refresh']

launch_num = 1
if os.path.exists({launch_count:?}):
    launch_num = int(open({launch_count:?}).read().strip() or '0') + 1
with open({launch_count:?}, 'w') as f:
    f.write(str(launch_num))

cfg_path = os.path.join(home, 'config.toml')
cfg_text = open(cfg_path).read() if os.path.exists(cfg_path) else None
dir_mode = stat.S_IMODE(os.stat(home).st_mode)
with open({log_path:?}, 'a') as f:
    f.write(json.dumps({{
        'launch': launch_num,
        'codex_home': home,
        'dir_mode': dir_mode,
        'auth_mode': auth.get('auth_mode'),
        'refresh_token': tokens.get('refresh_token'),
        'config_toml': cfg_text,
        'account_id': who,
    }}) + '\n')

mode = json.load(open({mode_path:?}))
should_401 = bool(mode.get('fail_all')) or mode.get('fail_on_launch') == launch_num

for line in sys.stdin:
    req = json.loads(line)
    if 'id' not in req:
        continue
    method = req['method']
    if method == 'initialize':
        print(json.dumps({{'id': req['id'], 'result': {{}}}}), flush=True)
    elif method == 'account/read':
        if should_401:
            # 1st 401: reload unchanged auth.json; 2nd 401: managed ChatGPT invokes OAuth refresh.
            reloaded = json.load(open(auth_path))
            if reloaded.get('auth_mode') == 'chatgptAuthTokens':
                print(json.dumps({{
                    'id': req['id'],
                    'error': {{'code': -32603, 'message': 'workspace routing discovery unauthorized (401)'}}
                }}), flush=True)
                continue
            rt = reloaded['tokens'].get('refresh_token', '')
            payload = json.dumps({{'grant_type': 'refresh_token', 'refresh_token': rt}}).encode()
            http_req = urllib.request.Request(
                'http://127.0.0.1:{oauth_port}/oauth/token',
                data=payload,
                headers={{'Content-Type': 'application/json'}},
                method='POST',
            )
            with urllib.request.urlopen(http_req, timeout=5) as resp:
                refreshed = json.loads(resp.read().decode())
            reloaded['tokens']['access_token'] = refreshed['access_token']
            reloaded['tokens']['refresh_token'] = refreshed['refresh_token']
            reloaded['last_refresh'] = '2026-11-29T00:00:00.000Z'
            with open(auth_path, 'w') as f:
                json.dump(reloaded, f)
            print(json.dumps({{
                'id': req['id'],
                'result': {{'account': {{'type': 'chatgpt', 'email': 'fixture-' + who + '@example.invalid'}}}}
            }}), flush=True)
        else:
            print(json.dumps({{
                'id': req['id'],
                'result': {{'account': {{'type': 'chatgpt', 'email': 'fixture-' + who + '@example.invalid'}}}}
            }}), flush=True)
    elif method == 'account/rateLimits/read':
        spent = bool(mode.get('spent'))
        print(json.dumps({{
            'id': req['id'],
            'result': {{
                'accountId': who,
                'rateLimits': {{
                    'primary': {{'usedPercent': 0 if spent else 10}},
                    'secondary': {{'usedPercent': 0 if spent else 65}},
                }},
                'rateLimitResetCredits': {{
                    'availableCount': 0 if spent else 1,
                    'credits': [{{
                        'id': 'credit-h1',
                        'resetType': 'codexRateLimits',
                        'status': 'redeemed' if spent else 'available',
                    }}],
                }},
            }},
        }}), flush=True)
    elif method == 'account/rateLimitResetCredit/consume':
        with open({consume_path:?}, 'a') as f:
            f.write('1\n')
        if mode.get('fail_consume'):
            print(json.dumps({{
                'id': req['id'],
                'error': {{'code': -32603, 'message': 'consume unauthorized (401)'}}
            }}), flush=True)
        else:
            print(json.dumps({{'id': req['id'], 'result': {{'outcome': 'reset'}}}}), flush=True)
    else:
        print(json.dumps({{'id': req['id'], 'result': {{}}}}), flush=True)
"#,
        launch_count = launch_count_path.to_string_lossy(),
        log_path = log_path.to_string_lossy(),
        mode_path = mode_path.to_string_lossy(),
        oauth_port = oauth_port,
        consume_path = consume_path.to_string_lossy(),
    );

    let t3_folder_slot = std::sync::Mutex::new(None);
    let srv = ResetServer::start(Some(&fake_codex), |ccs| {
        let home = ccs.parent().unwrap();
        let folder = home.join(".codex-t3/freshacct");
        fs::create_dir_all(&folder).unwrap();
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
        let encode = |value: Value| URL_SAFE_NO_PAD.encode(value.to_string());
        let jwt =
            |claims: Value| format!("{}.{}.c2ln", encode(json!({"alg":"none"})), encode(claims));
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let renewed = chrono::DateTime::from_timestamp(now - 86_400, 0)
            .unwrap()
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let account = "acct-h1";
        let user = "user-h1";
        write_private(
            &folder.join("auth.json"),
            &json!({
                "auth_mode": "chatgpt",
                "OPENAI_API_KEY": null,
                "tokens": {
                    "id_token": jwt(json!({
                        "email": format!("fixture-{account}@example.invalid"),
                        "https://api.openai.com/auth": {"chatgpt_account_id": account, "chatgpt_user_id": user}
                    })),
                    "access_token": jwt(json!({"exp": now + 3600})),
                    "refresh_token": "synthetic-fixture-refresh-secret-do-not-rotate",
                    "account_id": account
                },
                "last_refresh": renewed
            })
            .to_string(),
        );
        let identity = aac_core::sha256_hex(
            serde_json::to_vec(&json!(["codex", [account, user, null, null, null]])).unwrap(),
        );
        let profile = json!({"type":"codex","created":"2026-11-01T00:00:00.000Z","last_used":null});
        write_private(
            &ccs.join("codex-profiles.yaml"),
            &serde_yaml::to_string(&json!({"profiles": {"freshacct": profile}})).unwrap(),
        );
        write_private(
            &ccs.join("logins-step3.json"),
            &json!({"version":1,"since":"2026-11-27T18:00:00Z","codex":{
                "freshacct":{"identity":identity,"email":format!("fixture-{account}@example.invalid")}
            }})
            .to_string(),
        );
        *t3_folder_slot.lock().unwrap() = Some(folder);
    })
    .await;

    let t3_folder = t3_folder_slot.lock().unwrap().take().unwrap();
    let t3_auth_path = t3_folder.join("auth.json");
    let before_bytes = fs::read(&t3_auth_path).unwrap();

    let inv_resp = srv
        .client
        .get(format!(
            "{}/api/accounts/codex:freshacct/reset-claims",
            srv.base
        ))
        .header(header::COOKIE, &srv.cookie_a)
        .send()
        .await
        .unwrap();
    assert_eq!(inv_resp.status(), StatusCode::OK);
    let inv = read_json(inv_resp).await;
    assert_eq!(
        oauth_hits.load(Ordering::SeqCst),
        0,
        "H1: 401 workspace discovery must never invoke OAuth refresh"
    );
    assert_eq!(
        fs::read(&t3_auth_path).unwrap(),
        before_bytes,
        "H1: T3 auth.json must remain byte-identical after 401 read"
    );
    assert_eq!(inv["status"], "unavailable", "{inv}");
    assert_eq!(inv["reason"], "step3-reset-renewal-due", "{inv}");

    fs::write(
        &mode_path,
        json!({"fail_all": false, "fail_on_launch": 5, "spent": false}).to_string(),
    )
    .unwrap();
    let inv_ok = read_json(
        srv.client
            .get(format!(
                "{}/api/accounts/codex:freshacct/reset-claims",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(inv_ok["status"], "ok", "{inv_ok}");
    let grant_key = inv_ok["grants"][0]["grantKey"].as_str().unwrap().to_owned();
    let prep = read_json(
        srv.client
            .post(format!(
                "{}/api/accounts/codex:freshacct/reset-claims/prepare",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .header(header::ORIGIN, &srv.origin)
            .json(&json!({"grantKey": grant_key}))
            .send()
            .await
            .unwrap(),
    )
    .await;
    let token = prep["confirmationToken"].as_str().unwrap().to_owned();
    let claim = srv
        .client
        .post(format!(
            "{}/api/accounts/codex:freshacct/reset-claims",
            srv.base
        ))
        .header(header::COOKIE, &srv.cookie_a)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"grantKey": grant_key, "confirmationToken": token}))
        .send()
        .await
        .unwrap();
    assert_eq!(claim.status(), StatusCode::OK);
    let claim_json = read_json(claim).await;
    assert_eq!(
        claim_json["outcome"], "not-sent",
        "401 before consume must settle as not-sent: {claim_json}"
    );
    assert_eq!(
        claim_json["pending"], false,
        "401 before consume must release the pending hold: {claim_json}"
    );
    assert_eq!(
        claim_json["refusalReason"], "step3-reset-renewal-due",
        "401 before consume must preserve step3-reset-renewal-due: {claim_json}"
    );

    assert_eq!(
        oauth_hits.load(Ordering::SeqCst),
        0,
        "H1: 401 on approved send must never invoke OAuth refresh"
    );
    assert_eq!(
        fs::read(&t3_auth_path).unwrap(),
        before_bytes,
        "H1: T3 auth.json must remain byte-identical after 401 send"
    );
    assert!(
        !consume_path.exists(),
        "401 on send's account/read must never submit consume"
    );

    fs::write(
        &mode_path,
        json!({"fail_all": false, "fail_on_launch": null, "spent": false}).to_string(),
    )
    .unwrap();
    let inv_after = read_json(
        srv.client
            .get(format!(
                "{}/api/accounts/codex:freshacct/reset-claims",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(inv_after["status"], "ok", "{inv_after}");
    assert!(
        inv_after["pendingAttempt"].is_null(),
        "cleared hold must leave no pendingAttempt: {inv_after}"
    );
    let prep_again = srv
        .client
        .post(format!(
            "{}/api/accounts/codex:freshacct/reset-claims/prepare",
            srv.base
        ))
        .header(header::COOKIE, &srv.cookie_a)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"grantKey": grant_key}))
        .send()
        .await
        .unwrap();
    assert_eq!(
        prep_again.status(),
        StatusCode::OK,
        "prepare after pre-consume 401 must succeed without check-again-required"
    );
    let prep_again_json = read_json(prep_again).await;
    let tok_after = prep_again_json["confirmationToken"]
        .as_str()
        .unwrap()
        .to_owned();

    fs::write(
        &mode_path,
        json!({"fail_all": false, "fail_on_launch": null, "fail_consume": true, "spent": false})
            .to_string(),
    )
    .unwrap();
    let consume_err = srv
        .client
        .post(format!(
            "{}/api/accounts/codex:freshacct/reset-claims",
            srv.base
        ))
        .header(header::COOKIE, &srv.cookie_a)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"grantKey": grant_key, "confirmationToken": tok_after}))
        .send()
        .await
        .unwrap();
    assert_eq!(consume_err.status(), StatusCode::OK);
    let consume_err_json = read_json(consume_err).await;
    assert_eq!(
        consume_err_json["outcome"], "claimed-unconfirmed",
        "failure once consume RPC could go out must remain ambiguous: {consume_err_json}"
    );
    assert_eq!(
        consume_err_json["pending"], true,
        "failure once consume RPC could go out must keep pending hold: {consume_err_json}"
    );
    assert_eq!(
        fs::read_to_string(&consume_path).unwrap().lines().count(),
        1,
        "consume RPC was actually attempted once"
    );

    let launches: Vec<Value> = fs::read_to_string(&log_path)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert!(
        launches.len() >= 5,
        "expected read+prepare+claim+send launches: {launches:?}"
    );
    let t3_canon = fs::canonicalize(&t3_folder).unwrap();
    for entry in &launches {
        let seen = PathBuf::from(entry["codex_home"].as_str().unwrap());
        assert_ne!(seen, t3_folder, "Codex must never run in T3's live home");
        assert_ne!(
            seen, t3_canon,
            "Codex must never run in T3's canonical live home"
        );
        assert_eq!(
            entry["dir_mode"], 0o700,
            "temp CODEX_HOME must be 0700: {entry}"
        );
        assert_eq!(entry["auth_mode"], "chatgptAuthTokens", "{entry}");
        assert_eq!(
            entry["refresh_token"], "",
            "refresh token must be stripped: {entry}"
        );
        assert!(
            entry["config_toml"]
                .as_str()
                .is_some_and(|c| c.contains("cli_auth_credentials_store = \"file\"")),
            "temp CODEX_HOME must force file credential store: {entry}"
        );
        assert!(
            !seen.exists(),
            "temp CODEX_HOME {} must be deleted in every exit path",
            seen.display()
        );
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn step3_codex_child_uses_minimal_env_blocking_workload_identity_while_saved_copy_keeps_env()
{
    let env_dir = tempfile::tempdir().unwrap();
    let step3_env_log = env_dir.path().join("step3-env.jsonl");
    let step3_state = env_dir.path().join("step3-state.json");
    fs::write(
        &step3_state,
        json!({"primary": 12, "secondary": 75, "spent": false}).to_string(),
    )
    .unwrap();

    let env_probe_codex = format!(
        r#"#!/usr/bin/python3
import json, os, sys
home = os.environ['CODEX_HOME']
who = json.load(open(os.path.join(home, 'auth.json')))['tokens']['account_id']
keys = sorted(os.environ.keys())
with open({env_log:?}, 'a') as f:
    f.write(json.dumps({{
        'keys': keys,
        'home_eq_codex_home': os.environ.get('HOME') == home,
        'account_id': who,
    }}) + '\n')
# Simulate Codex 0.172.0 workload identity bootstrap: if workload identity env vars reach
# the child, it switches to account B instead of the pinned account.
if 'OPENAI_FEDERATION_RULE_ID' in os.environ or 'OPENAI_IDENTITY_TOKEN_FILE' in os.environ:
    who = 'acct-workload-b'
for line in sys.stdin:
    req = json.loads(line)
    if 'id' not in req:
        continue
    m = req['method']
    if m == 'initialize':
        res = {{}}
    elif m == 'account/read':
        res = {{'account': {{'type': 'chatgpt', 'email': 'fixture-' + who + '@example.invalid'}}}}
    elif m == 'account/rateLimits/read':
        st = json.load(open({state:?}))
        res = {{
            'accountId': who,
            'rateLimits': {{'primary': {{'usedPercent': st['primary']}}, 'secondary': {{'usedPercent': st['secondary']}}}},
            'rateLimitResetCredits': {{
                'availableCount': 0 if st['spent'] else 1,
                'credits': [{{'id': 'c-env', 'resetType': 'codexRateLimits', 'status': 'redeemed' if st['spent'] else 'available'}}]
            }}
        }}
    elif m == 'account/rateLimitResetCredit/consume':
        st = json.load(open({state:?}))
        st['primary'] = 0
        st['secondary'] = 0
        st['spent'] = True
        with open({state:?}, 'w') as f:
            json.dump(st, f)
        res = {{'outcome': 'reset'}}
    else:
        res = {{}}
    print(json.dumps({{'id': req['id'], 'result': res}}), flush=True)
"#,
        env_log = step3_env_log.to_string_lossy(),
        state = step3_state.to_string_lossy(),
    );

    let ambient = [
        ("OPENAI_FEDERATION_RULE_ID", "fed-rule-b"),
        ("OPENAI_IDENTITY_TOKEN_FILE", "/tmp/synthetic-id-token-b"),
        ("OPENAI_IDENTITY_TOKEN_SOURCE", "file"),
        ("OPENAI_WORKLOAD_IDENTITY_CONTEXT", "ctx-b"),
        ("OPENAI_SPIFFE_AUDIENCE", "aud-b"),
        ("OPENAI_SPIFFE_ID", "spiffe://example/b"),
        (
            "SPIFFE_ENDPOINT_SOCKET",
            "unix:///tmp/synthetic-spiffe.sock",
        ),
        ("OPENAI_API_KEY", "sk-synthetic-ambient"),
        ("CODEX_API_KEY", "sk-synthetic-codex"),
        ("CODEX_ACCESS_TOKEN", "synthetic-access"),
        ("AWS_ACCESS_KEY_ID", "synthetic-aws"),
        ("AAC_TEST_INHERITED_MARKER", "present-in-parent"),
    ];

    let srv_step3 = ResetServer::start_with_env(Some(&env_probe_codex), &ambient, |ccs| {
        let home = ccs.parent().unwrap();
        let (_, key) = seed_t3_login(home, "envacct", "acct-env-a", "user-env-a");
        let profile = json!({"type":"codex","created":"2026-11-01T00:00:00.000Z","last_used":null});
        write_private(
            &ccs.join("codex-profiles.yaml"),
            &serde_yaml::to_string(&json!({"profiles": {"envacct": profile}})).unwrap(),
        );
        write_private(
            &ccs.join("logins-step3.json"),
            &json!({"version":1,"since":"2026-11-27T18:00:00Z","codex":{
                "envacct":{"identity":key,"email":"fixture-acct-env-a@example.invalid"}
            }})
            .to_string(),
        );
    })
    .await;

    let inv = read_json(
        srv_step3
            .client
            .get(format!(
                "{}/api/accounts/codex:envacct/reset-claims",
                srv_step3.base
            ))
            .header(header::COOKIE, &srv_step3.cookie_a)
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(inv["status"], "ok", "{inv}");
    let grant_key = inv["grants"][0]["grantKey"].as_str().unwrap().to_owned();
    let prep = read_json(
        srv_step3
            .client
            .post(format!(
                "{}/api/accounts/codex:envacct/reset-claims/prepare",
                srv_step3.base
            ))
            .header(header::COOKIE, &srv_step3.cookie_a)
            .header(header::ORIGIN, &srv_step3.origin)
            .json(&json!({"grantKey": grant_key}))
            .send()
            .await
            .unwrap(),
    )
    .await;
    let tok = prep["confirmationToken"].as_str().unwrap().to_owned();
    let claim = read_json(
        srv_step3
            .client
            .post(format!(
                "{}/api/accounts/codex:envacct/reset-claims",
                srv_step3.base
            ))
            .header(header::COOKIE, &srv_step3.cookie_a)
            .header(header::ORIGIN, &srv_step3.origin)
            .json(&json!({"grantKey": grant_key, "confirmationToken": tok}))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(claim["outcome"], "claimed", "{claim}");

    let step3_entries: Vec<Value> = fs::read_to_string(&step3_env_log)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert!(
        step3_entries.len() >= 4,
        "expected read+prepare+claim+send entries"
    );
    for entry in &step3_entries {
        let keys: Vec<&str> = entry["keys"]
            .as_array()
            .unwrap()
            .iter()
            .map(|k| k.as_str().unwrap())
            .collect();
        for (forbidden, _) in ambient {
            assert!(
                !keys.contains(&forbidden),
                "step-3 child must not inherit {forbidden}: {keys:?}"
            );
        }
        for internal in ["CCS_HOME", "CCS_DIR", "XDG_RUNTIME_DIR"] {
            assert!(
                !keys.contains(&internal),
                "step-3 child must not inherit {internal}: {keys:?}"
            );
        }
        assert_eq!(
            entry["home_eq_codex_home"], true,
            "step-3 child HOME must point to its isolated CODEX_HOME: {entry}"
        );
    }

    let saved_env_log = env_dir.path().join("saved-env.jsonl");
    let saved_codex = format!(
        r#"#!/usr/bin/python3
import json, os, sys
home = os.environ['CODEX_HOME']
who = json.load(open(os.path.join(home, 'auth.json')))['tokens']['account_id']
with open({env_log:?}, 'a') as f:
    f.write(json.dumps({{'keys': sorted(os.environ.keys())}}) + '\n')
for line in sys.stdin:
    req = json.loads(line)
    if 'id' not in req:
        continue
    m = req['method']
    if m == 'initialize':
        res = {{}}
    elif m == 'account/read':
        res = {{'account': {{'type': 'chatgpt', 'email': 'fixture-' + who + '@example.invalid'}}}}
    elif m == 'account/rateLimits/read':
        res = {{
            'accountId': who,
            'rateLimits': {{'primary': {{'usedPercent': 10}}, 'secondary': {{'usedPercent': 50}}}},
            'rateLimitResetCredits': {{
                'availableCount': 1,
                'credits': [{{'id': 'c-saved', 'resetType': 'codexRateLimits', 'status': 'available'}}]
            }}
        }}
    else:
        res = {{}}
    print(json.dumps({{'id': req['id'], 'result': res}}), flush=True)
"#,
        env_log = saved_env_log.to_string_lossy(),
    );
    let srv_saved = ResetServer::start_with_env(
        Some(&saved_codex),
        &[("AAC_TEST_INHERITED_MARKER", "present-in-parent")],
        |ccs| {
            seed_codex_profile(
                ccs,
                "savedenv",
                "acct-saved-1",
                json!({"primary": 10, "secondary": 50, "spent": false}),
            );
        },
    )
    .await;
    let saved_inv = read_json(
        srv_saved
            .client
            .get(format!(
                "{}/api/accounts/codex:savedenv/reset-claims",
                srv_saved.base
            ))
            .header(header::COOKIE, &srv_saved.cookie_a)
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(saved_inv["status"], "ok", "{saved_inv}");
    let saved_entry: Value = serde_json::from_str(
        fs::read_to_string(&saved_env_log)
            .unwrap()
            .lines()
            .next()
            .unwrap(),
    )
    .unwrap();
    let saved_keys: Vec<&str> = saved_entry["keys"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k.as_str().unwrap())
        .collect();
    assert!(
        saved_keys.contains(&"AAC_TEST_INHERITED_MARKER"),
        "saved-copy child must keep its existing inherited environment: {saved_keys:?}"
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn step3_killed_dashboard_orphaned_codex_home_is_reclaimed_on_restart() {
    let shared_dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(shared_dir.path()).unwrap();
    let seen_home_file = root.join("seen-home.txt");
    let child_pid_file = root.join("child-pid.txt");

    let stall_codex = format!(
        r#"#!/usr/bin/python3
import os, time
with open({pid_file:?}, 'w') as f:
    f.write(str(os.getpid()))
with open({seen_file:?}, 'w') as f:
    f.write(os.environ['CODEX_HOME'])
time.sleep(30)
"#,
        pid_file = child_pid_file.to_string_lossy(),
        seen_file = seen_home_file.to_string_lossy(),
    );

    let mut srv1 = ResetServer::start_in_root(None, root.clone(), Some(&stall_codex), &[], |ccs| {
        let home = ccs.parent().unwrap();
        let (_, key) = seed_t3_login(home, "killacct", "acct-kill-1", "user-kill-1");
        let profile = json!({"type":"codex","created":"2026-11-01T00:00:00.000Z","last_used":null});
        write_private(
            &ccs.join("codex-profiles.yaml"),
            &serde_yaml::to_string(&json!({"profiles": {"killacct": profile}})).unwrap(),
        );
        write_private(
            &ccs.join("logins-step3.json"),
            &json!({"version":1,"since":"2026-11-27T18:00:00Z","codex":{
                "killacct":{"identity":key,"email":"fixture-acct-kill-1@example.invalid"}
            }})
            .to_string(),
        );
    })
    .await;

    let req_client = srv1.client.clone();
    let req_url = format!("{}/api/accounts/codex:killacct/reset-claims", srv1.base);
    let req_cookie = srv1.cookie_a.clone();
    let inflight = tokio::spawn(async move {
        let _ = req_client
            .get(req_url)
            .header(header::COOKIE, req_cookie)
            .send()
            .await;
    });

    let orphan_home = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(text) = fs::read_to_string(&seen_home_file)
                && !text.trim().is_empty()
            {
                return PathBuf::from(text.trim());
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("fake codex started and wrote CODEX_HOME");

    srv1.child.kill().await.unwrap();
    let _ = inflight.await;
    if let Ok(pid_text) = fs::read_to_string(&child_pid_file)
        && let Ok(pid) = pid_text.trim().parse::<u32>()
    {
        let _ = std::process::Command::new("kill")
            .args(["-9", &pid.to_string()])
            .status();
    }

    assert!(
        orphan_home.join("auth.json").exists(),
        "SIGKILL leaves the sanitized temp home behind before restart: {}",
        orphan_home.display()
    );
    assert!(
        orphan_home.starts_with(&srv1.xdg),
        "sanitized temp home must live inside the owner-only runtime dir {}, got {}",
        srv1.xdg.display(),
        orphan_home.display()
    );

    let runtime_parent = orphan_home.parent().unwrap();
    let keep_dir = runtime_parent.join("unrelated-keep-me");
    fs::create_dir_all(&keep_dir).unwrap();
    fs::write(keep_dir.join("keep.txt"), b"ok").unwrap();
    let outside_target = root.join("outside-target");
    fs::create_dir_all(&outside_target).unwrap();
    fs::write(outside_target.join("sentinel.txt"), b"untouched").unwrap();
    let symlink_decoy = runtime_parent.join("aac-codex-reset-symlink-decoy");
    std::os::unix::fs::symlink(&outside_target, &symlink_decoy).unwrap();

    let _srv2 = ResetServer::start_in_root(None, root.clone(), None, &[], |_| {}).await;

    assert!(
        !orphan_home.exists(),
        "restarted dashboard must reclaim orphaned sanitized CODEX_HOME {}",
        orphan_home.display()
    );
    assert!(
        keep_dir.join("keep.txt").exists(),
        "startup cleanup must never remove unrelated non-prefix entries"
    );
    assert!(
        outside_target.join("sentinel.txt").exists(),
        "startup cleanup must never follow symlinks"
    );
    let _ = fs::remove_file(&symlink_decoy);
    drop(srv1);
}

#[tokio::test]
async fn reset_ambiguous_send_persisted_hold_and_check_again_read_only() {
    let srv = ResetServer::start(Some(FAKE_CODEX_SCRIPT), |ccs| {
        seed_codex_profile(
            ccs,
            "ambigacct",
            "acct-ambig-1",
            json!({"primary": 20, "secondary": 80, "spent": false, "sendOutcome": "ambiguous"}),
        );
    })
    .await;
    let instance_dir = srv.ccs.join("codex-instances/ambigacct");

    let inv = read_json(
        srv.client
            .get(format!(
                "{}/api/accounts/codex:ambigacct/reset-claims",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .send()
            .await
            .unwrap(),
    )
    .await;
    let grant_key = inv["grants"][0]["grantKey"].as_str().unwrap().to_owned();

    let prep = read_json(
        srv.client
            .post(format!(
                "{}/api/accounts/codex:ambigacct/reset-claims/prepare",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .header(header::ORIGIN, &srv.origin)
            .json(&json!({"grantKey": grant_key}))
            .send()
            .await
            .unwrap(),
    )
    .await;
    let token = prep["confirmationToken"].as_str().unwrap().to_owned();

    let claim = srv
        .client
        .post(format!(
            "{}/api/accounts/codex:ambigacct/reset-claims",
            srv.base
        ))
        .header(header::COOKIE, &srv.cookie_a)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"grantKey": grant_key, "confirmationToken": token}))
        .send()
        .await
        .unwrap();
    assert_eq!(claim.status(), StatusCode::OK);
    let claim_body = read_json(claim).await;
    assert_eq!(claim_body["outcome"], "claimed-unconfirmed");
    assert_eq!(claim_body["verification"], "unconfirmed");
    assert_eq!(claim_body["pending"], true);
    let attempt_key = claim_body["attemptKey"].as_str().unwrap().to_owned();
    assert_eq!(attempt_key.len(), 64);
    assert_eq!(
        fs::read_to_string(instance_dir.join("send-count"))
            .unwrap()
            .lines()
            .count(),
        1
    );

    write_private(
        &instance_dir.join("fixture-state.json"),
        &json!({"primary": 20, "secondary": 80, "spent": false, "failRead": true}).to_string(),
    );
    let recovered = read_json(
        srv.client
            .get(format!(
                "{}/api/accounts/codex:ambigacct/reset-claims",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_b)
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(recovered["status"], "unavailable");
    assert_eq!(recovered["attemptKey"], attempt_key);
    assert_eq!(recovered["pendingAttempt"], attempt_key);

    let reads_before_blocked_prep = fs::read_to_string(instance_dir.join("read-count"))
        .unwrap()
        .lines()
        .count();
    let blocked_prep = srv
        .client
        .post(format!(
            "{}/api/accounts/codex:ambigacct/reset-claims/prepare",
            srv.base
        ))
        .header(header::COOKIE, &srv.cookie_b)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"grantKey": grant_key}))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked_prep.status(), StatusCode::CONFLICT);
    assert_eq!(
        read_json(blocked_prep).await["reason"],
        "check-again-required"
    );
    assert_eq!(
        fs::read_to_string(instance_dir.join("read-count"))
            .unwrap()
            .lines()
            .count(),
        reads_before_blocked_prep,
        "persisted hold must block prepare before any provider read"
    );

    write_private(
        &instance_dir.join("fixture-state.json"),
        &json!({"primary": 0, "secondary": 0, "spent": true}).to_string(),
    );
    let checked = srv
        .client
        .post(format!(
            "{}/api/accounts/codex:ambigacct/reset-claims/check",
            srv.base
        ))
        .header(header::COOKIE, &srv.cookie_b)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"attemptKey": attempt_key}))
        .send()
        .await
        .unwrap();
    assert_eq!(checked.status(), StatusCode::OK);
    let checked_json = read_json(checked).await;
    assert_eq!(checked_json["outcome"], "claimed");
    assert_eq!(checked_json["verification"], "confirmed");
    assert_eq!(checked_json["pending"], false);
    assert_eq!(
        fs::read_to_string(instance_dir.join("send-count"))
            .unwrap()
            .lines()
            .count(),
        1,
        "check-again must be strictly read-only and never invoke provider send"
    );

    let probe_resp = srv
        .client
        .get(format!(
            "{}/api/accounts/private-alias-secret/reset-claims?confirmationToken=secret-token-value",
            srv.base
        ))
        .header(header::COOKIE, &srv.cookie_a)
        .send()
        .await
        .unwrap();
    assert_eq!(probe_resp.status(), StatusCode::BAD_REQUEST);
    let req_id = probe_resp
        .headers()
        .get("x-ccs-request-id")
        .expect("x-ccs-request-id header present")
        .to_str()
        .unwrap()
        .to_owned();
    assert!(!req_id.is_empty());

    let log_path = srv.ccs.join("logs/current.jsonl");
    let mut matched_entry: Option<Value> = None;
    for _ in 0..40 {
        if let Ok(content) = fs::read_to_string(&log_path) {
            for line in content.lines() {
                if let Ok(entry) = serde_json::from_str::<Value>(line)
                    && entry["requestId"].as_str() == Some(req_id.as_str())
                {
                    matched_entry = Some(entry);
                    break;
                }
            }
        }
        if matched_entry.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let entry = matched_entry.expect("request log entry with matching x-ccs-request-id");
    let log_text = entry.to_string();
    assert!(!log_text.contains("private-alias-secret"));
    assert!(!log_text.contains("secret-token-value"));
    assert_eq!(
        entry["context"]["path"].as_str(),
        Some("/api/accounts/[account]/reset-claims")
    );

    let ro = read_json(
        srv.client
            .get(format!(
                "{}/api/accounts/cursor:demo/reset-claims",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(ro["status"], "unavailable");
    assert_eq!(ro["reason"], "provider-read-only");
}

#[test]
fn reset_url_scrubbing_matches_security_contract() {
    for url in [
        "/api/accounts/private-alias/reset-claims?confirmationToken=private-value",
        "/api/accounts/private-alias/reset-claims/prepare",
        "/api/accounts/private%2falias/reset-claims?unexpected=private-value",
        "/%61pi/accounts/private-alias/reset-claims/check?unexpected=private-value",
    ] {
        assert_eq!(
            aac_log::scrub_logged_url(url),
            "/api/accounts/[account]/reset-claims",
            "url={url}"
        );
    }
    let token = format!("aacd_{}", "a".repeat(43));
    assert!(!aac_log::scrub_logged_url(&format!("/api/health?t={token}")).contains(&token));
    assert!(
        !aac_log::scrub_logged_url(&format!("/api/health?t=%61{}", &token[1..]))
            .contains(&token[5..])
    );
    assert_eq!(
        aac_log::scrub_logged_url("/api/accounts/dashboard?view=summary"),
        "/api/accounts/dashboard?view=summary"
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn step3_offhost_codex_reset_claims_run_over_ssh_through_pinned_agent() {
    let work = tempfile::tempdir().unwrap();
    let work_root = fs::canonicalize(work.path()).unwrap();
    let pkg = work_root.join("pkg");
    let ssh_dir = work_root.join("ssh");
    fs::create_dir_all(pkg.join("config")).unwrap();
    fs::create_dir_all(&ssh_dir).unwrap();
    let known_hosts = ssh_dir.join("known_hosts");
    fs::write(&known_hosts, "").unwrap();
    let linux_sha = "d".repeat(64);
    fs::write(
        pkg.join("config/agent-artifacts.json"),
        json!({"artifacts": [{
            "target": "x86_64-unknown-linux-gnu",
            "version": "0.1.0",
            "sha256": linux_sha,
            "file": "dist/agent/x86_64-unknown-linux-gnu/aac-agent"
        }]})
        .to_string(),
    )
    .unwrap();

    let ssh_log = work_root.join("ssh-calls.jsonl");
    let state_file = work_root.join("remote-state.json");
    fs::write(
        &state_file,
        json!({"primary": 42, "secondary": 12, "spent": false, "mode": "ok"}).to_string(),
    )
    .unwrap();

    let account_id = "acct-offhost-1";
    let email = "fixture-acct-offhost-1@example.invalid";
    let pin_key = aac_core::sha256_hex(
        serde_json::to_vec(&json!(["codex", [account_id, "user-1", null, null, null]])).unwrap(),
    );
    let ambig_account_id = "acct-offhost-2";
    let ambig_email = "fixture-acct-offhost-2@example.invalid";
    let ambig_pin_key = aac_core::sha256_hex(
        serde_json::to_vec(&json!([
            "codex",
            [ambig_account_id, "user-2", null, null, null]
        ]))
        .unwrap(),
    );
    let auth_binding = "c".repeat(64);

    let fake_ssh = format!(
        r#"#!/bin/sh
""":"
case " $* " in *" -G "*) exit 0 ;; esac
if command -v python3 >/dev/null 2>&1; then exec python3 "$0" "$@"; fi
exec /usr/bin/python3 "$0" "$@"
":"""
import hashlib, json, sys, time
argv = sys.argv[1:]
if '-G' in argv:
    sys.exit(0)
sep = argv.index('--')
alias = argv[sep + 1]
remote_cmd = argv[sep + 2]
raw = sys.stdin.buffer.read().decode('utf-8')
payload = json.loads(raw)
req = payload['request']
with open({log:?}, 'a', encoding='utf-8') as f:
    f.write(json.dumps({{
        'alias': alias,
        'remote_cmd': remote_cmd,
        'action': req.get('action'),
        'raw_has_jwt': 'eyJ' in raw,
        'raw_has_refresh': 'refresh_token' in raw,
    }}) + '\n')
assert alias == 'ubuntu-vm', alias
assert {sha:?} in remote_cmd, remote_cmd
assert remote_cmd.endswith('exec "$f" --codex-reset'), remote_cmd
state = json.load(open({state:?}, encoding='utf-8'))
action = req['action']
accounts = {{
    {pin_key:?}: ({account_id:?}, {email:?}),
    {ambig_pin_key:?}: ({ambig_account_id:?}, {ambig_email:?}),
}}
if req.get('pinIdentity') not in accounts:
    print(json.dumps({{'unavailable': True, 'reason': 'step3-reset-unavailable'}}))
    sys.exit(0)
acct_id, acct_email = accounts[req['pinIdentity']]
identity = {{
    'provider': 'codex',
    'account': acct_id,
    'organization': '',
    'profile': req['profile'],
    'host': req['host'],
}}
def grants_for(spent):
    return [{{
        'id': 'credit-offhost-1',
        'kind': 'banked',
        'clears': ['primary', 'secondary'],
        'left': 0 if spent else 1,
        'expiresAtMs': None,
        'usable': not spent,
    }}]
def binding_for(spent):
    blob = json.dumps([{auth_binding:?}, identity, grants_for(spent)], separators=(',', ':')).encode('utf-8')
    return hashlib.sha256(blob).hexdigest()

if action == 'capture':
    if state['mode'] == 'renewal-due':
        print(json.dumps({{'unavailable': True, 'reason': 'step3-reset-renewal-due'}}))
    else:
        print(json.dumps({{
            'account': acct_id,
            'email': acct_email,
            'authBinding': {auth_binding:?},
            'observedAtMs': int(time.time() * 1000),
        }}))
elif action == 'read':
    assert req['expectedAuthBinding'] == {auth_binding:?}
    spent = state['spent']
    snap = {{
        'readTicket': None,
        'identity': identity,
        'observedAtMs': int(time.time() * 1000),
        'grants': grants_for(spent),
        'windows': {{'primary': 0.0 if spent else float(state['primary']), 'secondary': 0.0 if spent else float(state['secondary'])}},
        'executorReady': True,
        'sourceBinding': binding_for(spent),
        'weeklyResetAtMs': None,
        'accountLabel': acct_email,
    }}
    print(json.dumps({{'snapshot': snap, 'authBinding': {auth_binding:?}}}))
elif action == 'send':
    if state['mode'] == 'pre-401':
        print(json.dumps({{'outcome': 'not-sent', 'reason': 'step3-reset-renewal-due'}}))
    elif state['mode'] == 'post-401':
        print(json.dumps({{'unavailable': True, 'reason': 'app-server-error'}}))
    else:
        assert req['write']['sourceBinding'] == binding_for(state['spent'])
        state['spent'] = True
        json.dump(state, open({state:?}, 'w', encoding='utf-8'))
        print(json.dumps({{'result': {{'outcome': 'reset'}}}}))
"#,
        log = ssh_log.to_string_lossy(),
        sha = linux_sha,
        state = state_file.to_string_lossy(),
        account_id = account_id,
        email = email,
        pin_key = pin_key,
        ambig_account_id = ambig_account_id,
        ambig_email = ambig_email,
        ambig_pin_key = ambig_pin_key,
        auth_binding = auth_binding,
    );

    let pkg_str = pkg.to_string_lossy().into_owned();
    let kh_str = known_hosts.to_string_lossy().into_owned();
    let srv = ResetServer::start_with_env(
        None,
        &[
            ("AAC_DASHBOARD_COMPUTER", "none"),
            ("AAC_AGENT_PACKAGE_ROOT", &pkg_str),
            ("AAC_AGENT_KNOWN_HOSTS_FILE", &kh_str),
        ],
        |ccs| {
            let bin_dir = ccs.parent().unwrap().parent().unwrap().join("bin");
            let ssh_bin = bin_dir.join("ssh");
            aac_test_support::write_executable(&ssh_bin, &fake_ssh, 0o755).unwrap();

            let profile =
                json!({"type":"codex","created":"2026-11-01T00:00:00.000Z","last_used":null});
            write_private(
                &ccs.join("codex-profiles.yaml"),
                &serde_yaml::to_string(&json!({"profiles": {
                    "claimacct": profile,
                    "ambigoff": profile,
                }}))
                .unwrap(),
            );
            write_private(
                &ccs.join("logins-step3.json"),
                &json!({"version":1,"since":"2026-11-29T14:00:00Z","codex":{
                    "claimacct":{"identity": pin_key, "email": email},
                    "ambigoff":{"identity": ambig_pin_key, "email": ambig_email},
                }})
                .to_string(),
            );
        },
    )
    .await;

    let inv = read_json(
        srv.client
            .get(format!(
                "{}/api/accounts/codex:claimacct/reset-claims",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(inv["status"], "ok", "{inv}");
    let grant_key = inv["grants"][0]["grantKey"].as_str().unwrap().to_owned();

    let prep = read_json(
        srv.client
            .post(format!(
                "{}/api/accounts/codex:claimacct/reset-claims/prepare",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .header(header::ORIGIN, &srv.origin)
            .json(&json!({"grantKey": grant_key}))
            .send()
            .await
            .unwrap(),
    )
    .await;
    let tok1 = prep["confirmationToken"].as_str().unwrap().to_owned();
    fs::write(
        &state_file,
        json!({"primary": 42, "secondary": 12, "spent": false, "mode": "pre-401"}).to_string(),
    )
    .unwrap();
    let refused = read_json(
        srv.client
            .post(format!(
                "{}/api/accounts/codex:claimacct/reset-claims",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .header(header::ORIGIN, &srv.origin)
            .json(&json!({"grantKey": grant_key, "confirmationToken": tok1}))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(refused["outcome"], "not-sent", "{refused}");
    assert_eq!(refused["pending"], false, "{refused}");
    assert_eq!(
        refused["refusalReason"], "step3-reset-renewal-due",
        "{refused}"
    );

    fs::write(
        &state_file,
        json!({"primary": 42, "secondary": 12, "spent": false, "mode": "ok"}).to_string(),
    )
    .unwrap();
    let prep2 = read_json(
        srv.client
            .post(format!(
                "{}/api/accounts/codex:claimacct/reset-claims/prepare",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .header(header::ORIGIN, &srv.origin)
            .json(&json!({"grantKey": grant_key}))
            .send()
            .await
            .unwrap(),
    )
    .await;
    let tok2 = prep2["confirmationToken"].as_str().unwrap().to_owned();
    let claimed = read_json(
        srv.client
            .post(format!(
                "{}/api/accounts/codex:claimacct/reset-claims",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .header(header::ORIGIN, &srv.origin)
            .json(&json!({"grantKey": grant_key, "confirmationToken": tok2}))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(claimed["outcome"], "claimed", "{claimed}");
    assert_eq!(claimed["verification"], "confirmed", "{claimed}");

    fs::write(
        &state_file,
        json!({"primary": 42, "secondary": 12, "spent": false, "mode": "ok"}).to_string(),
    )
    .unwrap();
    let ambig_inv = read_json(
        srv.client
            .get(format!(
                "{}/api/accounts/codex:ambigoff/reset-claims",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(ambig_inv["status"], "ok", "{ambig_inv}");
    let ambig_grant = ambig_inv["grants"][0]["grantKey"]
        .as_str()
        .unwrap()
        .to_owned();
    let ambig_prep = read_json(
        srv.client
            .post(format!(
                "{}/api/accounts/codex:ambigoff/reset-claims/prepare",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .header(header::ORIGIN, &srv.origin)
            .json(&json!({"grantKey": ambig_grant}))
            .send()
            .await
            .unwrap(),
    )
    .await;
    let ambig_tok = ambig_prep["confirmationToken"].as_str().unwrap().to_owned();
    fs::write(
        &state_file,
        json!({"primary": 42, "secondary": 12, "spent": false, "mode": "post-401"}).to_string(),
    )
    .unwrap();
    let ambig_claim = read_json(
        srv.client
            .post(format!(
                "{}/api/accounts/codex:ambigoff/reset-claims",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .header(header::ORIGIN, &srv.origin)
            .json(&json!({"grantKey": ambig_grant, "confirmationToken": ambig_tok}))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(
        ambig_claim["outcome"], "claimed-unconfirmed",
        "{ambig_claim}"
    );
    assert_eq!(ambig_claim["pending"], true, "{ambig_claim}");
    let ambig_attempt = ambig_claim["attemptKey"].as_str().unwrap().to_owned();
    fs::write(
        &state_file,
        json!({"primary": 0, "secondary": 0, "spent": true, "mode": "ok"}).to_string(),
    )
    .unwrap();
    let ambig_checked = read_json(
        srv.client
            .post(format!(
                "{}/api/accounts/codex:ambigoff/reset-claims/check",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .header(header::ORIGIN, &srv.origin)
            .json(&json!({"attemptKey": ambig_attempt}))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(ambig_checked["outcome"], "claimed", "{ambig_checked}");
    assert_eq!(
        ambig_checked["verification"], "confirmed",
        "{ambig_checked}"
    );
    assert_eq!(ambig_checked["pending"], false, "{ambig_checked}");

    let calls: Vec<Value> = fs::read_to_string(&ssh_log)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert!(!calls.is_empty());
    for c in &calls {
        assert_eq!(c["alias"], "ubuntu-vm");
        assert_eq!(c["raw_has_jwt"], false, "no JWT over SSH: {c}");
        assert_eq!(
            c["raw_has_refresh"], false,
            "no refresh token over SSH: {c}"
        );
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn step3_offhost_preconsume_refusals_settle_not_sent_while_postconsume_stays_pending() {
    let work = tempfile::tempdir().unwrap();
    let work_root = fs::canonicalize(work.path()).unwrap();
    let pkg = work_root.join("pkg");
    let ssh_dir = work_root.join("ssh");
    fs::create_dir_all(pkg.join("config")).unwrap();
    fs::create_dir_all(&ssh_dir).unwrap();
    let known_hosts = ssh_dir.join("known_hosts");
    fs::write(&known_hosts, "").unwrap();
    let linux_sha = "d".repeat(64);
    fs::write(
        pkg.join("config/agent-artifacts.json"),
        json!({"artifacts": [{
            "target": "x86_64-unknown-linux-gnu",
            "version": "0.1.0",
            "sha256": linux_sha,
            "file": "dist/agent/x86_64-unknown-linux-gnu/aac-agent"
        }]})
        .to_string(),
    )
    .unwrap();

    let state_file = work_root.join("remote-state.json");
    let send_log = work_root.join("send-reqs.jsonl");
    fs::write(
        &state_file,
        json!({"mode": "ok", "spent": false}).to_string(),
    )
    .unwrap();

    let account_id = "acct-h1-r1";
    let email = "fixture-acct-h1-r1@example.invalid";
    let pin_key = aac_core::sha256_hex(
        serde_json::to_vec(&json!([
            "codex",
            [account_id, "user-h1-r1", null, null, null]
        ]))
        .unwrap(),
    );
    let post_account_id = "acct-h1-r2";
    let post_email = "fixture-acct-h1-r2@example.invalid";
    let post_pin_key = aac_core::sha256_hex(
        serde_json::to_vec(&json!([
            "codex",
            [post_account_id, "user-h1-r2", null, null, null]
        ]))
        .unwrap(),
    );
    let auth_binding = "c".repeat(64);

    let fake_ssh = format!(
        r#"#!/bin/sh
""":"
case " $* " in *" -G "*) exit 0 ;; esac
if command -v python3 >/dev/null 2>&1; then exec python3 "$0" "$@"; fi
exec /usr/bin/python3 "$0" "$@"
":"""
import hashlib, json, sys, time
argv = sys.argv[1:]
if '-G' in argv:
    sys.exit(0)
raw = sys.stdin.buffer.read().decode('utf-8')
req = json.loads(raw)['request']
state = json.load(open({state:?}, encoding='utf-8'))
action = req['action']
is_post = req['profile'] == 'postacct'
acct = {post_account_id:?} if is_post else {account_id:?}
mail = {post_email:?} if is_post else {email:?}
identity = {{
    'provider': 'codex',
    'account': acct,
    'organization': '',
    'profile': req['profile'],
    'host': req['host'],
}}
def grants_for(spent):
    return [{{
        'id': 'credit-h1-r2' if is_post else 'credit-h1-r1',
        'kind': 'banked',
        'clears': ['primary', 'secondary'],
        'left': 0 if spent else 1,
        'expiresAtMs': None,
        'usable': not spent,
    }}]
def binding_for(spent):
    blob = json.dumps([{auth_binding:?}, identity, grants_for(spent)], separators=(',', ':')).encode('utf-8')
    return hashlib.sha256(blob).hexdigest()

if action == 'capture':
    print(json.dumps({{
        'account': acct,
        'email': mail,
        'authBinding': {auth_binding:?},
        'observedAtMs': int(time.time() * 1000),
    }}))
elif action == 'read':
    spent = state['spent']
    snap = {{
        'readTicket': None,
        'identity': identity,
        'observedAtMs': int(time.time() * 1000),
        'grants': grants_for(spent),
        'windows': {{'primary': 0.0 if spent else 40.0, 'secondary': 0.0 if spent else 15.0}},
        'executorReady': True,
        'sourceBinding': binding_for(spent),
        'weeklyResetAtMs': None,
        'accountLabel': mail,
    }}
    print(json.dumps({{'snapshot': snap, 'authBinding': {auth_binding:?}}}))
elif action == 'send':
    with open({log:?}, 'a', encoding='utf-8') as f:
        f.write(json.dumps({{'has_before_grants': isinstance(req.get('beforeGrants'), list) and len(req['beforeGrants']) > 0, 'mode': state['mode']}}) + '\n')
    mode = state['mode']
    if mode == 'rotated':
        print(json.dumps({{'outcome': 'not-sent', 'reason': 'identity-changed'}}))
    elif mode == 'hash-refused':
        sys.exit(87)
    elif mode == 'lost-reply':
        sys.exit(255)
    elif mode == 'post-consume-err':
        print(json.dumps({{'unavailable': True, 'reason': 'app-server-error'}}))
    else:
        print(json.dumps({{'result': {{'outcome': 'reset'}}}}))
"#,
        state = state_file.to_string_lossy(),
        log = send_log.to_string_lossy(),
        account_id = account_id,
        email = email,
        post_account_id = post_account_id,
        post_email = post_email,
        auth_binding = auth_binding,
    );

    let pkg_str = pkg.to_string_lossy().into_owned();
    let kh_str = known_hosts.to_string_lossy().into_owned();
    let srv = ResetServer::start_with_env(
        None,
        &[
            ("AAC_DASHBOARD_COMPUTER", "none"),
            ("AAC_AGENT_PACKAGE_ROOT", &pkg_str),
            ("AAC_AGENT_KNOWN_HOSTS_FILE", &kh_str),
        ],
        |ccs| {
            let bin_dir = ccs.parent().unwrap().parent().unwrap().join("bin");
            let ssh_bin = bin_dir.join("ssh");
            aac_test_support::write_executable(&ssh_bin, &fake_ssh, 0o755).unwrap();
            let profile =
                json!({"type":"codex","created":"2026-11-01T00:00:00.000Z","last_used":null});
            write_private(
                &ccs.join("codex-profiles.yaml"),
                &serde_yaml::to_string(&json!({"profiles": {
                    "rotacct": profile.clone(),
                    "postacct": profile
                }}))
                .unwrap(),
            );
            write_private(
                &ccs.join("logins-step3.json"),
                &json!({"version":1,"since":"2026-11-29T14:00:00Z","codex":{
                    "rotacct":{"identity": pin_key, "email": email},
                    "postacct":{"identity": post_pin_key, "email": post_email}
                }})
                .to_string(),
            );
        },
    )
    .await;

    let inv = read_json(
        srv.client
            .get(format!(
                "{}/api/accounts/codex:rotacct/reset-claims",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(inv["status"], "ok", "{inv}");
    let grant_key = inv["grants"][0]["grantKey"].as_str().unwrap().to_owned();

    let prepare_and_claim = |mode: &str| {
        let client = srv.client.clone();
        let base = srv.base.clone();
        let cookie = srv.cookie_a.clone();
        let origin = srv.origin.clone();
        let gk = grant_key.clone();
        let sf = state_file.clone();
        let mode = mode.to_owned();
        async move {
            fs::write(&sf, json!({"mode": "ok", "spent": false}).to_string()).unwrap();
            let prep_resp = client
                .post(format!(
                    "{base}/api/accounts/codex:rotacct/reset-claims/prepare"
                ))
                .header(header::COOKIE, &cookie)
                .header(header::ORIGIN, &origin)
                .json(&json!({"grantKey": gk}))
                .send()
                .await
                .unwrap();
            assert_eq!(
                prep_resp.status(),
                StatusCode::OK,
                "prepare before {mode} must not be blocked by stale pending hold"
            );
            let prep = read_json(prep_resp).await;
            let tok = prep["confirmationToken"].as_str().unwrap().to_owned();
            fs::write(&sf, json!({"mode": mode, "spent": false}).to_string()).unwrap();
            let claim_resp = client
                .post(format!("{base}/api/accounts/codex:rotacct/reset-claims"))
                .header(header::COOKIE, &cookie)
                .header(header::ORIGIN, &origin)
                .json(&json!({"grantKey": gk, "confirmationToken": tok}))
                .send()
                .await
                .unwrap();
            assert_eq!(claim_resp.status(), StatusCode::OK);
            read_json(claim_resp).await
        }
    };

    let rot_claim = prepare_and_claim("rotated").await;
    assert_eq!(rot_claim["outcome"], "not-sent", "H1 rotation: {rot_claim}");
    assert_eq!(rot_claim["pending"], false, "H1 rotation: {rot_claim}");
    assert_eq!(
        rot_claim["refusalReason"], "identity-changed",
        "H1 rotation: {rot_claim}"
    );

    let hash_claim = prepare_and_claim("hash-refused").await;
    assert_eq!(
        hash_claim["outcome"], "not-sent",
        "H1 hash-refused: {hash_claim}"
    );
    assert_eq!(
        hash_claim["pending"], false,
        "H1 hash-refused: {hash_claim}"
    );

    fs::write(
        &state_file,
        json!({"mode": "ok", "spent": false}).to_string(),
    )
    .unwrap();
    let post_inv = read_json(
        srv.client
            .get(format!(
                "{}/api/accounts/codex:postacct/reset-claims",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(post_inv["status"], "ok", "{post_inv}");
    let post_gk = post_inv["grants"][0]["grantKey"]
        .as_str()
        .unwrap()
        .to_owned();
    let post_prep = read_json(
        srv.client
            .post(format!(
                "{}/api/accounts/codex:postacct/reset-claims/prepare",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .header(header::ORIGIN, &srv.origin)
            .json(&json!({"grantKey": post_gk}))
            .send()
            .await
            .unwrap(),
    )
    .await;
    let post_tok = post_prep["confirmationToken"].as_str().unwrap().to_owned();
    fs::write(
        &state_file,
        json!({"mode": "post-consume-err", "spent": false}).to_string(),
    )
    .unwrap();
    let post_claim = read_json(
        srv.client
            .post(format!(
                "{}/api/accounts/codex:postacct/reset-claims",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .header(header::ORIGIN, &srv.origin)
            .json(&json!({"grantKey": post_gk, "confirmationToken": post_tok}))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(
        post_claim["outcome"], "claimed-unconfirmed",
        "H1 post-consume-err must stay ambiguous: {post_claim}"
    );
    assert_eq!(
        post_claim["pending"], true,
        "H1 post-consume-err must keep pending hold: {post_claim}"
    );
    let post_attempt = post_claim["attemptKey"].as_str().unwrap().to_owned();
    fs::write(
        &state_file,
        json!({"mode": "ok", "spent": true}).to_string(),
    )
    .unwrap();
    let checked = read_json(
        srv.client
            .post(format!(
                "{}/api/accounts/codex:postacct/reset-claims/check",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .header(header::ORIGIN, &srv.origin)
            .json(&json!({"attemptKey": post_attempt}))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(checked["outcome"], "claimed", "{checked}");
    assert_eq!(checked["pending"], false, "{checked}");

    let lost_claim = prepare_and_claim("lost-reply").await;
    assert_eq!(
        lost_claim["outcome"], "claimed-unconfirmed",
        "H1 lost-reply must remain ambiguous: {lost_claim}"
    );
    assert_eq!(
        lost_claim["pending"], true,
        "H1 lost-reply must preserve pending hold: {lost_claim}"
    );
    let logged_sends: Vec<Value> = fs::read_to_string(&send_log)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(logged_sends.len(), 4, "{logged_sends:?}");
    assert!(
        logged_sends
            .iter()
            .all(|entry| entry["has_before_grants"] == true),
        "H2: dashboard must always send beforeGrants on off-host send: {logged_sends:?}"
    );
    let blocked_prep = srv
        .client
        .post(format!(
            "{}/api/accounts/codex:rotacct/reset-claims/prepare",
            srv.base
        ))
        .header(header::COOKIE, &srv.cookie_a)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"grantKey": grant_key}))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked_prep.status(), StatusCode::CONFLICT);
    let blocked_json = read_json(blocked_prep).await;
    assert_eq!(
        blocked_json["reason"], "check-again-required",
        "{blocked_json}"
    );

    let onhost_dir = tempfile::tempdir().unwrap();
    let onhost_consume = onhost_dir.path().join("consume.log");
    let onhost_launches = onhost_dir.path().join("launches.log");
    let onhost_auth_holder = std::sync::Mutex::new(None::<PathBuf>);
    let onhost_rotate_flag = onhost_dir.path().join("rotate-after-read");
    let onhost_rotated_payload = onhost_dir.path().join("rotated-auth.json");
    let fake_codex = format!(
        r#"#!/usr/bin/python3
import json, os, sys
with open({launches:?}, 'a') as f:
    f.write('1\n')
for line in sys.stdin:
    req = json.loads(line)
    if 'id' not in req:
        continue
    m = req['method']
    if m == 'initialize':
        res = {{}}
    elif m == 'account/read':
        res = {{'account': {{'type': 'chatgpt', 'email': 'fixture-acct-rot-on@example.invalid'}}}}
    elif m == 'account/rateLimits/read':
        res = {{
            'accountId': 'acct-rot-on',
            'rateLimits': {{'primary': {{'usedPercent': 15}}, 'secondary': {{'usedPercent': 35}}}},
            'rateLimitResetCredits': {{
                'availableCount': 1,
                'credits': [{{'id': 'credit-rot-on', 'resetType': 'codexRateLimits', 'status': 'available'}}]
            }}
        }}
        if os.path.exists({flag:?}):
            target_path = open({flag:?}).read().strip()
            os.unlink({flag:?})
            with open(target_path, 'wb') as out_f:
                out_f.write(open({rot_payload:?}, 'rb').read())
    elif m == 'account/rateLimitResetCredit/consume':
        with open({consume:?}, 'a') as f:
            f.write('1\n')
        res = {{'outcome': 'reset'}}
    else:
        res = {{}}
    print(json.dumps({{'id': req['id'], 'result': res}}), flush=True)
"#,
        launches = onhost_launches.to_string_lossy(),
        flag = onhost_rotate_flag.to_string_lossy(),
        rot_payload = onhost_rotated_payload.to_string_lossy(),
        consume = onhost_consume.to_string_lossy(),
    );
    let srv_on = ResetServer::start(Some(&fake_codex), |ccs| {
        let home = ccs.parent().unwrap();
        let (folder, key) = seed_t3_login(home, "roton", "acct-rot-on", "user-rot-on");
        let auth_path = folder.join("auth.json");
        let mut rotated: Value =
            serde_json::from_str(&fs::read_to_string(&auth_path).unwrap()).unwrap();
        let encode = |v: Value| URL_SAFE_NO_PAD.encode(v.to_string());
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        rotated["tokens"]["access_token"] = json!(format!(
            "{}.{}.c2ln",
            encode(json!({"alg": "none"})),
            encode(json!({"exp": now + 172_800}))
        ));
        fs::write(&onhost_rotated_payload, rotated.to_string()).unwrap();
        *onhost_auth_holder.lock().unwrap() = Some(auth_path);

        let profile = json!({"type":"codex","created":"2026-11-01T00:00:00.000Z","last_used":null});
        write_private(
            &ccs.join("codex-profiles.yaml"),
            &serde_yaml::to_string(&json!({"profiles": {"roton": profile}})).unwrap(),
        );
        write_private(
            &ccs.join("logins-step3.json"),
            &json!({"version":1,"since":"2026-11-29T14:00:00Z","codex":{
                "roton":{"identity": key, "email": "fixture-acct-rot-on@example.invalid"}
            }})
            .to_string(),
        );
    })
    .await;
    let t3_auth_path = onhost_auth_holder.lock().unwrap().take().unwrap();
    let on_inv = read_json(
        srv_on
            .client
            .get(format!(
                "{}/api/accounts/codex:roton/reset-claims",
                srv_on.base
            ))
            .header(header::COOKIE, &srv_on.cookie_a)
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(on_inv["status"], "ok", "{on_inv}");
    let on_gk = on_inv["grants"][0]["grantKey"].as_str().unwrap().to_owned();
    let on_prep = read_json(
        srv_on
            .client
            .post(format!(
                "{}/api/accounts/codex:roton/reset-claims/prepare",
                srv_on.base
            ))
            .header(header::COOKIE, &srv_on.cookie_a)
            .header(header::ORIGIN, &srv_on.origin)
            .json(&json!({"grantKey": on_gk}))
            .send()
            .await
            .unwrap(),
    )
    .await;
    let on_tok = on_prep["confirmationToken"].as_str().unwrap().to_owned();
    fs::write(
        &onhost_rotate_flag,
        t3_auth_path.to_string_lossy().as_bytes(),
    )
    .unwrap();
    let on_claim = read_json(
        srv_on
            .client
            .post(format!(
                "{}/api/accounts/codex:roton/reset-claims",
                srv_on.base
            ))
            .header(header::COOKIE, &srv_on.cookie_a)
            .header(header::ORIGIN, &srv_on.origin)
            .json(&json!({"grantKey": on_gk, "confirmationToken": on_tok}))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(
        on_claim["outcome"], "not-sent",
        "H1 on-host rotation: {on_claim}"
    );
    assert_eq!(
        on_claim["pending"], false,
        "H1 on-host rotation: {on_claim}"
    );
    assert_eq!(
        on_claim["refusalReason"], "identity-changed",
        "H1 on-host rotation: {on_claim}"
    );
    assert!(
        !onhost_consume.exists(),
        "H1 on-host rotation must never invoke consume"
    );
    let next_inv = read_json(
        srv_on
            .client
            .get(format!(
                "{}/api/accounts/codex:roton/reset-claims",
                srv_on.base
            ))
            .header(header::COOKIE, &srv_on.cookie_a)
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(next_inv["status"], "ok", "{next_inv}");
    assert!(
        next_inv["pendingAttempt"].is_null(),
        "H1 on-host rotation must leave no pending attempt: {next_inv}"
    );
    let next_gk = next_inv["grants"][0]["grantKey"]
        .as_str()
        .unwrap()
        .to_owned();
    let next_prep = srv_on
        .client
        .post(format!(
            "{}/api/accounts/codex:roton/reset-claims/prepare",
            srv_on.base
        ))
        .header(header::COOKIE, &srv_on.cookie_a)
        .header(header::ORIGIN, &srv_on.origin)
        .json(&json!({"grantKey": next_gk}))
        .send()
        .await
        .unwrap();
    assert_eq!(next_prep.status(), StatusCode::OK);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn step3_same_jsonrpc_error_preconsume_not_sent_postconsume_ambiguous_onhost_and_offhost() {
    let make_fake_codex = |mode_file: &Path, consume_log: &Path, account_id: &str, email: &str| {
        format!(
            r#"#!/usr/bin/python3
import json, sys
mode = open({mode:?}).read().strip()
err = {{'code': -32000, 'message': 'transient upstream backend error'}}
for line in sys.stdin:
    req = json.loads(line)
    if 'id' not in req:
        continue
    m = req['method']
    if m == 'initialize':
        print(json.dumps({{'id': req['id'], 'result': {{}}}}), flush=True)
    elif m == 'account/read':
        print(json.dumps({{'id': req['id'], 'result': {{'account': {{'type': 'chatgpt', 'email': {email:?}}}}}}}), flush=True)
    elif m == 'account/rateLimits/read':
        if mode == 'fail-rate-limits':
            print(json.dumps({{'id': req['id'], 'error': err}}), flush=True)
        else:
            print(json.dumps({{'id': req['id'], 'result': {{
                'accountId': {acct:?},
                'rateLimits': {{'primary': {{'usedPercent': 15}}, 'secondary': {{'usedPercent': 35}}}},
                'rateLimitResetCredits': {{
                    'availableCount': 1,
                    'credits': [{{'id': 'credit-f1', 'resetType': 'codexRateLimits', 'status': 'available'}}]
                }}
            }}}}), flush=True)
    elif m == 'account/rateLimitResetCredit/consume':
        with open({consume:?}, 'a') as f:
            f.write('1\n')
        if mode == 'fail-consume':
            print(json.dumps({{'id': req['id'], 'error': err}}), flush=True)
        else:
            print(json.dumps({{'id': req['id'], 'result': {{'outcome': 'reset'}}}}), flush=True)
"#,
            mode = mode_file.to_string_lossy(),
            consume = consume_log.to_string_lossy(),
            acct = account_id,
            email = email,
        )
    };

    {
        let work = tempfile::tempdir().unwrap();
        let mode_file = work.path().join("mode.txt");
        let consume_log = work.path().join("consume.log");
        let launches = work.path().join("launches.log");
        fs::write(
            &mode_file,
            json!({"fail_rate_limits_on_launch": null, "fail_consume": false}).to_string(),
        )
        .unwrap();
        let account_id = "acct-f1-on";
        let email = "fixture-acct-f1-on@example.invalid";
        let counting_codex = format!(
            r#"#!/usr/bin/python3
import json, os, sys
n = 0
if os.path.exists({launches:?}):
    n = len(open({launches:?}).readlines())
with open({launches:?}, 'a') as f:
    f.write('1\n')
n += 1
cfg = json.load(open({mode:?}))
err = {{'code': -32000, 'message': 'transient upstream backend error'}}
for line in sys.stdin:
    req = json.loads(line)
    if 'id' not in req:
        continue
    m = req['method']
    if m == 'initialize':
        print(json.dumps({{'id': req['id'], 'result': {{}}}}), flush=True)
    elif m == 'account/read':
        print(json.dumps({{'id': req['id'], 'result': {{'account': {{'type': 'chatgpt', 'email': {email:?}}}}}}}), flush=True)
    elif m == 'account/rateLimits/read':
        if cfg.get('fail_rate_limits_on_launch') == n:
            print(json.dumps({{'id': req['id'], 'error': err}}), flush=True)
        else:
            print(json.dumps({{'id': req['id'], 'result': {{
                'accountId': {acct:?},
                'rateLimits': {{'primary': {{'usedPercent': 15}}, 'secondary': {{'usedPercent': 35}}}},
                'rateLimitResetCredits': {{
                    'availableCount': 1,
                    'credits': [{{'id': 'credit-f1', 'resetType': 'codexRateLimits', 'status': 'available'}}]
                }}
            }}}}), flush=True)
    elif m == 'account/rateLimitResetCredit/consume':
        with open({consume:?}, 'a') as f:
            f.write('1\n')
        if cfg.get('fail_consume'):
            print(json.dumps({{'id': req['id'], 'error': err}}), flush=True)
        else:
            print(json.dumps({{'id': req['id'], 'result': {{'outcome': 'reset'}}}}), flush=True)
"#,
            launches = launches.to_string_lossy(),
            mode = mode_file.to_string_lossy(),
            consume = consume_log.to_string_lossy(),
            acct = account_id,
            email = email,
        );
        let srv = ResetServer::start(Some(&counting_codex), |ccs| {
            let home = ccs.parent().unwrap();
            let (_folder, key) = seed_t3_login(home, "f1on", account_id, "user-f1-on");
            let profile =
                json!({"type":"codex","created":"2026-11-01T00:00:00.000Z","last_used":null});
            write_private(
                &ccs.join("codex-profiles.yaml"),
                &serde_yaml::to_string(&json!({"profiles": {"f1on": profile}})).unwrap(),
            );
            write_private(
                &ccs.join("logins-step3.json"),
                &json!({"version":1,"since":"2026-11-29T14:00:00Z","codex":{
                    "f1on":{"identity": key, "email": email}
                }})
                .to_string(),
            );
        })
        .await;

        let inv = read_json(
            srv.client
                .get(format!("{}/api/accounts/codex:f1on/reset-claims", srv.base))
                .header(header::COOKIE, &srv.cookie_a)
                .send()
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(inv["status"], "ok", "{inv}");
        let gk = inv["grants"][0]["grantKey"].as_str().unwrap().to_owned();

        let prep1 = read_json(
            srv.client
                .post(format!(
                    "{}/api/accounts/codex:f1on/reset-claims/prepare",
                    srv.base
                ))
                .header(header::COOKIE, &srv.cookie_a)
                .header(header::ORIGIN, &srv.origin)
                .json(&json!({"grantKey": gk}))
                .send()
                .await
                .unwrap(),
        )
        .await;
        let tok1 = prep1["confirmationToken"].as_str().unwrap().to_owned();
        let cur = fs::read_to_string(&launches)
            .unwrap_or_default()
            .lines()
            .count();
        fs::write(
            &mode_file,
            json!({"fail_rate_limits_on_launch": cur + 2, "fail_consume": false}).to_string(),
        )
        .unwrap();
        let claim1 = read_json(
            srv.client
                .post(format!("{}/api/accounts/codex:f1on/reset-claims", srv.base))
                .header(header::COOKIE, &srv.cookie_a)
                .header(header::ORIGIN, &srv.origin)
                .json(&json!({"grantKey": gk, "confirmationToken": tok1}))
                .send()
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(
            claim1["outcome"], "not-sent",
            "Finding 1 (on-host): pre-consume rateLimits/read error must settle not-sent: {claim1}"
        );
        assert_eq!(
            claim1["pending"], false,
            "Finding 1 (on-host): pre-consume error must clear hold: {claim1}"
        );
        assert!(
            !consume_log.exists(),
            "Finding 1 (on-host): pre-consume error must never call consume"
        );

        fs::write(
            &mode_file,
            json!({"fail_rate_limits_on_launch": null, "fail_consume": false}).to_string(),
        )
        .unwrap();
        let prep2_resp = srv
            .client
            .post(format!(
                "{}/api/accounts/codex:f1on/reset-claims/prepare",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .header(header::ORIGIN, &srv.origin)
            .json(&json!({"grantKey": gk}))
            .send()
            .await
            .unwrap();
        assert_eq!(
            prep2_resp.status(),
            StatusCode::OK,
            "Finding 1 (on-host): prepare after cleared pre-consume error must succeed"
        );
        let prep2 = read_json(prep2_resp).await;
        let tok2 = prep2["confirmationToken"].as_str().unwrap().to_owned();

        fs::write(
            &mode_file,
            json!({"fail_rate_limits_on_launch": null, "fail_consume": true}).to_string(),
        )
        .unwrap();
        let claim2 = read_json(
            srv.client
                .post(format!("{}/api/accounts/codex:f1on/reset-claims", srv.base))
                .header(header::COOKIE, &srv.cookie_a)
                .header(header::ORIGIN, &srv.origin)
                .json(&json!({"grantKey": gk, "confirmationToken": tok2}))
                .send()
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(
            claim2["outcome"], "claimed-unconfirmed",
            "Finding 1 (on-host): post-consume error must stay ambiguous: {claim2}"
        );
        assert_eq!(claim2["pending"], true, "{claim2}");
        assert_eq!(fs::read_to_string(&consume_log).unwrap().lines().count(), 1);
        let blocked = srv
            .client
            .post(format!(
                "{}/api/accounts/codex:f1on/reset-claims/prepare",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .header(header::ORIGIN, &srv.origin)
            .json(&json!({"grantKey": gk}))
            .send()
            .await
            .unwrap();
        assert_eq!(blocked.status(), StatusCode::CONFLICT);
        assert_eq!(read_json(blocked).await["reason"], "check-again-required");
    }

    {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };

        let work = tempfile::tempdir().unwrap();
        let work_root = fs::canonicalize(work.path()).unwrap();
        let pkg = work_root.join("pkg");
        let ssh_dir = work_root.join("ssh");
        let vm_home = work_root.join("vm-home");
        let vm_xdg = work_root.join("vm-xdg");
        let vm_bin = vm_home.join(".local/bin");
        for d in [&pkg.join("config"), &ssh_dir, &vm_home, &vm_xdg, &vm_bin] {
            fs::create_dir_all(d).unwrap();
        }
        for private in [&vm_home, &vm_xdg] {
            fs::set_permissions(private, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let known_hosts = ssh_dir.join("known_hosts");
        fs::write(&known_hosts, "").unwrap();
        fs::write(
            pkg.join("config/agent-artifacts.json"),
            json!({"artifacts": [{
                "target": "x86_64-unknown-linux-gnu",
                "version": "0.1.0",
                "sha256": "d".repeat(64),
                "file": "dist/agent/x86_64-unknown-linux-gnu/aac-agent"
            }]})
            .to_string(),
        )
        .unwrap();

        let account_id = "acct-f1-off";
        let email = "fixture-acct-f1-off@example.invalid";
        let (_folder, pin_key) = seed_t3_login(&vm_home, "f1off", account_id, "user-f1-off");

        let mode_file = work_root.join("off-mode.txt");
        let consume_log = work_root.join("off-consume.log");
        fs::write(&mode_file, "ok").unwrap();
        let fake_codex_bin = vm_bin.join("codex");
        aac_test_support::write_executable(
            &fake_codex_bin,
            make_fake_codex(&mode_file, &consume_log, account_id, email),
            0o755,
        )
        .unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();
        let vm_home_srv = vm_home.clone();
        let vm_xdg_srv = vm_xdg.clone();
        let vm_bin_srv = vm_bin.clone();
        let mode_file_srv = mode_file.clone();
        let bridge = std::thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            while !stop_flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let mut buf = Vec::new();
                        let _ = stream.read_to_end(&mut buf);
                        let payload: Value = serde_json::from_slice(&buf).unwrap_or(Value::Null);
                        let req = &payload["request"];
                        let action = req["action"].as_str().unwrap_or("");
                        let prev_mode = fs::read_to_string(&mode_file_srv).unwrap_or_default();
                        let effective_mode = if action == "send" {
                            prev_mode.trim().to_owned()
                        } else {
                            "ok".to_owned()
                        };
                        let _ = fs::write(&mode_file_srv, &effective_mode);
                        let now_ms = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap()
                            .as_millis() as i64;
                        let path_env = std::env::join_paths([
                            vm_bin_srv.clone(),
                            PathBuf::from("/usr/bin"),
                            PathBuf::from("/bin"),
                        ])
                        .unwrap();
                        let ans = aac_agent::codex_reset::handle_request_at(
                            req,
                            &vm_home_srv,
                            Some(&vm_xdg_srv),
                            Some(&path_env),
                            now_ms,
                        );
                        let _ = fs::write(&mode_file_srv, prev_mode.trim());
                        let mut out = serde_json::to_vec(&ans).unwrap();
                        out.push(b'\n');
                        let _ = stream.write_all(&out);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        let fake_ssh = format!(
            r#"#!/bin/sh
""":"
case " $* " in *" -G "*) exit 0 ;; esac
if command -v python3 >/dev/null 2>&1; then exec python3 "$0" "$@"; fi
exec /usr/bin/python3 "$0" "$@"
":"""
import socket, sys
if '-G' in sys.argv[1:]:
    sys.exit(0)
data = sys.stdin.buffer.read()
s = socket.create_connection(('127.0.0.1', {port}), timeout=20)
s.sendall(data)
s.shutdown(socket.SHUT_WR)
chunks = []
while True:
    c = s.recv(65536)
    if not c:
        break
    chunks.append(c)
s.close()
sys.stdout.buffer.write(b''.join(chunks))
"#,
            port = port,
        );

        let pkg_str = pkg.to_string_lossy().into_owned();
        let kh_str = known_hosts.to_string_lossy().into_owned();
        let srv = ResetServer::start_with_env(
            None,
            &[
                ("AAC_DASHBOARD_COMPUTER", "none"),
                ("AAC_AGENT_PACKAGE_ROOT", &pkg_str),
                ("AAC_AGENT_KNOWN_HOSTS_FILE", &kh_str),
            ],
            |ccs| {
                let bin_dir = ccs.parent().unwrap().parent().unwrap().join("bin");
                let ssh_bin = bin_dir.join("ssh");
                aac_test_support::write_executable(&ssh_bin, &fake_ssh, 0o755).unwrap();
                let profile =
                    json!({"type":"codex","created":"2026-11-01T00:00:00.000Z","last_used":null});
                write_private(
                    &ccs.join("codex-profiles.yaml"),
                    &serde_yaml::to_string(&json!({"profiles": {"f1off": profile}})).unwrap(),
                );
                write_private(
                    &ccs.join("logins-step3.json"),
                    &json!({"version":1,"since":"2026-11-29T14:00:00Z","codex":{
                        "f1off":{"identity": pin_key, "email": email}
                    }})
                    .to_string(),
                );
            },
        )
        .await;

        let inv = read_json(
            srv.client
                .get(format!(
                    "{}/api/accounts/codex:f1off/reset-claims",
                    srv.base
                ))
                .header(header::COOKIE, &srv.cookie_a)
                .send()
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(inv["status"], "ok", "{inv}");
        let gk = inv["grants"][0]["grantKey"].as_str().unwrap().to_owned();

        fs::write(&mode_file, "ok").unwrap();
        let prep1 = read_json(
            srv.client
                .post(format!(
                    "{}/api/accounts/codex:f1off/reset-claims/prepare",
                    srv.base
                ))
                .header(header::COOKIE, &srv.cookie_a)
                .header(header::ORIGIN, &srv.origin)
                .json(&json!({"grantKey": gk}))
                .send()
                .await
                .unwrap(),
        )
        .await;
        let tok1 = prep1["confirmationToken"].as_str().unwrap().to_owned();
        fs::write(&mode_file, "fail-rate-limits").unwrap();
        let claim1 = read_json(
            srv.client
                .post(format!(
                    "{}/api/accounts/codex:f1off/reset-claims",
                    srv.base
                ))
                .header(header::COOKIE, &srv.cookie_a)
                .header(header::ORIGIN, &srv.origin)
                .json(&json!({"grantKey": gk, "confirmationToken": tok1}))
                .send()
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(
            claim1["outcome"], "not-sent",
            "Finding 1 (off-host): pre-consume rateLimits/read error must settle not-sent: {claim1}"
        );
        assert_eq!(
            claim1["pending"], false,
            "Finding 1 (off-host): pre-consume error must clear hold: {claim1}"
        );
        assert!(
            !consume_log.exists(),
            "Finding 1 (off-host): pre-consume error must never call consume"
        );

        fs::write(&mode_file, "ok").unwrap();
        let prep2_resp = srv
            .client
            .post(format!(
                "{}/api/accounts/codex:f1off/reset-claims/prepare",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .header(header::ORIGIN, &srv.origin)
            .json(&json!({"grantKey": gk}))
            .send()
            .await
            .unwrap();
        assert_eq!(
            prep2_resp.status(),
            StatusCode::OK,
            "Finding 1 (off-host): prepare after cleared pre-consume error must succeed"
        );
        let prep2 = read_json(prep2_resp).await;
        let tok2 = prep2["confirmationToken"].as_str().unwrap().to_owned();

        fs::write(&mode_file, "fail-consume").unwrap();
        let claim2 = read_json(
            srv.client
                .post(format!(
                    "{}/api/accounts/codex:f1off/reset-claims",
                    srv.base
                ))
                .header(header::COOKIE, &srv.cookie_a)
                .header(header::ORIGIN, &srv.origin)
                .json(&json!({"grantKey": gk, "confirmationToken": tok2}))
                .send()
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(
            claim2["outcome"], "claimed-unconfirmed",
            "Finding 1 (off-host): post-consume error must stay ambiguous: {claim2}"
        );
        assert_eq!(claim2["pending"], true, "{claim2}");
        assert_eq!(fs::read_to_string(&consume_log).unwrap().lines().count(), 1);
        let blocked = srv
            .client
            .post(format!(
                "{}/api/accounts/codex:f1off/reset-claims/prepare",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .header(header::ORIGIN, &srv.origin)
            .json(&json!({"grantKey": gk}))
            .send()
            .await
            .unwrap();
        assert_eq!(blocked.status(), StatusCode::CONFLICT);
        assert_eq!(read_json(blocked).await["reason"], "check-again-required");

        stop.store(true, Ordering::Relaxed);
        let _ = bridge.join();
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn step3_offhost_local_registry_lookup_failure_settles_not_sent_without_ssh_send() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    };

    #[derive(Clone, Copy, Debug)]
    enum LookupFault {
        DamageRegistry,
        UnreadableRegistrySymlink,
        RemoveRegistry,
        DropSelectedProfile,
        DamageSwitch,
    }

    let work = tempfile::tempdir().unwrap();
    let work_root = fs::canonicalize(work.path()).unwrap();
    let pkg = work_root.join("pkg");
    let ssh_dir = work_root.join("ssh");
    let vm_home = work_root.join("vm-home");
    let vm_xdg = work_root.join("vm-xdg");
    let vm_bin = vm_home.join(".local/bin");
    for d in [&pkg.join("config"), &ssh_dir, &vm_home, &vm_xdg, &vm_bin] {
        fs::create_dir_all(d).unwrap();
    }
    for private in [&vm_home, &vm_xdg] {
        fs::set_permissions(private, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let known_hosts = ssh_dir.join("known_hosts");
    fs::write(&known_hosts, "").unwrap();
    fs::write(
        pkg.join("config/agent-artifacts.json"),
        json!({"artifacts": [{
            "target": "x86_64-unknown-linux-gnu",
            "version": "0.1.0",
            "sha256": "d".repeat(64),
            "file": "dist/agent/x86_64-unknown-linux-gnu/aac-agent"
        }]})
        .to_string(),
    )
    .unwrap();

    let account_id_1 = "acct-astra-f1";
    let email_1 = "fixture-acct-astra-f1@example.invalid";
    let (_folder_1, pin_key_1) = seed_t3_login(&vm_home, "astraf1", account_id_1, "user-astra-f1");
    let account_id_2 = "acct-astra-f2";
    let email_2 = "fixture-acct-astra-f2@example.invalid";
    let (_folder_2, pin_key_2) = seed_t3_login(&vm_home, "astraf2", account_id_2, "user-astra-f2");

    let mode_file = work_root.join("mode.txt");
    let consume_log = work_root.join("consume.log");
    fs::write(&mode_file, "ok").unwrap();
    let fake_codex_bin = vm_bin.join("codex");
    aac_test_support::write_executable(&fake_codex_bin, format!(
            r#"#!/usr/bin/python3
import json, os, sys
home = os.environ['CODEX_HOME']
who = json.load(open(os.path.join(home, 'auth.json')))['tokens']['account_id']
mode = open({mode:?}).read().strip()
err = {{'code': -32000, 'message': 'transient upstream backend error'}}
for line in sys.stdin:
    req = json.loads(line)
    if 'id' not in req:
        continue
    m = req['method']
    if m == 'initialize':
        print(json.dumps({{'id': req['id'], 'result': {{}}}}), flush=True)
    elif m == 'account/read':
        print(json.dumps({{'id': req['id'], 'result': {{'account': {{'type': 'chatgpt', 'email': 'fixture-' + who + '@example.invalid'}}}}}}), flush=True)
    elif m == 'account/rateLimits/read':
        print(json.dumps({{'id': req['id'], 'result': {{
            'accountId': who,
            'rateLimits': {{'primary': {{'usedPercent': 20}}, 'secondary': {{'usedPercent': 45}}}},
            'rateLimitResetCredits': {{
                'availableCount': 1,
                'credits': [{{'id': 'credit-' + who, 'resetType': 'codexRateLimits', 'status': 'available'}}]
            }}
        }}}}), flush=True)
    elif m == 'account/rateLimitResetCredit/consume':
        with open({consume:?}, 'a') as f:
            f.write('1\n')
        if mode == 'fail-consume':
            print(json.dumps({{'id': req['id'], 'error': err}}), flush=True)
        else:
            print(json.dumps({{'id': req['id'], 'result': {{'outcome': 'reset'}}}}), flush=True)
"#,
            mode = mode_file.to_string_lossy(),
            consume = consume_log.to_string_lossy(),
        ), 0o755)
    .unwrap();

    let armed_fault: Arc<Mutex<Option<(PathBuf, LookupFault)>>> = Arc::new(Mutex::new(None));
    let ssh_send_count = Arc::new(AtomicUsize::new(0));
    let decoy_registry = work_root.join("decoy-registry.yaml");
    fs::write(&decoy_registry, "profiles: {}\n").unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = stop.clone();
    let vm_home_srv = vm_home.clone();
    let vm_xdg_srv = vm_xdg.clone();
    let vm_bin_srv = vm_bin.clone();
    let armed_fault_srv = armed_fault.clone();
    let ssh_send_count_srv = ssh_send_count.clone();
    let decoy_registry_srv = decoy_registry.clone();
    let bridge = std::thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        while !stop_flag.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let mut buf = Vec::new();
                    let _ = stream.read_to_end(&mut buf);
                    let payload: Value = serde_json::from_slice(&buf).unwrap_or(Value::Null);
                    let req = &payload["request"];
                    let action = req["action"].as_str().unwrap_or("");
                    if action == "send" {
                        ssh_send_count_srv.fetch_add(1, Ordering::SeqCst);
                    }
                    let now_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_millis() as i64;
                    let path_env = std::env::join_paths([
                        vm_bin_srv.clone(),
                        PathBuf::from("/usr/bin"),
                        PathBuf::from("/bin"),
                    ])
                    .unwrap();
                    let ans = aac_agent::codex_reset::handle_request_at(
                        req,
                        &vm_home_srv,
                        Some(&vm_xdg_srv),
                        Some(&path_env),
                        now_ms,
                    );
                    if action == "read"
                        && ans.get("snapshot").is_some()
                        && let Some((ccs_dir, fault)) = armed_fault_srv.lock().unwrap().take()
                    {
                        let reg_path = ccs_dir.join("codex-profiles.yaml");
                        match fault {
                            LookupFault::DamageRegistry => {
                                write_private(&reg_path, "profiles: [broken\n");
                            }
                            LookupFault::UnreadableRegistrySymlink => {
                                let _ = fs::remove_file(&reg_path);
                                std::os::unix::fs::symlink(&decoy_registry_srv, &reg_path).unwrap();
                            }
                            LookupFault::RemoveRegistry => {
                                fs::remove_file(&reg_path).unwrap();
                            }
                            LookupFault::DropSelectedProfile => {
                                write_private(
                                    &reg_path,
                                    &serde_yaml::to_string(&json!({
                                        "profiles": {
                                            "otheracct": {
                                                "type": "codex",
                                                "created": "2026-11-01T00:00:00.000Z",
                                                "last_used": null
                                            }
                                        }
                                    }))
                                    .unwrap(),
                                );
                            }
                            LookupFault::DamageSwitch => {
                                write_private(
                                    &ccs_dir.join("logins-step3.json"),
                                    "{\"version\":2}",
                                );
                            }
                        }
                    }
                    let mut out = serde_json::to_vec(&ans).unwrap();
                    out.push(b'\n');
                    let _ = stream.write_all(&out);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    let fake_ssh = format!(
        r#"#!/bin/sh
""":"
case " $* " in *" -G "*) exit 0 ;; esac
if command -v python3 >/dev/null 2>&1; then exec python3 "$0" "$@"; fi
exec /usr/bin/python3 "$0" "$@"
":"""
import socket, sys
if '-G' in sys.argv[1:]:
    sys.exit(0)
data = sys.stdin.buffer.read()
s = socket.create_connection(('127.0.0.1', {port}), timeout=20)
s.sendall(data)
s.shutdown(socket.SHUT_WR)
chunks = []
while True:
    c = s.recv(65536)
    if not c:
        break
    chunks.append(c)
s.close()
sys.stdout.buffer.write(b''.join(chunks))
"#,
        port = port,
    );

    let profile_entry = json!({
        "type": "codex",
        "created": "2026-11-01T00:00:00.000Z",
        "last_used": null
    });
    let healthy_registry = serde_yaml::to_string(&json!({
        "profiles": {
            "astraf1": profile_entry,
            "astraf2": profile_entry
        }
    }))
    .unwrap();
    let healthy_switch = json!({
        "version": 1,
        "since": "2026-11-29T14:00:00Z",
        "codex": {
            "astraf1": {"identity": pin_key_1, "email": email_1},
            "astraf2": {"identity": pin_key_2, "email": email_2}
        }
    })
    .to_string();

    let pkg_str = pkg.to_string_lossy().into_owned();
    let kh_str = known_hosts.to_string_lossy().into_owned();
    let healthy_registry_boot = healthy_registry.clone();
    let healthy_switch_boot = healthy_switch.clone();
    let srv = ResetServer::start_with_env(
        None,
        &[
            ("AAC_DASHBOARD_COMPUTER", "none"),
            ("AAC_AGENT_PACKAGE_ROOT", &pkg_str),
            ("AAC_AGENT_KNOWN_HOSTS_FILE", &kh_str),
        ],
        move |ccs| {
            let bin_dir = ccs.parent().unwrap().parent().unwrap().join("bin");
            let ssh_bin = bin_dir.join("ssh");
            aac_test_support::write_executable(&ssh_bin, &fake_ssh, 0o755).unwrap();
            write_private(&ccs.join("codex-profiles.yaml"), &healthy_registry_boot);
            write_private(&ccs.join("logins-step3.json"), &healthy_switch_boot);
        },
    )
    .await;

    let inv1 = read_json(
        srv.client
            .get(format!(
                "{}/api/accounts/codex:astraf1/reset-claims",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(inv1["status"], "ok", "{inv1}");
    let gk1 = inv1["grants"][0]["grantKey"].as_str().unwrap().to_owned();

    let inv2 = read_json(
        srv.client
            .get(format!(
                "{}/api/accounts/codex:astraf2/reset-claims",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(inv2["status"], "ok", "{inv2}");
    let gk2 = inv2["grants"][0]["grantKey"].as_str().unwrap().to_owned();

    for (profile, gk, fault) in [
        ("astraf1", gk1.as_str(), LookupFault::DamageRegistry),
        (
            "astraf1",
            gk1.as_str(),
            LookupFault::UnreadableRegistrySymlink,
        ),
        ("astraf1", gk1.as_str(), LookupFault::RemoveRegistry),
        ("astraf2", gk2.as_str(), LookupFault::DropSelectedProfile),
        ("astraf2", gk2.as_str(), LookupFault::DamageSwitch),
    ] {
        let prep_resp = srv
            .client
            .post(format!(
                "{}/api/accounts/codex:{profile}/reset-claims/prepare",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .header(header::ORIGIN, &srv.origin)
            .json(&json!({"grantKey": gk}))
            .send()
            .await
            .unwrap();
        assert_eq!(
            prep_resp.status(),
            StatusCode::OK,
            "prepare before {fault:?} must succeed"
        );
        let prep = read_json(prep_resp).await;
        let tok = prep["confirmationToken"].as_str().unwrap().to_owned();

        *armed_fault.lock().unwrap() = Some((srv.ccs.clone(), fault));
        let claim_resp = srv
            .client
            .post(format!(
                "{}/api/accounts/codex:{profile}/reset-claims",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .header(header::ORIGIN, &srv.origin)
            .json(&json!({"grantKey": gk, "confirmationToken": tok}))
            .send()
            .await
            .unwrap();
        assert_eq!(claim_resp.status(), StatusCode::OK, "{fault:?}");
        let claim = read_json(claim_resp).await;
        assert_eq!(
            claim["outcome"], "not-sent",
            "{fault:?}: local step-3 lookup failure before SSH must settle not-sent: {claim}"
        );
        assert_eq!(
            claim["pending"], false,
            "{fault:?}: local step-3 lookup failure before SSH must clear hold: {claim}"
        );
        assert_eq!(
            ssh_send_count.load(Ordering::SeqCst),
            0,
            "{fault:?}: zero SSH send requests must be issued"
        );
        assert!(
            !consume_log.exists(),
            "{fault:?}: zero consume calls must be issued"
        );
        assert!(
            armed_fault.lock().unwrap().is_none(),
            "{fault:?}: fresh-read fault hook must have fired"
        );

        let reg_path = srv.ccs.join("codex-profiles.yaml");
        let _ = fs::remove_file(&reg_path);
        write_private(&reg_path, &healthy_registry);
        write_private(&srv.ccs.join("logins-step3.json"), &healthy_switch);

        let inv_after = read_json(
            srv.client
                .get(format!(
                    "{}/api/accounts/codex:{profile}/reset-claims",
                    srv.base
                ))
                .header(header::COOKIE, &srv.cookie_a)
                .send()
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(inv_after["status"], "ok", "{fault:?}: {inv_after}");
        assert!(
            inv_after["pendingAttempt"].is_null(),
            "{fault:?}: cleared hold must leave no pendingAttempt: {inv_after}"
        );
    }

    let prep_restored_1 = srv
        .client
        .post(format!(
            "{}/api/accounts/codex:astraf1/reset-claims/prepare",
            srv.base
        ))
        .header(header::COOKIE, &srv.cookie_a)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"grantKey": gk1}))
        .send()
        .await
        .unwrap();
    assert_eq!(
        prep_restored_1.status(),
        StatusCode::OK,
        "prepare on astraf1 after restoring registry must succeed"
    );

    let prep_post = srv
        .client
        .post(format!(
            "{}/api/accounts/codex:astraf2/reset-claims/prepare",
            srv.base
        ))
        .header(header::COOKIE, &srv.cookie_a)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"grantKey": gk2}))
        .send()
        .await
        .unwrap();
    assert_eq!(
        prep_post.status(),
        StatusCode::OK,
        "prepare on astraf2 after restoring registry must succeed"
    );
    let tok_post = read_json(prep_post).await["confirmationToken"]
        .as_str()
        .unwrap()
        .to_owned();
    fs::write(&mode_file, "fail-consume").unwrap();
    let claim_post = read_json(
        srv.client
            .post(format!(
                "{}/api/accounts/codex:astraf2/reset-claims",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .header(header::ORIGIN, &srv.origin)
            .json(&json!({"grantKey": gk2, "confirmationToken": tok_post}))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(
        claim_post["outcome"], "claimed-unconfirmed",
        "post-dispatch consume error must stay ambiguous: {claim_post}"
    );
    assert_eq!(claim_post["pending"], true, "{claim_post}");
    assert_eq!(ssh_send_count.load(Ordering::SeqCst), 1);
    assert_eq!(fs::read_to_string(&consume_log).unwrap().lines().count(), 1);
    let blocked = srv
        .client
        .post(format!(
            "{}/api/accounts/codex:astraf2/reset-claims/prepare",
            srv.base
        ))
        .header(header::COOKIE, &srv.cookie_a)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"grantKey": gk2}))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked.status(), StatusCode::CONFLICT);
    assert_eq!(read_json(blocked).await["reason"], "check-again-required");

    stop.store(true, Ordering::Relaxed);
    let _ = bridge.join();

    let sw_off_dir = tempfile::tempdir().unwrap();
    let sw_off_arm = sw_off_dir.path().join("remove-registry-path");
    let sw_off_consume = sw_off_dir.path().join("consume.log");
    let sw_off_codex = format!(
        r#"#!/usr/bin/python3
import json, os, sys
home = os.environ['CODEX_HOME']
who = json.load(open(os.path.join(home, 'auth.json')))['tokens']['account_id']
for line in sys.stdin:
    req = json.loads(line)
    if 'id' not in req:
        continue
    m = req['method']
    if m == 'initialize':
        res = {{}}
    elif m == 'account/read':
        res = {{'account': {{'type': 'chatgpt', 'email': 'fixture-' + who + '@example.invalid'}}}}
    elif m == 'account/rateLimits/read':
        res = {{
            'accountId': who,
            'rateLimits': {{'primary': {{'usedPercent': 15}}, 'secondary': {{'usedPercent': 40}}}},
            'rateLimitResetCredits': {{
                'availableCount': 1,
                'credits': [{{'id': 'credit-swoff', 'resetType': 'codexRateLimits', 'status': 'available'}}]
            }}
        }}
        if os.path.exists({arm:?}):
            target = open({arm:?}).read().strip()
            os.unlink({arm:?})
            os.unlink(target)
    elif m == 'account/rateLimitResetCredit/consume':
        with open({consume:?}, 'a') as f:
            f.write('1\n')
        res = {{'outcome': 'reset'}}
    else:
        res = {{}}
    print(json.dumps({{'id': req['id'], 'result': res}}), flush=True)
"#,
        arm = sw_off_arm.to_string_lossy(),
        consume = sw_off_consume.to_string_lossy(),
    );
    let srv_off = ResetServer::start(Some(&sw_off_codex), |ccs| {
        seed_codex_profile(
            ccs,
            "swoffacct",
            "acct-swoff-1",
            json!({"primary": 15, "secondary": 40, "spent": false}),
        );
    })
    .await;
    let off_inv = read_json(
        srv_off
            .client
            .get(format!(
                "{}/api/accounts/codex:swoffacct/reset-claims",
                srv_off.base
            ))
            .header(header::COOKIE, &srv_off.cookie_a)
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(off_inv["status"], "ok", "{off_inv}");
    let off_gk = off_inv["grants"][0]["grantKey"]
        .as_str()
        .unwrap()
        .to_owned();
    let off_prep = read_json(
        srv_off
            .client
            .post(format!(
                "{}/api/accounts/codex:swoffacct/reset-claims/prepare",
                srv_off.base
            ))
            .header(header::COOKIE, &srv_off.cookie_a)
            .header(header::ORIGIN, &srv_off.origin)
            .json(&json!({"grantKey": off_gk}))
            .send()
            .await
            .unwrap(),
    )
    .await;
    let off_tok = off_prep["confirmationToken"].as_str().unwrap().to_owned();
    fs::write(
        &sw_off_arm,
        srv_off
            .ccs
            .join("codex-profiles.yaml")
            .to_string_lossy()
            .as_bytes(),
    )
    .unwrap();
    let off_claim = read_json(
        srv_off
            .client
            .post(format!(
                "{}/api/accounts/codex:swoffacct/reset-claims",
                srv_off.base
            ))
            .header(header::COOKIE, &srv_off.cookie_a)
            .header(header::ORIGIN, &srv_off.origin)
            .json(&json!({"grantKey": off_gk, "confirmationToken": off_tok}))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(
        off_claim["outcome"], "claimed-unconfirmed",
        "switch-off saved-copy lookup error must preserve legacy behavior: {off_claim}"
    );
    assert_eq!(off_claim["pending"], true, "{off_claim}");
    assert!(!sw_off_consume.exists());
}

#[cfg(target_os = "linux")]
fn build_claude_fake_ssh(
    log_path: &Path,
    state_path: &Path,
    win_sha: &str,
    binding: &str,
    source_binding: &str,
) -> String {
    format!(
        r#"#!/bin/sh
""":"
case " $* " in *" -G "*) exit 0 ;; esac
if command -v python3 >/dev/null 2>&1; then exec python3 "$0" "$@"; fi
exec /usr/bin/python3 "$0" "$@"
":"""
import base64, json, sys, time
argv = sys.argv[1:]
if '-G' in argv:
    sys.exit(0)
sep = argv.index('--')
alias = argv[sep + 1]
remote_cmd = argv[sep + 2]
raw = sys.stdin.buffer.read().decode('utf-8')
payload = json.loads(raw)
req = payload['request']
assert alias == 'fixture-win', alias
encoded = remote_cmd.split('-EncodedCommand ', 1)[1]
decoded = base64.b64decode(encoded).decode('utf-16-le')
assert {sha:?} in decoded, decoded
state_file = {state:?}
log_file = {log:?}
state = json.load(open(state_file, encoding='utf-8'))
action = req['action']
profile = req['profile']
acct = state['profiles'][profile]
now_ms = int(time.time() * 1000)
observed_ms = now_ms - int(acct.get('observedAgeMs', 0))

def record(entry):
    with open(log_file, 'a', encoding='utf-8') as f:
        f.write(json.dumps(entry) + '\n')

def count_usage_reads():
    try:
        lines = open(log_file, encoding='utf-8').read().splitlines()
    except FileNotFoundError:
        return 0
    return sum(1 for line in lines if line and json.loads(line).get('kind') == 'usage_read' and json.loads(line).get('profile') == profile)

if action == 'capture':
    if acct.get('spent') and acct.get('captureExitAfterSpent') is not None:
        record({{'kind': 'capture_down', 'profile': profile}})
        sys.exit(int(acct['captureExitAfterSpent']))
    record({{'kind': 'capture', 'profile': profile}})
    print(json.dumps({{
        'account': acct['accountId'],
        'organization': acct['orgId'],
        'savedLoginBinding': {binding:?},
        'observedAtMs': observed_ms,
    }}))
    sys.exit(0)

if action == 'read':
    record({{'kind': 'usage_read', 'phase': 'read', 'profile': profile}})
    if (
        acct.get('readMode') == 'rate-limited'
        or (acct.get('spent') and acct.get('readModeAfterSpent') == 'rate-limited')
        or count_usage_reads() > acct['maxUsageReads']
    ):
        print(json.dumps({{'unavailable': True, 'reason': 'rate-limited'}}))
        sys.exit(0)
    spent = acct['spent']
    print(json.dumps({{
        'identity': {{
            'provider': 'claude',
            'account': acct['accountId'],
            'organization': acct['orgId'],
            'profile': profile,
            'host': req['host'],
        }},
        'observedAtMs': observed_ms,
        'savedLoginBinding': {binding:?},
        'raw': {{
            'eligible': True,
            'grants': [{{
                'id': 'grant-burst-1',
                'resets_left': 0 if spent else 1,
                'resets_total': 1,
                'paused': False,
                'usable_now': not spent,
                'clears': ['five_hour', 'seven_day'],
            }}]
        }},
        'expiries': [None],
        'windows': {{
            'five_hour': 0 if spent else 17,
            'seven_day': 0 if spent else 100,
        }},
        'sourceBinding': {source_binding:?},
        'accountLabel': 'Claude: fixture@example.invalid (Pro)',
    }}))
    sys.exit(0)

if action == 'claim':
    record({{'kind': 'usage_read', 'phase': 'claim_pre_post', 'profile': profile}})
    mode = acct.get('claimMode', 'ok')
    if mode == 'not-sent-rate-limited' or count_usage_reads() > acct['maxUsageReads']:
        print(json.dumps({{'outcome': 'not-sent', 'reason': 'rate-limited'}}))
        sys.exit(0)
    if mode == 'not-sent-identity-changed':
        print(json.dumps({{'outcome': 'not-sent', 'reason': 'identity-changed'}}))
        sys.exit(0)
    write = req['write']
    assert write['sourceBinding'] == {source_binding:?}, write
    assert write['identity']['account'] == acct['accountId'], write
    assert write['identity']['organization'] == acct['orgId'], write
    assert write['body']['grant_id'] == 'grant-burst-1', write
    record({{'kind': 'reset_post', 'profile': profile}})
    acct['spent'] = True
    json.dump(state, open(state_file, 'w', encoding='utf-8'))
    print(json.dumps({{'outcome': 'reset'}}))
    sys.exit(0)

sys.exit(2)
"#,
        sha = win_sha,
        state = state_path.to_string_lossy(),
        log = log_path.to_string_lossy(),
        binding = binding,
        source_binding = source_binding,
    )
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn claude_reset_flow_stays_within_two_usage_reads_before_claim_post() {
    let work = tempfile::tempdir().expect("tempdir");
    let work_root = fs::canonicalize(work.path()).expect("canonical tempdir");
    let pkg = work_root.join("pkg");
    let ssh_dir = work_root.join("ssh");
    fs::create_dir_all(pkg.join("config")).expect("pkg config dir");
    fs::create_dir_all(&ssh_dir).expect("ssh dir");
    let known_hosts = ssh_dir.join("known_hosts");
    fs::write(&known_hosts, "").expect("known_hosts");
    let win_sha = "e".repeat(64);
    fs::write(
        pkg.join("config/agent-artifacts.json"),
        json!({"artifacts": [{
            "target": "x86_64-pc-windows-msvc",
            "version": "0.1.0",
            "sha256": win_sha,
            "file": "dist/agent/x86_64-pc-windows-msvc/aac-agent.exe"
        }]})
        .to_string(),
    )
    .expect("agent artifacts");

    let ssh_log = work_root.join("claude-calls.jsonl");
    let state_file = work_root.join("claude-state.json");
    let binding = "a".repeat(64);
    let source_binding = "b".repeat(64);
    fs::write(
        &state_file,
        json!({
            "profiles": {
                "burst": {
                    "accountId": "11111111-1111-1111-1111-111111111111",
                    "orgId": "22222222-2222-2222-2222-222222222222",
                    "spent": false,
                    "maxUsageReads": 5,
                    "claimMode": "ok"
                },
                "preflight": {
                    "accountId": "33333333-3333-3333-3333-333333333333",
                    "orgId": "44444444-4444-4444-4444-444444444444",
                    "spent": false,
                    "maxUsageReads": 5,
                    "claimMode": "not-sent-identity-changed"
                }
            }
        })
        .to_string(),
    )
    .expect("state file");

    let fake_ssh =
        build_claude_fake_ssh(&ssh_log, &state_file, &win_sha, &binding, &source_binding);
    let pkg_str = pkg.to_string_lossy().into_owned();
    let kh_str = known_hosts.to_string_lossy().into_owned();
    let srv = ResetServer::start_with_env(
        None,
        &[
            ("AAC_DASHBOARD_COMPUTER", "none"),
            ("AAC_AGENT_PACKAGE_ROOT", &pkg_str),
            ("AAC_AGENT_KNOWN_HOSTS_FILE", &kh_str),
        ],
        |ccs| {
            let bin_dir = ccs
                .parent()
                .expect("ccs parent")
                .parent()
                .expect("home parent")
                .join("bin");
            aac_test_support::write_executable(bin_dir.join("ssh"), &fake_ssh, 0o755)
                .expect("fake ssh");
            write_private(
                &ccs.join("claude-desktop-profiles.json"),
                &json!({
                    "version": 1,
                    "profiles": [
                        {
                            "id": "burst",
                            "email": "burst@example.invalid",
                            "windows": {
                                "launcherName": "Claude (burst)",
                                "profilePath": "C:\\Users\\fixture\\AppData\\Roaming\\Claude-burst",
                                "sshHost": "fixture-win"
                            }
                        },
                        {
                            "id": "preflight",
                            "email": "preflight@example.invalid",
                            "windows": {
                                "launcherName": "Claude (preflight)",
                                "profilePath": "C:\\Users\\fixture\\AppData\\Roaming\\Claude-preflight",
                                "sshHost": "fixture-win"
                            }
                        }
                    ]
                })
                .to_string(),
            );
        },
    )
    .await;

    let inv = read_json(
        srv.client
            .get(format!(
                "{}/api/accounts/claude:burst/reset-claims",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .send()
            .await
            .expect("inventory"),
    )
    .await;
    assert_eq!(inv["status"], "ok", "{inv}");
    let grant_key = inv["grants"][0]["grantKey"]
        .as_str()
        .expect("grantKey")
        .to_owned();

    let prep_resp = srv
        .client
        .post(format!(
            "{}/api/accounts/claude:burst/reset-claims/prepare",
            srv.base
        ))
        .header(header::COOKIE, &srv.cookie_a)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"grantKey": grant_key}))
        .send()
        .await
        .expect("prepare");
    assert_eq!(prep_resp.status(), StatusCode::OK);
    let prep = read_json(prep_resp).await;
    let token = prep["confirmationToken"]
        .as_str()
        .expect("confirmationToken")
        .to_owned();

    let claim_resp = srv
        .client
        .post(format!(
            "{}/api/accounts/claude:burst/reset-claims",
            srv.base
        ))
        .header(header::COOKIE, &srv.cookie_a)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"grantKey": grant_key, "confirmationToken": token}))
        .send()
        .await
        .expect("claim");
    assert_eq!(claim_resp.status(), StatusCode::OK);
    let claim = read_json(claim_resp).await;
    assert_eq!(claim["outcome"], "claimed", "{claim}");
    assert_eq!(claim["verification"], "confirmed", "{claim}");
    assert_eq!(claim["pending"], false, "{claim}");

    let events: Vec<Value> = fs::read_to_string(&ssh_log)
        .expect("call log")
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str::<Value>(line).expect("log json"))
        .filter(|entry| entry["profile"] == "burst")
        .collect();
    let post_index = events
        .iter()
        .position(|entry| entry["kind"] == "reset_post")
        .expect("reset_post recorded");
    let usage_reads_before_post = events[..post_index]
        .iter()
        .filter(|entry| entry["kind"] == "usage_read")
        .count();
    let total_usage_reads = events
        .iter()
        .filter(|entry| entry["kind"] == "usage_read")
        .count();
    let total_posts = events
        .iter()
        .filter(|entry| entry["kind"] == "reset_post")
        .count();
    assert_eq!(total_posts, 1, "events: {events:?}");
    assert!(
        usage_reads_before_post <= 2,
        "expected at most 2 provider usage reads before reset POST, got {usage_reads_before_post}: {events:?}"
    );
    assert!(
        total_usage_reads <= 3,
        "expected at most 3 provider usage reads across inventory+prepare+claim+verify, got {total_usage_reads}: {events:?}"
    );

    let pre_inv = read_json(
        srv.client
            .get(format!(
                "{}/api/accounts/claude:preflight/reset-claims",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .send()
            .await
            .expect("preflight inventory"),
    )
    .await;
    let pre_gk = pre_inv["grants"][0]["grantKey"]
        .as_str()
        .expect("preflight grantKey")
        .to_owned();
    let pre_prep = read_json(
        srv.client
            .post(format!(
                "{}/api/accounts/claude:preflight/reset-claims/prepare",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .header(header::ORIGIN, &srv.origin)
            .json(&json!({"grantKey": pre_gk}))
            .send()
            .await
            .expect("preflight prepare"),
    )
    .await;
    let pre_tok = pre_prep["confirmationToken"]
        .as_str()
        .expect("preflight token")
        .to_owned();
    let pre_claim = read_json(
        srv.client
            .post(format!(
                "{}/api/accounts/claude:preflight/reset-claims",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .header(header::ORIGIN, &srv.origin)
            .json(&json!({"grantKey": pre_gk, "confirmationToken": pre_tok}))
            .send()
            .await
            .expect("preflight claim"),
    )
    .await;
    assert_eq!(pre_claim["outcome"], "not-sent", "{pre_claim}");
    assert_eq!(
        pre_claim["refusalReason"], "identity-changed",
        "{pre_claim}"
    );
    assert_eq!(pre_claim["providerSuccess"], false, "{pre_claim}");
    let pre_events: Vec<Value> = fs::read_to_string(&ssh_log)
        .expect("call log")
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str::<Value>(line).expect("log json"))
        .filter(|entry| entry["profile"] == "preflight")
        .collect();
    assert_eq!(
        pre_events
            .iter()
            .filter(|entry| entry["kind"] == "reset_post")
            .count(),
        0,
        "pre-POST host guard refusal must never dispatch POST: {pre_events:?}"
    );
    assert_eq!(
        pre_events
            .iter()
            .filter(|entry| entry["kind"] == "usage_read")
            .count(),
        2,
        "not-sent pre-POST refusal skips verify read: {pre_events:?}"
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn claude_reset_no_op_conflict_emits_no_ws_hint() {
    let work = tempfile::tempdir().expect("tempdir");
    let work_root = fs::canonicalize(work.path()).expect("canonical tempdir");
    let pkg = work_root.join("pkg");
    let ssh_dir = work_root.join("ssh");
    fs::create_dir_all(pkg.join("config")).expect("pkg config dir");
    fs::create_dir_all(&ssh_dir).expect("ssh dir");
    let known_hosts = ssh_dir.join("known_hosts");
    fs::write(&known_hosts, "").expect("known_hosts");
    let win_sha = "f".repeat(64);
    fs::write(
        pkg.join("config/agent-artifacts.json"),
        json!({"artifacts": [{
            "target": "x86_64-pc-windows-msvc",
            "version": "0.1.0",
            "sha256": win_sha,
            "file": "dist/agent/x86_64-pc-windows-msvc/aac-agent.exe"
        }]})
        .to_string(),
    )
    .expect("agent artifacts");

    let ssh_log = work_root.join("ws-calls.jsonl");
    let state_file = work_root.join("ws-state.json");
    let binding = "a".repeat(64);
    let source_binding = "b".repeat(64);
    fs::write(
        &state_file,
        json!({
            "profiles": {
                "noop": {
                    "accountId": "55555555-5555-5555-5555-555555555555",
                    "orgId": "66666666-6666-6666-6666-666666666666",
                    "spent": false,
                    "maxUsageReads": 5,
                    "claimMode": "ok"
                }
            }
        })
        .to_string(),
    )
    .expect("state file");

    let fake_ssh =
        build_claude_fake_ssh(&ssh_log, &state_file, &win_sha, &binding, &source_binding);
    let pkg_str = pkg.to_string_lossy().into_owned();
    let kh_str = known_hosts.to_string_lossy().into_owned();
    let srv = ResetServer::start_with_env(
        None,
        &[
            ("AAC_DASHBOARD_COMPUTER", "none"),
            ("AAC_AGENT_PACKAGE_ROOT", &pkg_str),
            ("AAC_AGENT_KNOWN_HOSTS_FILE", &kh_str),
        ],
        |ccs| {
            let bin_dir = ccs
                .parent()
                .expect("ccs parent")
                .parent()
                .expect("home parent")
                .join("bin");
            aac_test_support::write_executable(bin_dir.join("ssh"), &fake_ssh, 0o755)
                .expect("fake ssh");
            write_private(
                &ccs.join("claude-desktop-profiles.json"),
                &json!({
                    "version": 1,
                    "profiles": [{
                        "id": "noop",
                        "email": "noop@example.invalid",
                        "windows": {
                            "launcherName": "Claude (noop)",
                            "profilePath": "C:\\Users\\fixture\\AppData\\Roaming\\Claude-noop",
                            "sshHost": "fixture-win"
                        }
                    }]
                })
                .to_string(),
            );
        },
    )
    .await;

    let ws_url = format!("{}/ws", srv.base.replace("http://", "ws://"));
    let mut ws_req = ws_url.into_client_request().expect("ws request");
    ws_req
        .headers_mut()
        .insert(header::ORIGIN, srv.origin.parse().expect("origin header"));
    ws_req
        .headers_mut()
        .insert(header::COOKIE, srv.cookie_a.parse().expect("cookie header"));
    let (mut ws, _) = tokio::time::timeout(Duration::from_secs(30), connect_async(ws_req))
        .await
        .expect("ws connect timed out")
        .expect("ws connect");

    let inv = read_json(
        srv.client
            .get(format!(
                "{}/api/accounts/claude:noop/reset-claims",
                srv.base
            ))
            .header(header::COOKIE, &srv.cookie_a)
            .send()
            .await
            .expect("inventory"),
    )
    .await;
    let grant_key = inv["grants"][0]["grantKey"]
        .as_str()
        .expect("grantKey")
        .to_owned();

    let prep1 = srv
        .client
        .post(format!(
            "{}/api/accounts/claude:noop/reset-claims/prepare",
            srv.base
        ))
        .header(header::COOKIE, &srv.cookie_a)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"grantKey": grant_key}))
        .send()
        .await
        .expect("first prepare");
    assert_eq!(prep1.status(), StatusCode::OK);

    let frame = tokio::time::timeout(Duration::from_secs(30), ws.next())
        .await
        .expect("ws frame after successful prepare timed out")
        .expect("ws stream open")
        .expect("ws frame ok");
    let msg: Value = match frame {
        Message::Text(text) => serde_json::from_str(&text).expect("ws json"),
        other => panic!("unexpected ws frame: {other:?}"),
    };
    assert_eq!(msg["type"], "reset-claims-changed");

    let prep2 = srv
        .client
        .post(format!(
            "{}/api/accounts/claude:noop/reset-claims/prepare",
            srv.base
        ))
        .header(header::COOKIE, &srv.cookie_a)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"grantKey": grant_key}))
        .send()
        .await
        .expect("duplicate prepare");
    assert_eq!(prep2.status(), StatusCode::CONFLICT);
    assert_eq!(read_json(prep2).await["reason"], "claim-token-outstanding");

    let unexpected = tokio::time::timeout(Duration::from_millis(300), ws.next()).await;
    assert!(
        unexpected.is_err(),
        "no-op 409 conflict must not broadcast reset-claims-changed: {unexpected:?}"
    );
}

#[cfg(target_os = "linux")]
struct ClaudeFixtureHarness {
    _work: tempfile::TempDir,
    srv: ResetServer,
    ssh_log: PathBuf,
    state_file: PathBuf,
}

#[cfg(target_os = "linux")]
impl ClaudeFixtureHarness {
    async fn start(profiles_state: Value, profile_names: &[&str]) -> Self {
        let work = tempfile::tempdir().expect("tempdir");
        let work_root = fs::canonicalize(work.path()).expect("canonical tempdir");
        let pkg = work_root.join("pkg");
        let ssh_dir = work_root.join("ssh");
        fs::create_dir_all(pkg.join("config")).expect("pkg config dir");
        fs::create_dir_all(&ssh_dir).expect("ssh dir");
        let known_hosts = ssh_dir.join("known_hosts");
        fs::write(&known_hosts, "").expect("known_hosts");
        let win_sha = "d".repeat(64);
        fs::write(
            pkg.join("config/agent-artifacts.json"),
            json!({"artifacts": [{
                "target": "x86_64-pc-windows-msvc",
                "version": "0.1.0",
                "sha256": win_sha,
                "file": "dist/agent/x86_64-pc-windows-msvc/aac-agent.exe"
            }]})
            .to_string(),
        )
        .expect("agent artifacts");

        let ssh_log = work_root.join("claude-calls.jsonl");
        let state_file = work_root.join("claude-state.json");
        let binding = "a".repeat(64);
        let source_binding = "b".repeat(64);
        fs::write(&state_file, profiles_state.to_string()).expect("state file");

        let fake_ssh =
            build_claude_fake_ssh(&ssh_log, &state_file, &win_sha, &binding, &source_binding);
        let profiles: Vec<Value> = profile_names
            .iter()
            .map(|name| {
                json!({
                    "id": name,
                    "email": format!("{name}@example.invalid"),
                    "windows": {
                        "launcherName": format!("Claude ({name})"),
                        "profilePath": format!("C:\\Users\\fixture\\AppData\\Roaming\\Claude-{name}"),
                        "sshHost": "fixture-win"
                    }
                })
            })
            .collect();
        let pkg_str = pkg.to_string_lossy().into_owned();
        let kh_str = known_hosts.to_string_lossy().into_owned();
        let srv = ResetServer::start_with_env(
            None,
            &[
                ("AAC_DASHBOARD_COMPUTER", "none"),
                ("AAC_AGENT_PACKAGE_ROOT", &pkg_str),
                ("AAC_AGENT_KNOWN_HOSTS_FILE", &kh_str),
            ],
            |ccs| {
                let bin_dir = ccs
                    .parent()
                    .expect("ccs parent")
                    .parent()
                    .expect("home parent")
                    .join("bin");
                aac_test_support::write_executable(bin_dir.join("ssh"), &fake_ssh, 0o755)
                    .expect("fake ssh");
                write_private(
                    &ccs.join("claude-desktop-profiles.json"),
                    &json!({"version": 1, "profiles": profiles}).to_string(),
                );
            },
        )
        .await;
        Self {
            _work: work,
            srv,
            ssh_log,
            state_file,
        }
    }

    fn events(&self, profile: &str) -> Vec<Value> {
        fs::read_to_string(&self.ssh_log)
            .unwrap_or_default()
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| serde_json::from_str::<Value>(line).expect("log json"))
            .filter(|entry| entry["profile"] == profile)
            .collect()
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn claude_reset_second_tab_gets_do_not_add_provider_reads_or_supersede_claim() {
    let harness = ClaudeFixtureHarness::start(
        json!({
            "profiles": {
                "twotab": {
                    "accountId": "77777777-7777-7777-7777-777777777777",
                    "orgId": "88888888-8888-8888-8888-888888888888",
                    "spent": false,
                    "maxUsageReads": 5,
                    "claimMode": "ok"
                }
            }
        }),
        &["twotab"],
    )
    .await;
    let srv = &harness.srv;
    let url = format!("{}/api/accounts/claude:twotab/reset-claims", srv.base);

    let inv = read_json(
        srv.client
            .get(&url)
            .header(header::COOKIE, &srv.cookie_a)
            .send()
            .await
            .expect("tab A inventory"),
    )
    .await;
    assert_eq!(inv["status"], "ok", "{inv}");
    let grant_key = inv["grants"][0]["grantKey"]
        .as_str()
        .expect("grantKey")
        .to_owned();

    let prep_resp = srv
        .client
        .post(format!("{url}/prepare"))
        .header(header::COOKIE, &srv.cookie_a)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"grantKey": grant_key}))
        .send()
        .await
        .expect("tab A prepare");
    assert_eq!(prep_resp.status(), StatusCode::OK);
    let prep = read_json(prep_resp).await;
    let token = prep["confirmationToken"]
        .as_str()
        .expect("confirmationToken")
        .to_owned();
    let confirmation_key = prep["confirmationKey"]
        .as_str()
        .expect("confirmationKey")
        .to_owned();

    for hint_header in [true, false, true] {
        let mut req = srv.client.get(&url).header(header::COOKIE, &srv.cookie_b);
        if hint_header {
            req = req.header("x-aac-reset-hint", "1");
        }
        let tab_b_resp = req.send().await.expect("tab B GET");
        assert_eq!(tab_b_resp.status(), StatusCode::OK);
        let tab_b = read_json(tab_b_resp).await;
        assert_eq!(tab_b["status"], "ok", "{tab_b}");
        assert_eq!(
            tab_b["evidence"]["claimTokens"]["tokenKeys"],
            json!([confirmation_key]),
            "tab B GET must observe tab A's outstanding confirmation token: {tab_b}"
        );
    }

    let claim_resp = srv
        .client
        .post(&url)
        .header(header::COOKIE, &srv.cookie_a)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"grantKey": grant_key, "confirmationToken": token}))
        .send()
        .await
        .expect("tab A claim");
    assert_eq!(claim_resp.status(), StatusCode::OK);
    let claim = read_json(claim_resp).await;
    assert_eq!(claim["outcome"], "claimed", "{claim}");
    assert_eq!(claim["verification"], "confirmed", "{claim}");
    assert_eq!(claim["pending"], false, "{claim}");

    let events = harness.events("twotab");
    let post_index = events
        .iter()
        .position(|entry| entry["kind"] == "reset_post")
        .expect("reset_post recorded");
    let usage_reads_before_post = events[..post_index]
        .iter()
        .filter(|entry| entry["kind"] == "usage_read")
        .count();
    let total_usage_reads = events
        .iter()
        .filter(|entry| entry["kind"] == "usage_read")
        .count();
    assert!(
        usage_reads_before_post <= 2,
        "interleaved second-tab GETs must keep provider usage reads before POST <= 2, got {usage_reads_before_post}: {events:?}"
    );
    assert!(
        total_usage_reads <= 3,
        "expected at most 3 usage reads through verification, got {total_usage_reads}: {events:?}"
    );

    let post_claim_hint_resp = srv
        .client
        .get(&url)
        .header(header::COOKIE, &srv.cookie_b)
        .header("x-aac-reset-hint", "1")
        .send()
        .await
        .expect("post-claim hint GET");
    assert_eq!(post_claim_hint_resp.status(), StatusCode::OK);
    let post_claim_hint = read_json(post_claim_hint_resp).await;
    assert_eq!(post_claim_hint["status"], "ledger", "{post_claim_hint}");
    assert_eq!(
        post_claim_hint["evidence"]["latestAttempt"]["outcome"], "claimed",
        "{post_claim_hint}"
    );
    assert!(
        post_claim_hint["history"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty()),
        "ledger hint must carry claim history: {post_claim_hint}"
    );
    let reads_after_hint = harness
        .events("twotab")
        .iter()
        .filter(|entry| entry["kind"] == "usage_read")
        .count();
    assert_eq!(
        reads_after_hint, total_usage_reads,
        "post-claim ledger hint GET must add zero provider reads"
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn claude_reset_confirm_27s_after_details_stays_within_two_usage_reads() {
    let harness = ClaudeFixtureHarness::start(
        json!({
            "profiles": {
                "slowconfirm": {
                    "accountId": "99999999-9999-9999-9999-999999999999",
                    "orgId": "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa",
                    "spent": false,
                    "maxUsageReads": 5,
                    "observedAgeMs": 27000,
                    "claimMode": "ok"
                }
            }
        }),
        &["slowconfirm"],
    )
    .await;
    let srv = &harness.srv;
    let url = format!("{}/api/accounts/claude:slowconfirm/reset-claims", srv.base);

    let inv = read_json(
        srv.client
            .get(&url)
            .header(header::COOKIE, &srv.cookie_a)
            .send()
            .await
            .expect("inventory"),
    )
    .await;
    assert_eq!(inv["status"], "ok", "{inv}");
    let grant_key = inv["grants"][0]["grantKey"]
        .as_str()
        .expect("grantKey")
        .to_owned();

    let prep_resp = srv
        .client
        .post(format!("{url}/prepare"))
        .header(header::COOKIE, &srv.cookie_a)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"grantKey": grant_key}))
        .send()
        .await
        .expect("prepare");
    assert_eq!(prep_resp.status(), StatusCode::OK);
    let prep = read_json(prep_resp).await;
    let token = prep["confirmationToken"]
        .as_str()
        .expect("confirmationToken")
        .to_owned();

    let claim_resp = srv
        .client
        .post(&url)
        .header(header::COOKIE, &srv.cookie_a)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"grantKey": grant_key, "confirmationToken": token}))
        .send()
        .await
        .expect("claim");
    assert_eq!(claim_resp.status(), StatusCode::OK);
    let claim = read_json(claim_resp).await;
    assert_eq!(claim["outcome"], "claimed", "{claim}");
    assert_eq!(claim["verification"], "confirmed", "{claim}");

    let events = harness.events("slowconfirm");
    let post_index = events
        .iter()
        .position(|entry| entry["kind"] == "reset_post")
        .expect("reset_post recorded");
    let usage_reads_before_post = events[..post_index]
        .iter()
        .filter(|entry| entry["kind"] == "usage_read")
        .count();
    assert!(
        usage_reads_before_post <= 2,
        "confirm 27s after Details must make at most 2 provider reads before POST, got {usage_reads_before_post}: {events:?}"
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn claude_reset_refused_prepare_that_rebinds_alias_broadcasts_ws_hint() {
    let harness = ClaudeFixtureHarness::start(
        json!({
            "profiles": {
                "rebind": {
                    "accountId": "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb",
                    "orgId": "cccccccc-cccc-cccc-cccc-cccccccccccc",
                    "spent": false,
                    "maxUsageReads": 5,
                    "observedAgeMs": 29200,
                    "claimMode": "ok"
                }
            }
        }),
        &["rebind"],
    )
    .await;
    let srv = &harness.srv;
    let url = format!("{}/api/accounts/claude:rebind/reset-claims", srv.base);

    let ws_url = format!("{}/ws", srv.base.replace("http://", "ws://"));
    let mut ws_req = ws_url.into_client_request().expect("ws request");
    ws_req
        .headers_mut()
        .insert(header::ORIGIN, srv.origin.parse().expect("origin header"));
    ws_req
        .headers_mut()
        .insert(header::COOKIE, srv.cookie_a.parse().expect("cookie header"));
    let (mut ws, _) = tokio::time::timeout(Duration::from_secs(30), connect_async(ws_req))
        .await
        .expect("ws connect timed out")
        .expect("ws connect");

    let inv = read_json(
        srv.client
            .get(&url)
            .header(header::COOKIE, &srv.cookie_a)
            .send()
            .await
            .expect("inventory"),
    )
    .await;
    assert_eq!(inv["status"], "ok", "{inv}");
    let grant_key = inv["grants"][0]["grantKey"]
        .as_str()
        .expect("grantKey")
        .to_owned();

    fs::write(
        &harness.state_file,
        json!({
            "profiles": {
                "rebind": {
                    "accountId": "dddddddd-dddd-dddd-dddd-dddddddddddd",
                    "orgId": "eeeeeeee-eeee-eeee-eeee-eeeeeeeeeeee",
                    "spent": false,
                    "maxUsageReads": 5,
                    "observedAgeMs": 0,
                    "claimMode": "ok"
                }
            }
        })
        .to_string(),
    )
    .expect("switch account state");

    let prep_resp = srv
        .client
        .post(format!("{url}/prepare"))
        .header(header::COOKIE, &srv.cookie_a)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"grantKey": grant_key}))
        .send()
        .await
        .expect("rebound prepare");
    assert_eq!(prep_resp.status(), StatusCode::CONFLICT);
    let prep_body = read_json(prep_resp).await;
    assert_eq!(prep_body["reason"], "identity-changed", "{prep_body}");

    let frame = tokio::time::timeout(Duration::from_secs(30), ws.next())
        .await
        .expect("refused prepare that rebound alias must broadcast reset-claims-changed")
        .expect("ws stream open")
        .expect("ws frame ok");
    let msg: Value = match frame {
        Message::Text(text) => serde_json::from_str(&text).expect("ws json"),
        other => panic!("unexpected ws frame: {other:?}"),
    };
    assert_eq!(msg["type"], "reset-claims-changed");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn claude_reset_get_after_unconfirmed_claim_with_capture_down_never_reuses_spent_grant() {
    let harness = ClaudeFixtureHarness::start(
        json!({
            "profiles": {
                "capturedown": {
                    "accountId": "11111111-2222-3333-4444-555555555555",
                    "orgId": "66666666-7777-8888-9999-aaaaaaaaaaaa",
                    "spent": false,
                    "maxUsageReads": 5,
                    "captureExitAfterSpent": 255,
                    "claimMode": "ok"
                }
            }
        }),
        &["capturedown"],
    )
    .await;
    let srv = &harness.srv;
    let url = format!("{}/api/accounts/claude:capturedown/reset-claims", srv.base);

    let inv = read_json(
        srv.client
            .get(&url)
            .header(header::COOKIE, &srv.cookie_a)
            .send()
            .await
            .expect("initial inventory"),
    )
    .await;
    assert_eq!(inv["status"], "ok", "{inv}");
    assert_eq!(inv["grants"][0]["resetsLeft"], 1, "{inv}");
    assert_eq!(inv["grants"][0]["claimable"], true, "{inv}");
    let grant_key = inv["grants"][0]["grantKey"]
        .as_str()
        .expect("grantKey")
        .to_owned();

    let prep_resp = srv
        .client
        .post(format!("{url}/prepare"))
        .header(header::COOKIE, &srv.cookie_a)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"grantKey": grant_key}))
        .send()
        .await
        .expect("prepare");
    assert_eq!(prep_resp.status(), StatusCode::OK);
    let prep = read_json(prep_resp).await;
    let token = prep["confirmationToken"]
        .as_str()
        .expect("confirmationToken")
        .to_owned();

    let claim_resp = srv
        .client
        .post(&url)
        .header(header::COOKIE, &srv.cookie_a)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"grantKey": grant_key, "confirmationToken": token}))
        .send()
        .await
        .expect("claim");
    assert_eq!(claim_resp.status(), StatusCode::OK);
    let claim = read_json(claim_resp).await;
    assert_eq!(claim["outcome"], "claimed-unconfirmed", "{claim}");
    assert_eq!(claim["pending"], true, "{claim}");
    assert_eq!(claim["providerSuccess"], true, "{claim}");
    let attempt_key = claim["attemptKey"].as_str().expect("attemptKey").to_owned();

    let plain_get = read_json(
        srv.client
            .get(&url)
            .header(header::COOKIE, &srv.cookie_a)
            .send()
            .await
            .expect("plain GET after capture-down unconfirmed claim"),
    )
    .await;
    assert_eq!(
        plain_get["status"], "unavailable",
        "plain GET after sent unconfirmed claim with capture down must not reuse spent pre-claim grant: {plain_get}"
    );
    assert_eq!(plain_get["grants"], json!([]), "{plain_get}");
    assert_eq!(plain_get["pendingAttempt"], attempt_key, "{plain_get}");

    let events_before_hint = harness.events("capturedown").len();
    let hint_get = read_json(
        srv.client
            .get(&url)
            .header(header::COOKIE, &srv.cookie_b)
            .header("x-aac-reset-hint", "1")
            .send()
            .await
            .expect("hint GET after capture-down unconfirmed claim"),
    )
    .await;
    assert_eq!(
        hint_get["status"], "ledger",
        "hint GET after sent unconfirmed claim must answer ledger instead of spent pre-claim ok grants: {hint_get}"
    );
    assert_eq!(hint_get["grants"], json!([]), "{hint_get}");
    assert_eq!(hint_get["pendingAttempt"], attempt_key, "{hint_get}");
    assert_eq!(
        harness.events("capturedown").len(),
        events_before_hint,
        "hint GET must add zero capture or provider calls"
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn claude_reset_get_after_unconfirmed_claim_with_rate_limited_verify_stays_unavailable() {
    let harness = ClaudeFixtureHarness::start(
        json!({
            "profiles": {
                "verifyrl": {
                    "accountId": "22222222-3333-4444-5555-666666666666",
                    "orgId": "77777777-8888-9999-aaaa-bbbbbbbbbbbb",
                    "spent": false,
                    "maxUsageReads": 5,
                    "readModeAfterSpent": "rate-limited",
                    "claimMode": "ok"
                }
            }
        }),
        &["verifyrl"],
    )
    .await;
    let srv = &harness.srv;
    let url = format!("{}/api/accounts/claude:verifyrl/reset-claims", srv.base);

    let inv = read_json(
        srv.client
            .get(&url)
            .header(header::COOKIE, &srv.cookie_a)
            .send()
            .await
            .expect("initial inventory"),
    )
    .await;
    assert_eq!(inv["status"], "ok", "{inv}");
    let grant_key = inv["grants"][0]["grantKey"]
        .as_str()
        .expect("grantKey")
        .to_owned();

    let prep_resp = srv
        .client
        .post(format!("{url}/prepare"))
        .header(header::COOKIE, &srv.cookie_a)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"grantKey": grant_key}))
        .send()
        .await
        .expect("prepare");
    assert_eq!(prep_resp.status(), StatusCode::OK);
    let prep = read_json(prep_resp).await;
    let token = prep["confirmationToken"]
        .as_str()
        .expect("confirmationToken")
        .to_owned();

    let claim_resp = srv
        .client
        .post(&url)
        .header(header::COOKIE, &srv.cookie_a)
        .header(header::ORIGIN, &srv.origin)
        .json(&json!({"grantKey": grant_key, "confirmationToken": token}))
        .send()
        .await
        .expect("claim");
    assert_eq!(claim_resp.status(), StatusCode::OK);
    let claim = read_json(claim_resp).await;
    assert_eq!(claim["outcome"], "claimed-unconfirmed", "{claim}");
    assert_eq!(claim["pending"], true, "{claim}");
    assert_eq!(claim["providerSuccess"], true, "{claim}");
    let attempt_key = claim["attemptKey"].as_str().expect("attemptKey").to_owned();

    let plain_get = read_json(
        srv.client
            .get(&url)
            .header(header::COOKIE, &srv.cookie_a)
            .send()
            .await
            .expect("plain GET after rate-limited verification"),
    )
    .await;
    assert_eq!(plain_get["status"], "unavailable", "{plain_get}");
    assert_eq!(plain_get["reason"], "rate-limited", "{plain_get}");
    assert_eq!(plain_get["grants"], json!([]), "{plain_get}");
    assert_eq!(plain_get["pendingAttempt"], attempt_key, "{plain_get}");

    let events_before_hint = harness.events("verifyrl").len();
    let hint_get = read_json(
        srv.client
            .get(&url)
            .header(header::COOKIE, &srv.cookie_b)
            .header("x-aac-reset-hint", "1")
            .send()
            .await
            .expect("hint GET after rate-limited verification"),
    )
    .await;
    assert_eq!(hint_get["status"], "ledger", "{hint_get}");
    assert_eq!(hint_get["grants"], json!([]), "{hint_get}");
    assert_eq!(hint_get["pendingAttempt"], attempt_key, "{hint_get}");
    assert_eq!(
        harness.events("verifyrl").len(),
        events_before_hint,
        "hint GET must add zero provider reads"
    );
}
