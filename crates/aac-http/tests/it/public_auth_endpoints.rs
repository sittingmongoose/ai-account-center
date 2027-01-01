//! Native Rust HTTP tests for public authentication, sessions, origin checks,
//! paired devices, password changes, session lifetime, rate limits, trusted networks,
//! LAN HTTPS proxies, open-mode guards, native TLS, and audit-log redaction.
//!
//! Ported from the retired TypeScript auth/session/origin/network/proxy suites so
//! every invariant stays verified directly against `aac_http::public_auth` and the
//! shipped `aac-http --public` listener after `src/` is deleted.
#![cfg(unix)]
#![allow(clippy::unwrap_used)]

use aac_http::public_auth::{DashboardAuth, DashboardEvent, HubCache, PublicPeer};
use axum::{
    Router,
    extract::Request,
    http::HeaderName,
    middleware::{self, Next},
    response::Response,
    routing::{any, get},
};
use futures_util::StreamExt;
use hmac::{Hmac, KeyInit, Mac};
use reqwest::{Client, Method, StatusCode, header};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener as StdTcpListener},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::TcpStream,
    process::{Child, Command},
    task::JoinHandle,
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

const PASSWORD: &str = "fixture-dashboard-password-1";
const USERNAME: &str = "fixture-admin";
const PEER_HEADER: &str = "x-aac-test-peer";
const TLS_HEADER: &str = "x-aac-test-tls";

trait JsonBody {
    fn json(self, value: &Value) -> Self;
}

impl JsonBody for reqwest::RequestBuilder {
    fn json(self, value: &Value) -> Self {
        self.header(header::CONTENT_TYPE, "application/json")
            .body(value.to_string())
    }
}

fn hex_lower(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn sha256_hex(input: &str) -> String {
    hex_lower(&Sha256::digest(input.as_bytes()))
}

fn hmac_sha256_hex(secret: &str, nonce: &str) -> String {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(secret.as_bytes()).unwrap();
    mac.update(nonce.as_bytes());
    hex_lower(&mac.finalize().into_bytes())
}

fn write_private(path: &Path, text: &str) {
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent).unwrap();
    let whole = tempfile::NamedTempFile::new_in(parent).unwrap();
    fs::write(whole.path(), text).unwrap();
    whole.persist(path).unwrap();
}

fn write_config(root: &Path, doc: &Value) {
    let yaml = serde_yaml::to_string(doc).unwrap();
    write_private(&root.join("config.yaml"), &yaml);
}

fn configured_auth_doc(extra: Option<Value>) -> Value {
    let hash = bcrypt::hash(PASSWORD, 4).unwrap();
    let mut doc = json!({
        "version": 2,
        "dashboard_auth": {
            "enabled": true,
            "username": USERNAME,
            "password_hash": hash,
        }
    });
    if let Some(Value::Object(map)) = extra {
        for (k, v) in map {
            doc[k] = v;
        }
    }
    doc
}

async fn inject_test_peer(mut req: Request, next: Next) -> Response {
    let peer_hdr = req
        .headers_mut()
        .remove(HeaderName::from_static(PEER_HEADER))
        .and_then(|v| v.to_str().ok().map(str::to_owned));
    let tls_hdr = req
        .headers_mut()
        .remove(HeaderName::from_static(TLS_HEADER))
        .and_then(|v| v.to_str().ok().map(str::to_owned));
    if let Some(raw_ip) = peer_hdr {
        let ip: IpAddr = raw_ip.parse().expect("valid test peer ip");
        let tls = tls_hdr.as_deref() == Some("1");
        req.extensions_mut().insert(PublicPeer {
            address: SocketAddr::new(ip, 54321),
            tls,
        });
    }
    next.run(req).await
}

struct InProcessServer {
    _dir: Option<tempfile::TempDir>,
    root: PathBuf,
    auth: DashboardAuth,
    addr: SocketAddr,
    handle: JoinHandle<()>,
    downstream_hits: Arc<AtomicUsize>,
    client: Client,
}

impl Drop for InProcessServer {
    fn drop(&mut self) {
        self.handle.abort();
        self.auth.flush();
    }
}

impl InProcessServer {
    async fn start_with_doc(doc: Value) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
        write_config(&root, &doc);
        Self::open_at(Some(dir), root).await
    }

    async fn reopen(root: PathBuf) -> Self {
        Self::open_at(None, root).await
    }

    async fn open_at(dir: Option<tempfile::TempDir>, root: PathBuf) -> Self {
        let auth = DashboardAuth::open(root.clone()).expect("open DashboardAuth");
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_for_route = Arc::clone(&hits);
        let downstream = Router::new()
            .route(
                "/api/health",
                get(|| async {
                    (
                        axum::http::StatusCode::OK,
                        [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
                        r#"{"status":"ok"}"#,
                    )
                }),
            )
            .route(
                "/api/accounts/dashboard",
                any({
                    let h = Arc::clone(&hits_for_route);
                    move || {
                        let h = Arc::clone(&h);
                        async move {
                            h.fetch_add(1, Ordering::SeqCst);
                            (
                                axum::http::StatusCode::OK,
                                [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
                                r#"{"accounts":[]}"#,
                            )
                        }
                    }
                }),
            )
            .route(
                "/api/accounts/codex-candidates",
                any({
                    let h = Arc::clone(&hits_for_route);
                    move || {
                        let h = Arc::clone(&h);
                        async move {
                            h.fetch_add(1, Ordering::SeqCst);
                            (
                                axum::http::StatusCode::OK,
                                [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
                                r#"{"step3":false,"host":null,"candidates":[]}"#,
                            )
                        }
                    }
                }),
            )
            .route(
                "/api/accounts/settings",
                any({
                    let h = Arc::clone(&hits_for_route);
                    move || {
                        let h = Arc::clone(&h);
                        async move {
                            h.fetch_add(1, Ordering::SeqCst);
                            (
                                axum::http::StatusCode::OK,
                                [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
                                r#"{"refreshIntervalSeconds":60}"#,
                            )
                        }
                    }
                }),
            )
            .route(
                "/api/claude/desktop-profiles",
                get(|| async {
                    (
                        axum::http::StatusCode::OK,
                        [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
                        r#"{"profiles":[]}"#,
                    )
                }),
            )
            .route(
                "/api/antigravity/profiles",
                get(|| async {
                    (
                        axum::http::StatusCode::OK,
                        [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
                        r#"{"profiles":[]}"#,
                    )
                }),
            )
            .route(
                "/api/store/status",
                get(|| async {
                    (
                        axum::http::StatusCode::OK,
                        [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
                        r#"{"enabled":true}"#,
                    )
                }),
            )
            .route(
                "/api/usage/history",
                get(|| async {
                    (
                        axum::http::StatusCode::OK,
                        [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
                        r#"{"points":[]}"#,
                    )
                }),
            )
            .route(
                "/api/accounts/codex:fixture/reset-claims",
                any(|| async {
                    (
                        axum::http::StatusCode::OK,
                        [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
                        r#"{"status":"ok"}"#,
                    )
                }),
            );
        let router = auth
            .protect(auth.mount_edges(downstream, HubCache::default(), None))
            .layer(middleware::from_fn(inject_test_peer));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            axum::serve(
                listener,
                router.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .unwrap();
        });
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();
        Self {
            _dir: dir,
            root,
            auth,
            addr,
            handle,
            downstream_hits: hits,
            client,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    fn origin(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn alias_origin(&self) -> String {
        format!("http://localhost:{}", self.addr.port())
    }

    fn req(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        self.client.request(method, self.url(path))
    }

    async fn login(&self, username: &str, password: &str, remember_me: Option<bool>) -> String {
        let mut body = json!({ "username": username, "password": password });
        if let Some(rem) = remember_me {
            body["rememberMe"] = json!(rem);
        }
        let resp = self
            .req(Method::POST, "/api/auth/login")
            .header(header::ORIGIN, self.origin())
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "login must succeed");
        extract_cookie(&resp).expect("login sets connect.sid")
    }

    async fn stop_and_keep_root(mut self) -> (Option<tempfile::TempDir>, PathBuf) {
        self.handle.abort();
        let _ = (&mut self.handle).await;
        self.auth.flush();
        let dir = self._dir.take();
        let root = self.root.clone();
        (dir, root)
    }
}

fn extract_cookie(resp: &reqwest::Response) -> Option<String> {
    resp.headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(';').next().unwrap_or(s).to_owned())
}

fn full_set_cookie(resp: &reqwest::Response) -> Option<String> {
    resp.headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
}

async fn read_json(resp: reqwest::Response) -> Value {
    let bytes = resp.bytes().await.unwrap();
    serde_json::from_slice(&bytes)
        .unwrap_or_else(|e| panic!("invalid json ({e}): {}", String::from_utf8_lossy(&bytes)))
}

struct SpawnedPublic {
    _dir: tempfile::TempDir,
    root: PathBuf,
    child: Child,
    base: String,
    tls_addr: Option<String>,
    stderr: Arc<std::sync::Mutex<String>>,
}

impl Drop for SpawnedPublic {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

impl SpawnedPublic {
    async fn start(doc: Option<Value>, extra_env: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
        if let Some(doc) = doc {
            write_config(&root, &doc);
        }
        Self::start_in(dir, root, extra_env).await
    }

    async fn start_in(dir: tempfile::TempDir, root: PathBuf, extra_env: &[(&str, &str)]) -> Self {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_aac-http"));
        cmd.arg("--public")
            .env_clear()
            .env("HOME", &root)
            .env("CCS_HOME", &root)
            .env("CCS_DIR", &root)
            .env("AAC_RUST_PUBLIC_LISTEN", "127.0.0.1:0")
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().expect("spawn aac-http --public");
        let stdout = child.stdout.take().unwrap();
        let stderr_pipe = child.stderr.take().unwrap();
        let stderr = Arc::new(std::sync::Mutex::new(String::new()));
        let stderr_sink = Arc::clone(&stderr);
        tokio::spawn(async move {
            let mut reader = BufReader::new(stderr_pipe).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                if let Ok(mut buf) = stderr_sink.lock() {
                    buf.push_str(&line);
                    buf.push('\n');
                }
            }
        });
        let mut lines = BufReader::new(stdout).lines();
        let mut tls_addr = None;
        let base = tokio::time::timeout(Duration::from_secs(12), async {
            while let Ok(Some(line)) = lines.next_line().await {
                if let Some(addr) = line.strip_prefix("aac-http public TLS listening on ") {
                    tls_addr = Some(addr.trim().to_owned());
                } else if let Some(addr) = line.strip_prefix("aac-http public listening on ") {
                    return format!("http://{}", addr.trim());
                }
            }
            panic!("aac-http exited before printing listen address");
        })
        .await
        .expect("aac-http listen timeout");
        Self {
            _dir: dir,
            root,
            child,
            base,
            tls_addr,
            stderr,
        }
    }
}

#[tokio::test]
async fn auth_open_mode_localhost_remote_write_and_bar_guards() {
    let srv = InProcessServer::start_with_doc(json!({
        "version": 2,
        "dashboard_auth": { "enabled": false }
    }))
    .await;

    let check_local = read_json(
        srv.req(Method::GET, "/api/auth/check")
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(check_local["authRequired"], false);
    assert_eq!(check_local["authEnabled"], false);
    assert_eq!(check_local["isLocalAccess"], true);
    assert_eq!(check_local["accessMode"], "open");
    assert_eq!(check_local["wsAllowed"], true);

    let check_lan = read_json(
        srv.req(Method::GET, "/api/auth/check")
            .header(PEER_HEADER, "192.168.1.50")
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(check_lan["authRequired"], false);
    assert_eq!(check_lan["isLocalAccess"], false);
    assert_eq!(check_lan["wsAllowed"], false);

    for path in ["/api/auth/session", "/api/auth/network"] {
        let resp = srv.req(Method::GET, path).send().await.unwrap();
        assert_eq!(resp.status(), StatusCode::CONFLICT, "{path}");
        assert_eq!(read_json(resp).await["code"], "auth_not_configured");
    }

    let lan_get = srv
        .req(Method::GET, "/api/accounts/dashboard")
        .header(PEER_HEADER, "192.168.1.50")
        .send()
        .await
        .unwrap();
    assert_eq!(lan_get.status(), StatusCode::OK);

    let hits_before = srv.downstream_hits.load(Ordering::SeqCst);
    for method in [Method::POST, Method::PUT, Method::PATCH, Method::DELETE] {
        let resp = srv
            .req(method.clone(), "/api/accounts/settings")
            .header(PEER_HEADER, "192.168.1.50")
            .header(header::ORIGIN, srv.origin())
            .json(&json!({"refreshIntervalSeconds": 120}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN, "remote {method}");
    }
    let foreign_host = srv
        .req(Method::PUT, "/api/accounts/settings")
        .header(header::HOST, "192.168.1.50:3000")
        .header(header::ORIGIN, "http://192.168.1.50:3000")
        .json(&json!({"refreshIntervalSeconds": 120}))
        .send()
        .await
        .unwrap();
    assert_eq!(foreign_host.status(), StatusCode::FORBIDDEN);
    let cross_origin = srv
        .req(Method::PUT, "/api/accounts/settings")
        .header(header::ORIGIN, "http://evil.example")
        .json(&json!({"refreshIntervalSeconds": 120}))
        .send()
        .await
        .unwrap();
    assert_eq!(cross_origin.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        srv.downstream_hits.load(Ordering::SeqCst),
        hits_before,
        "blocked writes must not reach downstream handlers"
    );

    let bar_remote = srv
        .req(Method::GET, "/api/bar/auth")
        .header(PEER_HEADER, "192.168.1.50")
        .header("x-ccs-bar-nonce", "abcdef0123456789")
        .send()
        .await
        .unwrap();
    assert_eq!(bar_remote.status(), StatusCode::FORBIDDEN);
    assert!(bar_remote.headers().get("x-ccs-bar-token").is_none());
    assert!(
        !srv.root.join("bar/.auth-token").exists(),
        "refused remote bar probe must not mint proof file"
    );

    let bar_bad_origin = srv
        .req(Method::GET, "/api/bar/auth")
        .header(header::ORIGIN, "http://evil.example")
        .header("x-ccs-bar-nonce", "abcdef0123456789")
        .send()
        .await
        .unwrap();
    assert_eq!(bar_bad_origin.status(), StatusCode::FORBIDDEN);
    assert!(!srv.root.join("bar/.auth-token").exists());

    let bar_plain = srv.req(Method::GET, "/api/bar/auth").send().await.unwrap();
    assert_eq!(bar_plain.status(), StatusCode::OK);
    assert!(bar_plain.headers().get("x-ccs-bar-token").is_none());
    assert_eq!(read_json(bar_plain).await, json!({"status": "ok"}));

    let bar_short = srv
        .req(Method::GET, "/api/bar/auth")
        .header("x-ccs-bar-nonce", "abcd")
        .send()
        .await
        .unwrap();
    assert_eq!(bar_short.status(), StatusCode::OK);
    assert!(bar_short.headers().get("x-ccs-bar-token").is_none());

    let nonce = "abcdef0123456789deadbeef";
    let bar_proof = srv
        .req(Method::GET, "/api/bar/auth")
        .header("x-ccs-bar-nonce", nonce)
        .send()
        .await
        .unwrap();
    assert_eq!(bar_proof.status(), StatusCode::OK);
    let proof = bar_proof
        .headers()
        .get("x-ccs-bar-token")
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let file_token = fs::read_to_string(srv.root.join("bar/.auth-token"))
        .unwrap()
        .trim()
        .to_owned();
    assert_ne!(proof, file_token, "proof must not expose raw file token");
    assert_eq!(proof, hmac_sha256_hex(&file_token, nonce));
}

#[tokio::test]
async fn auth_first_run_setup_loopback_lan_and_env_managed() {
    let srv_lan = InProcessServer::start_with_doc(json!({
        "version": 2,
        "dashboard_auth": { "enabled": true }
    }))
    .await;
    let setup_file = srv_lan.root.join("auth/setup-code");
    let setup_code = fs::read_to_string(&setup_file).unwrap().trim().to_owned();
    assert_eq!(
        fs::metadata(&setup_file).unwrap().permissions().mode() & 0o777,
        0o600
    );

    let check = read_json(
        srv_lan
            .req(Method::GET, "/api/auth/check")
            .header(PEER_HEADER, "192.168.1.50")
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(check["accessMode"], "setup");
    assert_eq!(check["authConfigured"], false);
    assert_eq!(check["setupCodeRequired"], true);
    assert_eq!(check["secureTransport"], false);

    let setup_get = read_json(
        srv_lan
            .req(Method::GET, "/api/auth/setup")
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(setup_get["configured"], false);
    assert_eq!(setup_get["sessionLifetimeDays"], 7);
    assert_eq!(setup_get["sessionTimeoutHours"], 168);
    assert_eq!(setup_get["setupCodeRequired"], false);

    let bad_user = srv_lan
        .req(Method::POST, "/api/auth/setup")
        .header(header::ORIGIN, srv_lan.origin())
        .json(&json!({"username": "!!", "password": PASSWORD}))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_user.status(), StatusCode::BAD_REQUEST);
    assert_eq!(read_json(bad_user).await["code"], "invalid_username");

    let weak_pw = srv_lan
        .req(Method::POST, "/api/auth/setup")
        .header(header::ORIGIN, srv_lan.origin())
        .json(&json!({"username": USERNAME, "password": "short"}))
        .send()
        .await
        .unwrap();
    assert_eq!(weak_pw.status(), StatusCode::BAD_REQUEST);
    assert_eq!(read_json(weak_pw).await["code"], "weak_password");

    let lan_plain = srv_lan
        .req(Method::POST, "/api/auth/setup")
        .header(PEER_HEADER, "192.168.1.50")
        .header(header::ORIGIN, srv_lan.origin())
        .json(&json!({"username": USERNAME, "password": PASSWORD, "setupCode": "WRONG-CODE"}))
        .send()
        .await
        .unwrap();
    assert_eq!(lan_plain.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        read_json(lan_plain).await["code"],
        "secure_transport_required"
    );

    let lan_no_code = srv_lan
        .req(Method::POST, "/api/auth/setup")
        .header(PEER_HEADER, "192.168.1.50")
        .header(TLS_HEADER, "1")
        .header(header::ORIGIN, srv_lan.origin())
        .json(&json!({"username": USERNAME, "password": PASSWORD}))
        .send()
        .await
        .unwrap();
    assert_eq!(lan_no_code.status(), StatusCode::FORBIDDEN);
    assert_eq!(read_json(lan_no_code).await["code"], "setup_code_required");

    let lan_wrong_code = srv_lan
        .req(Method::POST, "/api/auth/setup")
        .header(PEER_HEADER, "192.168.1.50")
        .header(TLS_HEADER, "1")
        .header(header::ORIGIN, srv_lan.origin())
        .json(&json!({"username": USERNAME, "password": PASSWORD, "setupCode": "2222-2222"}))
        .send()
        .await
        .unwrap();
    assert_eq!(lan_wrong_code.status(), StatusCode::FORBIDDEN);
    let wrong_body = read_json(lan_wrong_code).await;
    assert_eq!(wrong_body["code"], "setup_code_invalid");
    assert_eq!(wrong_body["triesLeft"], 4);

    let lan_ok = srv_lan
        .req(Method::POST, "/api/auth/setup")
        .header(PEER_HEADER, "192.168.1.50")
        .header(TLS_HEADER, "1")
        .header(header::ORIGIN, srv_lan.origin())
        .json(&json!({"username": USERNAME, "password": PASSWORD, "setupCode": setup_code}))
        .send()
        .await
        .unwrap();
    assert_eq!(lan_ok.status(), StatusCode::CREATED);
    let cookie = full_set_cookie(&lan_ok).unwrap();
    assert!(
        cookie.contains("HttpOnly")
            && cookie.contains("Secure")
            && cookie.contains("SameSite=Strict")
    );
    assert!(!setup_file.exists(), "setup-code file must be consumed");

    let second = srv_lan
        .req(Method::POST, "/api/auth/setup")
        .header(header::ORIGIN, srv_lan.origin())
        .json(&json!({"username": USERNAME, "password": PASSWORD}))
        .send()
        .await
        .unwrap();
    assert_eq!(second.status(), StatusCode::CONFLICT);
    assert_eq!(read_json(second).await["code"], "already_configured");

    let setupx = srv_lan
        .req(Method::GET, "/api/auth/setupx")
        .send()
        .await
        .unwrap();
    assert_eq!(setupx.status(), StatusCode::UNAUTHORIZED);

    let srv_local = InProcessServer::start_with_doc(json!({
        "version": 2,
        "dashboard_auth": { "enabled": true }
    }))
    .await;
    let local_ok = srv_local
        .req(Method::POST, "/api/auth/setup")
        .header(header::ORIGIN, srv_local.origin())
        .json(&json!({"username": USERNAME, "password": PASSWORD}))
        .send()
        .await
        .unwrap();
    assert_eq!(local_ok.status(), StatusCode::CREATED);
    let local_cookie = extract_cookie(&local_ok).unwrap();
    let sess = srv_local
        .req(Method::GET, "/api/auth/session")
        .header(header::COOKIE, &local_cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(sess.status(), StatusCode::OK);
    assert_eq!(read_json(sess).await["username"], USERNAME);

    let hash = bcrypt::hash(PASSWORD, 4).unwrap();
    let env_srv = SpawnedPublic::start(
        Some(json!({"version": 2})),
        &[
            ("CCS_DASHBOARD_AUTH_ENABLED", "true"),
            ("CCS_DASHBOARD_USERNAME", USERNAME),
            ("CCS_DASHBOARD_PASSWORD_HASH", &hash),
        ],
    )
    .await;
    let client = Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let env_setup = client
        .post(format!("{}/api/auth/setup", env_srv.base))
        .header(header::ORIGIN, &env_srv.base)
        .json(&json!({"username": USERNAME, "password": PASSWORD}))
        .send()
        .await
        .unwrap();
    assert_eq!(env_setup.status(), StatusCode::CONFLICT);
    assert_eq!(read_json(env_setup).await["code"], "managed_by_env");

    let env_login = client
        .post(format!("{}/api/auth/login", env_srv.base))
        .header(header::ORIGIN, &env_srv.base)
        .json(&json!({"username": USERNAME, "password": PASSWORD}))
        .send()
        .await
        .unwrap();
    assert_eq!(env_login.status(), StatusCode::OK);
    let env_cookie = extract_cookie(&env_login).unwrap();

    let env_sess = read_json(
        client
            .get(format!("{}/api/auth/session", env_srv.base))
            .header(header::COOKIE, &env_cookie)
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(env_sess["managedBy"], "env");

    let env_pw = client
        .post(format!("{}/api/auth/password", env_srv.base))
        .header(header::COOKIE, &env_cookie)
        .header(header::ORIGIN, &env_srv.base)
        .json(&json!({"currentPassword": PASSWORD, "newPassword": "another-valid-password"}))
        .send()
        .await
        .unwrap();
    assert_eq!(env_pw.status(), StatusCode::CONFLICT);
    assert_eq!(read_json(env_pw).await["code"], "managed_by_env");
    assert!(!env_srv.root.join("auth/setup-code").exists());
}

#[tokio::test]
async fn auth_login_logout_sessions_lifetime_and_restart_persistence() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;

    let empty_login = srv
        .req(Method::POST, "/api/auth/login")
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(empty_login.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        empty_login.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );

    let bad_rem = srv
        .req(Method::POST, "/api/auth/login")
        .json(&json!({"username": USERNAME, "password": PASSWORD, "rememberMe": "yes"}))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_rem.status(), StatusCode::BAD_REQUEST);

    let utf8_user = srv
        .req(Method::POST, "/api/auth/login")
        .json(&json!({"username": "fixture-adm\u{00e9}n", "password": PASSWORD}))
        .send()
        .await
        .unwrap();
    assert_eq!(utf8_user.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(read_json(utf8_user).await["code"], "invalid_credentials");

    let rem_on_resp = srv
        .req(Method::POST, "/api/auth/login")
        .json(&json!({"username": USERNAME, "password": PASSWORD}))
        .send()
        .await
        .unwrap();
    assert_eq!(rem_on_resp.status(), StatusCode::OK);
    let on_hdr = full_set_cookie(&rem_on_resp).unwrap();
    assert!(on_hdr.contains("HttpOnly") && on_hdr.contains("SameSite=Strict"));
    assert!(
        on_hdr.contains("Expires="),
        "rememberMe=true must set Expires"
    );
    let cookie_a = extract_cookie(&rem_on_resp).unwrap();

    let rem_off_resp = srv
        .req(Method::POST, "/api/auth/login")
        .json(&json!({"username": USERNAME, "password": PASSWORD, "rememberMe": false}))
        .send()
        .await
        .unwrap();
    assert_eq!(rem_off_resp.status(), StatusCode::OK);
    let off_hdr = full_set_cookie(&rem_off_resp).unwrap();
    assert!(off_hdr.contains("HttpOnly") && off_hdr.contains("SameSite=Strict"));
    assert!(
        !off_hdr.contains("Expires="),
        "rememberMe=false must issue a session cookie without Expires"
    );
    let cookie_b = extract_cookie(&rem_off_resp).unwrap();

    let sess_a = read_json(
        srv.req(Method::GET, "/api/auth/session")
            .header(header::COOKIE, &cookie_a)
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(sess_a["username"], USERNAME);
    assert_eq!(sess_a["sessionLifetimeDays"], 7);
    assert_eq!(sess_a["sessionTimeoutHours"], 168);
    assert_eq!(sess_a["otherBrowsers"], 1);
    assert_eq!(sess_a["managedBy"], "config");

    let sess_q = srv
        .req(Method::GET, "/api/auth/session?x=1")
        .header(header::COOKIE, &cookie_a)
        .send()
        .await
        .unwrap();
    assert_eq!(sess_q.status(), StatusCode::BAD_REQUEST);
    assert_eq!(read_json(sess_q).await["code"], "unexpected_query");

    let bad_days = srv
        .req(Method::PUT, "/api/auth/session-lifetime")
        .header(header::COOKIE, &cookie_a)
        .header(header::ORIGIN, srv.origin())
        .json(&json!({"days": 14}))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_days.status(), StatusCode::BAD_REQUEST);
    assert_eq!(read_json(bad_days).await["code"], "invalid_body");

    let no_origin = srv
        .req(Method::PUT, "/api/auth/session-lifetime")
        .header(header::COOKIE, &cookie_a)
        .json(&json!({"days": 30}))
        .send()
        .await
        .unwrap();
    assert_eq!(no_origin.status(), StatusCode::FORBIDDEN);
    assert_eq!(read_json(no_origin).await["code"], "origin_required");

    let alias_ok = srv
        .req(Method::PUT, "/api/auth/session-lifetime")
        .header(header::COOKIE, &cookie_a)
        .header(header::ORIGIN, srv.alias_origin())
        .json(&json!({"days": 30}))
        .send()
        .await
        .unwrap();
    assert_eq!(alias_ok.status(), StatusCode::OK);
    let lt = read_json(alias_ok).await;
    assert_eq!(lt["days"], 30);
    assert_eq!(lt["hours"], 720);
    assert_eq!(lt["options"], json!([1, 7, 30, 90, 365]));

    let pair = srv
        .req(Method::POST, "/api/auth/devices/pair")
        .json(&json!({
            "username": USERNAME,
            "password": PASSWORD,
            "deviceName": "Desk",
            "platform": "windows"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(pair.status(), StatusCode::CREATED);
    let device_token = read_json(pair).await["token"].as_str().unwrap().to_owned();

    let logout_a = srv
        .req(Method::POST, "/api/auth/logout")
        .header(header::COOKIE, &cookie_a)
        .send()
        .await
        .unwrap();
    assert_eq!(logout_a.status(), StatusCode::OK);
    assert_eq!(
        full_set_cookie(&logout_a).as_deref(),
        Some("connect.sid=; Path=/; Expires=Thu, 01 Jan 1970 00:00:00 GMT")
    );
    assert_eq!(
        srv.req(Method::GET, "/api/auth/session")
            .header(header::COOKIE, &cookie_a)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );

    let cookie_c = srv.login(USERNAME, PASSWORD, Some(true)).await;

    let (_keep_dir, root) = srv.stop_and_keep_root().await;
    let srv2 = InProcessServer::reopen(root.clone()).await;
    assert_eq!(
        srv2.req(Method::GET, "/api/auth/session")
            .header(header::COOKIE, &cookie_a)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let sess_c = read_json(
        srv2.req(Method::GET, "/api/auth/session")
            .header(header::COOKIE, &cookie_c)
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(sess_c["otherBrowsers"], 1);
    assert_eq!(sess_c["sessionLifetimeDays"], 30);

    let mut cfg: Value =
        serde_yaml::from_str(&fs::read_to_string(root.join("config.yaml")).unwrap()).unwrap();
    cfg["dashboard_auth"]["password_hash"] =
        json!(bcrypt::hash("outside-changed-password", 4).unwrap());
    write_config(&root, &cfg);

    let revoked_b = srv2
        .req(Method::GET, "/api/auth/session")
        .header(header::COOKIE, &cookie_b)
        .send()
        .await
        .unwrap();
    assert_eq!(revoked_b.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(read_json(revoked_b).await["code"], "session_revoked");

    let dev_still_ok = srv2
        .req(Method::GET, "/api/auth/devices/me")
        .header(header::AUTHORIZATION, format!("Bearer {device_token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(dev_still_ok.status(), StatusCode::OK);
}

#[tokio::test]
async fn auth_password_change_session_revocation_and_rate_limits() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(Some(json!({
        "dashboard_network": {
            "trust_local_network": false,
            "trusted_networks": ["10.0.0.0/8"]
        },
        "cliproxy": { "legacy_key": "preserved-verbatim" }
    }))))
    .await;

    let mut browser_a = srv.login(USERNAME, PASSWORD, Some(true)).await;
    let browser_b = srv.login(USERNAME, PASSWORD, Some(true)).await;

    let pair = srv
        .req(Method::POST, "/api/auth/devices/pair")
        .json(&json!({
            "username": USERNAME,
            "password": PASSWORD,
            "deviceName": "TrayMac",
            "platform": "mac"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(pair.status(), StatusCode::CREATED);
    let device_token = read_json(pair).await["token"].as_str().unwrap().to_owned();

    assert_eq!(
        srv.req(Method::POST, "/api/auth/password")
            .header(header::ORIGIN, srv.origin())
            .json(&json!({"currentPassword": PASSWORD, "newPassword": "new-password-1"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let dev_pw = srv
        .req(Method::POST, "/api/auth/password")
        .header(header::AUTHORIZATION, format!("Bearer {device_token}"))
        .header(header::ORIGIN, srv.origin())
        .json(&json!({"currentPassword": PASSWORD, "newPassword": "new-password-1"}))
        .send()
        .await
        .unwrap();
    assert_eq!(dev_pw.status(), StatusCode::FORBIDDEN);
    assert_eq!(read_json(dev_pw).await["code"], "device_scope");

    let text_pw = srv
        .req(Method::POST, "/api/auth/password")
        .header(header::COOKIE, &browser_a)
        .header(header::ORIGIN, srv.origin())
        .header(header::CONTENT_TYPE, "text/plain")
        .body("plain")
        .send()
        .await
        .unwrap();
    assert_eq!(text_pw.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(read_json(text_pw).await["code"], "json_required");

    let extra_key_pw = srv
        .req(Method::POST, "/api/auth/password")
        .header(header::COOKIE, &browser_a)
        .header(header::ORIGIN, srv.origin())
        .json(&json!({"currentPassword": PASSWORD, "newPassword": "new-password-1", "extra": true}))
        .send()
        .await
        .unwrap();
    assert_eq!(extra_key_pw.status(), StatusCode::BAD_REQUEST);
    assert_eq!(read_json(extra_key_pw).await["code"], "invalid_body");

    let same_pw = srv
        .req(Method::POST, "/api/auth/password")
        .header(header::COOKIE, &browser_a)
        .header(header::ORIGIN, srv.origin())
        .json(&json!({"currentPassword": PASSWORD, "newPassword": PASSWORD}))
        .send()
        .await
        .unwrap();
    assert_eq!(same_pw.status(), StatusCode::BAD_REQUEST);
    assert_eq!(read_json(same_pw).await["code"], "same_password");

    let lan_browser = {
        let r = srv
            .req(Method::POST, "/api/auth/login")
            .header(PEER_HEADER, "192.168.1.50")
            .json(&json!({ "username": USERNAME, "password": PASSWORD }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        extract_cookie(&r).unwrap()
    };
    let lan_plain_pw = srv
        .req(Method::POST, "/api/auth/password")
        .header(PEER_HEADER, "192.168.1.50")
        .header(header::COOKIE, &lan_browser)
        .header(header::ORIGIN, srv.origin())
        .json(&json!({"currentPassword": PASSWORD, "newPassword": "new-password-1"}))
        .send()
        .await
        .unwrap();
    assert_eq!(lan_plain_pw.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        read_json(lan_plain_pw).await["code"],
        "secure_transport_required"
    );
    assert_eq!(
        srv.req(Method::POST, "/api/auth/logout")
            .header(PEER_HEADER, "192.168.1.50")
            .header(header::COOKIE, &lan_browser)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );

    let new_pw_1 = "rotated-password-round-1";
    let change_keep = srv
        .req(Method::POST, "/api/auth/password")
        .header(header::COOKIE, &browser_a)
        .header(header::ORIGIN, srv.origin())
        .json(&json!({
            "currentPassword": PASSWORD,
            "newPassword": new_pw_1,
            "signOutOtherBrowsers": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(change_keep.status(), StatusCode::OK);
    let rotated_cookie = extract_cookie(&change_keep).unwrap();
    assert_ne!(
        rotated_cookie, browser_a,
        "password change rotates session cookie"
    );
    browser_a = rotated_cookie;
    let body_keep = read_json(change_keep).await;
    assert_eq!(body_keep["ok"], true);
    assert_eq!(body_keep["signedOutBrowsers"], 0);
    assert_eq!(body_keep["pairedDevices"], 1);
    assert_eq!(
        srv.req(Method::GET, "/api/auth/session")
            .header(header::COOKIE, &browser_b)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        srv.req(Method::POST, "/api/auth/login")
            .json(&json!({"username": USERNAME, "password": PASSWORD}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        srv.req(Method::POST, "/api/auth/devices/pair")
            .json(&json!({
                "username": USERNAME,
                "password": PASSWORD,
                "deviceName": "StalePw",
                "platform": "mac"
            }))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let raw_yaml = fs::read_to_string(srv.root.join("config.yaml")).unwrap();
    assert!(raw_yaml.contains("10.0.0.0/8"));
    assert!(raw_yaml.contains("preserved-verbatim"));

    let new_pw_2 = "rotated-password-round-2";
    let change_revoke = srv
        .req(Method::POST, "/api/auth/password")
        .header(header::COOKIE, &browser_a)
        .header(header::ORIGIN, srv.origin())
        .json(&json!({
            "currentPassword": new_pw_1,
            "newPassword": new_pw_2
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(change_revoke.status(), StatusCode::OK);
    browser_a = extract_cookie(&change_revoke).unwrap();
    assert_eq!(read_json(change_revoke).await["signedOutBrowsers"], 1);
    let b_revoked = srv
        .req(Method::GET, "/api/auth/session")
        .header(header::COOKIE, &browser_b)
        .send()
        .await
        .unwrap();
    assert_eq!(b_revoked.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(read_json(b_revoked).await["code"], "session_revoked");
    assert_eq!(
        srv.req(Method::GET, "/api/auth/devices/me")
            .header(header::AUTHORIZATION, format!("Bearer {device_token}"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );

    for expected_left in (0..=4).rev() {
        let wrong = srv
            .req(Method::POST, "/api/auth/password")
            .header(header::COOKIE, &browser_a)
            .header(header::ORIGIN, srv.origin())
            .json(&json!({"currentPassword": "wrong-now", "newPassword": "valid-next-password"}))
            .send()
            .await
            .unwrap();
        assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
        let j = read_json(wrong).await;
        assert_eq!(j["code"], "wrong_password");
        assert_eq!(j["triesLeft"], expected_left);
    }
    let limited_pw = srv
        .req(Method::POST, "/api/auth/password")
        .header(header::COOKIE, &browser_a)
        .header(header::ORIGIN, srv.origin())
        .json(&json!({"currentPassword": new_pw_2, "newPassword": "valid-next-password"}))
        .send()
        .await
        .unwrap();
    assert_eq!(limited_pw.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(limited_pw.headers().get(header::RETRY_AFTER).is_some());

    for _ in 0..10 {
        let rev = srv
            .req(Method::POST, "/api/auth/sessions/revoke-others")
            .header(header::COOKIE, &browser_a)
            .header(header::ORIGIN, srv.origin())
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(rev.status(), StatusCode::OK);
        if let Some(next_cookie) = extract_cookie(&rev) {
            browser_a = next_cookie;
        }
    }
    let rev_limited = srv
        .req(Method::POST, "/api/auth/sessions/revoke-others")
        .header(header::COOKIE, &browser_a)
        .header(header::ORIGIN, srv.origin())
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(rev_limited.status(), StatusCode::TOO_MANY_REQUESTS);

    let peer_ip = "192.168.1.77";
    for expected_left in (0..=4).rev() {
        let fail = srv
            .req(Method::POST, "/api/auth/login")
            .header(PEER_HEADER, peer_ip)
            .header(TLS_HEADER, "1")
            .json(&json!({"username": USERNAME, "password": "bad-password"}))
            .send()
            .await
            .unwrap();
        assert_eq!(fail.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(read_json(fail).await["triesLeft"], expected_left);
    }
    let login_429 = srv
        .req(Method::POST, "/api/auth/login")
        .header(PEER_HEADER, peer_ip)
        .header(TLS_HEADER, "1")
        .json(&json!({"username": USERNAME, "password": new_pw_2}))
        .send()
        .await
        .unwrap();
    assert_eq!(login_429.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(read_json(login_429).await["code"], "rate_limited");

    let pair_429 = srv
        .req(Method::POST, "/api/auth/devices/pair")
        .header(PEER_HEADER, peer_ip)
        .header(TLS_HEADER, "1")
        .json(&json!({
            "username": USERNAME,
            "password": new_pw_2,
            "deviceName": "Blocked",
            "platform": "windows"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(pair_429.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(read_json(pair_429).await["code"], "rate_limited");
}

#[tokio::test]
async fn auth_device_pairing_scope_rotation_revocation_and_hardening() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    let browser = srv.login(USERNAME, PASSWORD, Some(true)).await;
    let other_browser = srv.login(USERNAME, PASSWORD, Some(true)).await;

    let bad_origin = srv
        .req(Method::POST, "/api/auth/devices/pair")
        .header(header::ORIGIN, "http://foreign.example")
        .json(&json!({
            "username": USERNAME,
            "password": PASSWORD,
            "deviceName": "Desk",
            "platform": "windows"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_origin.status(), StatusCode::FORBIDDEN);

    let bad_platform = srv
        .req(Method::POST, "/api/auth/devices/pair")
        .json(&json!({
            "username": USERNAME,
            "password": PASSWORD,
            "deviceName": "Desk",
            "platform": "linux"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_platform.status(), StatusCode::BAD_REQUEST);

    let install_id = "76A8CFC9-6C80-404D-BDA6-E5274C4EA0CB";
    let pair1 = srv
        .req(Method::POST, "/api/auth/devices/pair")
        .json(&json!({
            "username": USERNAME,
            "password": PASSWORD,
            "deviceName": "Desk",
            "platform": "windows",
            "installId": install_id,
            "appVersion": "1.2.3"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(pair1.status(), StatusCode::CREATED);
    let p1 = read_json(pair1).await;
    let token1 = p1["token"].as_str().unwrap().to_owned();
    assert!(token1.starts_with("aacd_") && token1.len() == 48);

    let devices_file = srv.root.join("auth/devices.json");
    assert_eq!(
        fs::metadata(&devices_file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let disk = fs::read_to_string(&devices_file).unwrap();
    assert!(
        !disk.contains(&token1),
        "raw device token must never be stored"
    );
    assert!(disk.contains(&sha256_hex(&token1)));

    let pair2 = srv
        .req(Method::POST, "/api/auth/devices/pair")
        .json(&json!({
            "username": USERNAME,
            "password": PASSWORD,
            "deviceName": "Desk",
            "platform": "windows",
            "installId": install_id
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(pair2.status(), StatusCode::CREATED);
    let p2 = read_json(pair2).await;
    let token2 = p2["token"].as_str().unwrap().to_owned();
    let device2_id = p2["deviceId"].as_str().unwrap().to_owned();

    let old_try = srv
        .req(Method::GET, "/api/auth/devices/me")
        .header(header::AUTHORIZATION, format!("Bearer {token1}"))
        .send()
        .await
        .unwrap();
    assert_eq!(old_try.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(read_json(old_try).await["code"], "device_revoked");

    for allowed in [
        "/api/accounts/dashboard",
        "/api/claude/desktop-profiles",
        "/api/antigravity/profiles",
        "/api/bar/auth",
        "/api/auth/devices/me",
        "/api/store/status",
        "/api/usage/history",
    ] {
        let resp = srv
            .req(Method::GET, allowed)
            .header(header::AUTHORIZATION, format!("Bearer {token2}"))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "device allowed: {allowed}");
    }
    for (method, forbidden) in [
        (Method::GET, "/api/auth/devices"),
        (Method::GET, "/api/auth/session"),
        (Method::GET, "/api/auth/network"),
        (Method::GET, "/api/accounts/settings"),
        (Method::GET, "/api/accounts/codex:fixture/reset-claims"),
        (Method::POST, "/api/accounts/dashboard"),
        (Method::GET, "/api/Auth/devices/me"),
    ] {
        let resp = srv
            .req(method.clone(), forbidden)
            .header(header::AUTHORIZATION, format!("Bearer {token2}"))
            .send()
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::FORBIDDEN,
            "device blocked: {method} {forbidden}"
        );
        assert_eq!(read_json(resp).await["code"], "device_scope");
    }

    let browser_me = srv
        .req(Method::GET, "/api/auth/devices/me")
        .header(header::COOKIE, &browser)
        .send()
        .await
        .unwrap();
    assert_eq!(browser_me.status(), StatusCode::FORBIDDEN);
    assert_eq!(read_json(browser_me).await["code"], "device_required");

    for bad_query in [
        format!("/api/auth/check?credential={token2}"),
        format!("/api/auth/check?credential=%61{}", &token2[1..]),
    ] {
        let r = srv.req(Method::GET, &bad_query).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::BAD_REQUEST, "{bad_query}");
        assert_eq!(read_json(r).await["code"], "token_in_query");
    }
    for body_with_token in [
        json!({"nested": [{"deep": token2}]}),
        json!({ token2.clone(): "as-key" }),
    ] {
        let r = srv
            .req(Method::POST, "/api/auth/devices/pair")
            .json(&body_with_token)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::BAD_REQUEST);
        assert_eq!(read_json(r).await["code"], "token_in_query");
    }

    let no_fallback = srv
        .req(Method::GET, "/api/auth/session")
        .header(header::COOKIE, &browser)
        .header(header::AUTHORIZATION, "Bearer not-a-valid-token")
        .send()
        .await
        .unwrap();
    assert_eq!(no_fallback.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(read_json(no_fallback).await["code"], "invalid_token");

    let rot = srv
        .req(Method::POST, "/api/auth/devices/me/rotate")
        .header(header::AUTHORIZATION, format!("Bearer {token2}"))
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(rot.status(), StatusCode::OK);
    let token3 = read_json(rot).await["token"].as_str().unwrap().to_owned();
    assert_eq!(
        srv.req(Method::GET, "/api/auth/devices/me")
            .header(header::AUTHORIZATION, format!("Bearer {token2}"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        srv.req(Method::GET, "/api/auth/devices/me")
            .header(header::AUTHORIZATION, format!("Bearer {token3}"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let old_after_use = srv
        .req(Method::GET, "/api/auth/devices/me")
        .header(header::AUTHORIZATION, format!("Bearer {token2}"))
        .send()
        .await
        .unwrap();
    assert_eq!(old_after_use.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(read_json(old_after_use).await["code"], "invalid_token");

    let list = read_json(
        srv.req(Method::GET, "/api/auth/devices")
            .header(header::COOKIE, &browser)
            .send()
            .await
            .unwrap(),
    )
    .await;
    let list_text = list.to_string();
    assert!(!list_text.contains("tokenSha256"));
    assert!(list["devices"].as_array().unwrap().len() == 1);

    assert_eq!(
        srv.req(Method::DELETE, &format!("/api/auth/devices/{device2_id}"))
            .header(header::COOKIE, &browser)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        srv.req(Method::DELETE, &format!("/api/auth/devices/{device2_id}"))
            .header(header::COOKIE, &browser)
            .header(header::ORIGIN, srv.origin())
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        srv.req(Method::GET, "/api/auth/devices/me")
            .header(header::AUTHORIZATION, format!("Bearer {token3}"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );

    let mut cap_tokens = Vec::new();
    for i in 0..20 {
        let r = srv
            .req(Method::POST, "/api/auth/devices/pair")
            .json(&json!({
                "username": USERNAME,
                "password": PASSWORD,
                "deviceName": format!("Tray-{i}"),
                "platform": "mac"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::CREATED, "device #{i}");
        cap_tokens.push(read_json(r).await["token"].as_str().unwrap().to_owned());
    }
    for _ in 0..6 {
        let over = srv
            .req(Method::POST, "/api/auth/devices/pair")
            .json(&json!({
                "username": USERNAME,
                "password": PASSWORD,
                "deviceName": "Tray-21",
                "platform": "mac"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(over.status(), StatusCode::CONFLICT);
        assert_eq!(read_json(over).await["code"], "too_many_devices");
    }

    assert_eq!(
        srv.req(Method::DELETE, "/api/auth/devices/me")
            .header(header::AUTHORIZATION, format!("Bearer {}", cap_tokens[0]))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        srv.req(Method::GET, "/api/auth/devices/me")
            .header(header::AUTHORIZATION, format!("Bearer {}", cap_tokens[0]))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );

    fs::set_permissions(&devices_file, fs::Permissions::from_mode(0o644)).unwrap();
    let unsafe_store = srv
        .req(Method::GET, "/api/auth/devices/me")
        .header(header::AUTHORIZATION, format!("Bearer {}", cap_tokens[1]))
        .send()
        .await
        .unwrap();
    assert_eq!(unsafe_store.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        read_json(unsafe_store).await["code"],
        "auth_store_unavailable"
    );
    fs::set_permissions(&devices_file, fs::Permissions::from_mode(0o600)).unwrap();

    let revoke_all = srv
        .req(Method::POST, "/api/auth/devices/revoke-all")
        .header(header::COOKIE, &browser)
        .header(header::ORIGIN, srv.origin())
        .json(&json!({"signOutOtherBrowsers": false}))
        .send()
        .await
        .unwrap();
    assert_eq!(revoke_all.status(), StatusCode::OK);
    let rev_json = read_json(revoke_all).await;
    assert_eq!(rev_json["revokedDevices"], 19);
    assert_eq!(rev_json["signedOutBrowsers"], 0);
    assert_eq!(
        srv.req(Method::GET, "/api/auth/session")
            .header(header::COOKIE, &other_browser)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn auth_origin_trusted_networks_and_lan_https_proxy() {
    let proxy_ip = "172.31.250.251";
    let srv = InProcessServer::start_with_doc(configured_auth_doc(Some(json!({
        "dashboard_network": {
            "trust_local_network": false,
            "trusted_networks": [
                "10.0.0.0/8",
                "172.16.0.0/12",
                "192.168.0.0/16",
                "100.64.0.0/10",
                "fc00::/7",
                "127.0.0.0/8",
                "1.0.0.0/7"
            ]
        },
        "dashboard_tls": {
            "public_origin": "https://aac.example.test",
            "trusted_proxy": "lan-https-proxy",
            "trusted_proxy_addresses": [proxy_ip]
        }
    }))))
    .await;

    let browser_local = srv.login(USERNAME, PASSWORD, Some(true)).await;

    let port = srv.addr.port();
    for (origin, expected) in [
        (format!("http://127.0.0.1:{port}"), StatusCode::OK),
        (format!("http://localhost:{port}"), StatusCode::OK),
        (format!("http://[::1]:{port}"), StatusCode::OK),
        (format!("http://sub.localhost:{port}"), StatusCode::OK),
        (
            format!("http://localhost:{}", port.wrapping_add(1)),
            StatusCode::FORBIDDEN,
        ),
        (
            format!("http://127.evil.example:{port}"),
            StatusCode::FORBIDDEN,
        ),
        ("null".to_owned(), StatusCode::FORBIDDEN),
        ("http://evil.example".to_owned(), StatusCode::FORBIDDEN),
    ] {
        let r = srv
            .req(Method::PUT, "/api/auth/session-lifetime")
            .header(header::COOKIE, &browser_local)
            .header(header::ORIGIN, &origin)
            .json(&json!({"days": 7}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), expected, "origin={origin}");
    }

    let lan_pair_off = srv
        .req(Method::POST, "/api/auth/devices/pair")
        .header(PEER_HEADER, "192.168.1.50")
        .json(&json!({
            "username": USERNAME,
            "password": "wrong-password-not-checked",
            "deviceName": "LanTray",
            "platform": "windows"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(lan_pair_off.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        read_json(lan_pair_off).await["code"],
        "secure_transport_required"
    );

    let lan_browser = {
        let r = srv
            .req(Method::POST, "/api/auth/login")
            .header(PEER_HEADER, "192.168.1.50")
            .json(&json!({"username": USERNAME, "password": PASSWORD}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        extract_cookie(&r).unwrap()
    };
    let turn_on_from_lan = srv
        .req(Method::PUT, "/api/auth/network")
        .header(PEER_HEADER, "192.168.1.50")
        .header(header::COOKIE, &lan_browser)
        .header(header::ORIGIN, srv.origin())
        .json(&json!({"trustLocalNetwork": true}))
        .send()
        .await
        .unwrap();
    assert_eq!(turn_on_from_lan.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        read_json(turn_on_from_lan).await["code"],
        "loopback_required"
    );

    let turn_on_local = srv
        .req(Method::PUT, "/api/auth/network")
        .header(header::COOKIE, &browser_local)
        .header(header::ORIGIN, srv.origin())
        .json(&json!({"trustLocalNetwork": true}))
        .send()
        .await
        .unwrap();
    assert_eq!(turn_on_local.status(), StatusCode::OK);
    let net_doc = read_json(turn_on_local).await;
    assert_eq!(net_doc["trustLocalNetwork"], true);
    assert_eq!(net_doc["canTurnOn"], true);
    let ranges: Vec<&str> = net_doc["trustedNetworks"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(ranges.contains(&"100.64.0.0/10"));
    assert!(!ranges.contains(&"127.0.0.0/8"));
    assert!(!ranges.contains(&"1.0.0.0/7"));

    for (peer, expected_secure) in [
        ("192.168.1.50", true),
        ("::ffff:192.168.1.50", true),
        ("100.64.0.42", true),
        ("fc00::1234", true),
        ("203.0.113.10", false),
        ("169.254.1.10", false),
    ] {
        let chk = read_json(
            srv.req(Method::GET, "/api/auth/check")
                .header(PEER_HEADER, peer)
                .send()
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(chk["secureTransport"], expected_secure, "peer={peer}");
    }
    let spoofed_lan = read_json(
        srv.req(Method::GET, "/api/auth/check")
            .header(PEER_HEADER, "192.168.1.50")
            .header("x-forwarded-for", "127.0.0.1")
            .header("x-forwarded-proto", "https")
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(
        spoofed_lan["secureTransport"], false,
        "forwarded headers from non-proxy LAN peer must strip trust"
    );

    let lan_pair = srv
        .req(Method::POST, "/api/auth/devices/pair")
        .header(PEER_HEADER, "192.168.1.50")
        .json(&json!({
            "username": USERNAME,
            "password": PASSWORD,
            "deviceName": "PlainLanTray",
            "platform": "windows"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(lan_pair.status(), StatusCode::CREATED);
    let lan_tray_token = read_json(lan_pair).await["token"]
        .as_str()
        .unwrap()
        .to_owned();

    let proxy_setup_anon = read_json(
        srv.req(Method::GET, "/api/auth/setup")
            .header(PEER_HEADER, proxy_ip)
            .header("x-forwarded-proto", "https")
            .header("x-forwarded-for", "10.0.0.1, 198.51.100.7")
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(proxy_setup_anon["secureTransport"], true);
    assert_eq!(
        proxy_setup_anon["connection"],
        json!({"peer": "198.51.100.7", "trusted": false, "proxied": true})
    );
    assert!(proxy_setup_anon.get("managedBy").is_none());
    assert!(proxy_setup_anon.get("trustedLocalNetwork").is_none());

    let proxy_no_proto = read_json(
        srv.req(Method::GET, "/api/auth/check")
            .header(PEER_HEADER, proxy_ip)
            .header("x-forwarded-for", "198.51.100.7")
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(proxy_no_proto["secureTransport"], false);

    let lan_sess_via_proxy = srv
        .req(Method::GET, "/api/auth/session")
        .header(PEER_HEADER, proxy_ip)
        .header("x-forwarded-proto", "https")
        .header("x-forwarded-for", "198.51.100.7")
        .header(header::COOKIE, &lan_browser)
        .send()
        .await
        .unwrap();
    assert_eq!(lan_sess_via_proxy.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        srv.req(Method::GET, "/api/auth/session")
            .header(PEER_HEADER, "192.168.1.50")
            .header(header::COOKIE, &lan_browser)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );

    let lan_tray_via_proxy = srv
        .req(Method::GET, "/api/auth/devices/me")
        .header(PEER_HEADER, proxy_ip)
        .header("x-forwarded-proto", "https")
        .header("x-forwarded-for", "198.51.100.7")
        .header(header::AUTHORIZATION, format!("Bearer {lan_tray_token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(lan_tray_via_proxy.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        read_json(lan_tray_via_proxy).await["code"],
        "plain_http_token"
    );

    let proxy_login = srv
        .req(Method::POST, "/api/auth/login")
        .header(PEER_HEADER, proxy_ip)
        .header("x-forwarded-proto", "https")
        .header("x-forwarded-for", "198.51.100.7")
        .json(&json!({"username": USERNAME, "password": PASSWORD}))
        .send()
        .await
        .unwrap();
    assert_eq!(proxy_login.status(), StatusCode::OK);
    assert!(full_set_cookie(&proxy_login).unwrap().contains("; Secure;"));
    let proxy_cookie = extract_cookie(&proxy_login).unwrap();

    let proxy_pair = srv
        .req(Method::POST, "/api/auth/devices/pair")
        .header(PEER_HEADER, proxy_ip)
        .header("x-forwarded-proto", "https")
        .header("x-forwarded-for", "198.51.100.7")
        .json(&json!({
            "username": USERNAME,
            "password": PASSWORD,
            "deviceName": "ProxyTray",
            "platform": "mac"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(proxy_pair.status(), StatusCode::CREATED);
    let proxy_tray = read_json(proxy_pair).await["token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        srv.req(Method::GET, "/api/auth/devices/me")
            .header(PEER_HEADER, proxy_ip)
            .header("x-forwarded-proto", "https")
            .header("x-forwarded-for", "198.51.100.7")
            .header(header::AUTHORIZATION, format!("Bearer {proxy_tray}"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        srv.req(Method::GET, "/api/auth/devices/me")
            .header(PEER_HEADER, "192.168.1.50")
            .header(header::AUTHORIZATION, format!("Bearer {proxy_tray}"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let tainted = srv
        .req(Method::GET, "/api/auth/devices/me")
        .header(PEER_HEADER, proxy_ip)
        .header("x-forwarded-proto", "https")
        .header("x-forwarded-for", "198.51.100.7")
        .header(header::AUTHORIZATION, format!("Bearer {proxy_tray}"))
        .send()
        .await
        .unwrap();
    assert_eq!(tainted.status(), StatusCode::FORBIDDEN);
    assert_eq!(read_json(tainted).await["code"], "plain_http_token");

    for _ in 0..5 {
        let fail = srv
            .req(Method::POST, "/api/auth/login")
            .header(PEER_HEADER, proxy_ip)
            .header("x-forwarded-proto", "https")
            .header("x-forwarded-for", "198.51.100.1")
            .json(&json!({"username": USERNAME, "password": "wrong"}))
            .send()
            .await
            .unwrap();
        assert_eq!(fail.status(), StatusCode::UNAUTHORIZED);
    }
    let blocked_c1 = srv
        .req(Method::POST, "/api/auth/login")
        .header(PEER_HEADER, proxy_ip)
        .header("x-forwarded-proto", "https")
        .header("x-forwarded-for", "198.51.100.1")
        .json(&json!({"username": USERNAME, "password": PASSWORD}))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked_c1.status(), StatusCode::TOO_MANY_REQUESTS);

    let ok_c2 = srv
        .req(Method::POST, "/api/auth/login")
        .header(PEER_HEADER, proxy_ip)
        .header("x-forwarded-proto", "https")
        .header("x-forwarded-for", "198.51.100.2")
        .json(&json!({"username": USERNAME, "password": PASSWORD}))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_c2.status(), StatusCode::OK);

    let off_from_lan = srv
        .req(Method::PUT, "/api/auth/network")
        .header(PEER_HEADER, "192.168.1.50")
        .header(header::COOKIE, &lan_browser)
        .header(header::ORIGIN, srv.origin())
        .json(&json!({"trustLocalNetwork": false}))
        .send()
        .await
        .unwrap();
    assert_eq!(off_from_lan.status(), StatusCode::OK);
    assert_eq!(read_json(off_from_lan).await["trustLocalNetwork"], false);

    let on_from_proxy = srv
        .req(Method::PUT, "/api/auth/network")
        .header(PEER_HEADER, proxy_ip)
        .header("x-forwarded-proto", "https")
        .header("x-forwarded-for", "198.51.100.7")
        .header(header::COOKIE, &proxy_cookie)
        .header(header::ORIGIN, srv.origin())
        .json(&json!({"trustLocalNetwork": true}))
        .send()
        .await
        .unwrap();
    assert_eq!(on_from_proxy.status(), StatusCode::FORBIDDEN);
    assert_eq!(read_json(on_from_proxy).await["code"], "loopback_required");

    assert_eq!(
        srv.req(Method::GET, "/API/accounts/settings")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        srv.req(Method::GET, "/API/accounts/settings")
            .header(header::COOKIE, &browser_local)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn auth_login_server_window_bounds_direct_clients_too() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    for n in 0..30u16 {
        let peer = format!("2001:db8:{n}::1");
        let response = srv
            .req(Method::POST, "/api/auth/login")
            .header(PEER_HEADER, peer.as_str())
            .json(&json!({ "username": USERNAME, "password": "wrong-password" }))
            .send()
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            StatusCode::UNAUTHORIZED,
            "peer={peer} still inside the server window"
        );
    }
    let blocked = srv
        .req(Method::POST, "/api/auth/login")
        .header(PEER_HEADER, "2001:db8:ff::1")
        .json(&json!({ "username": USERNAME, "password": PASSWORD }))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked.status(), StatusCode::TOO_MANY_REQUESTS);
    let body = read_json(blocked).await;
    assert_eq!(body["code"], "rate_limited");
    assert!(body["retryAfterSeconds"].as_i64().unwrap() > 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_signed_in_page_load_waits_its_turn_at_the_sign_in_check() {
    const AT_ONCE: usize = 32;
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    let cookie = srv.login(USERNAME, PASSWORD, None).await;
    for round in 1..=3u32 {
        let mut calls = Vec::new();
        for _ in 0..AT_ONCE {
            let call = srv
                .req(Method::GET, "/api/health")
                .header(header::COOKIE, cookie.as_str())
                .send();
            calls.push(tokio::spawn(async move {
                let started = std::time::Instant::now();
                let response = call.await.expect("the request is answered");
                let status = response.status();
                let body = response.text().await.unwrap_or_default();
                (status, body, started.elapsed())
            }));
        }
        let mut refused = Vec::new();
        let mut answered = Vec::new();
        for call in calls {
            let (status, body, took) = call.await.expect("the call ran");
            if body.contains("auth_busy") {
                refused.push((status, took));
            }
            answered.push(status);
        }
        assert!(
            refused.is_empty(),
            "round {round}: {} of {AT_ONCE} signed-in requests were refused instead of waiting a turn: {refused:?}",
            refused.len()
        );
        assert!(
            answered.iter().all(|status| *status == StatusCode::OK),
            "round {round}: {answered:?}"
        );
    }
}

#[tokio::test]
async fn auth_loopback_session_cookie_is_not_portable_to_a_plain_lan_peer() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    let local = srv.login(USERNAME, PASSWORD, None).await;

    let replay = srv
        .req(Method::GET, "/api/auth/session")
        .header(PEER_HEADER, "192.168.1.50")
        .header(header::ORIGIN, srv.origin())
        .header(header::COOKIE, &local)
        .send()
        .await
        .unwrap();
    assert_eq!(
        replay.status(),
        StatusCode::UNAUTHORIZED,
        "a loopback-born session is refused from a plain LAN peer"
    );

    assert_eq!(
        srv.req(Method::GET, "/api/auth/session")
            .header(header::COOKIE, &local)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );

    let lan_login = srv
        .req(Method::POST, "/api/auth/login")
        .header(PEER_HEADER, "192.168.1.50")
        .json(&json!({ "username": USERNAME, "password": PASSWORD }))
        .send()
        .await
        .unwrap();
    assert_eq!(lan_login.status(), StatusCode::OK);
    let lan_cookie = extract_cookie(&lan_login).unwrap();
    assert_eq!(
        srv.req(Method::GET, "/api/auth/session")
            .header(PEER_HEADER, "192.168.1.50")
            .header(header::COOKIE, &lan_cookie)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );

    assert!(
        !full_set_cookie(&lan_login).unwrap().contains("; Secure"),
        "a plain hop never marks the cookie Secure"
    );
    let refreshed = srv
        .req(Method::GET, "/api/auth/session")
        .header(PEER_HEADER, "127.0.0.1")
        .header(TLS_HEADER, "1")
        .header(header::COOKIE, &local)
        .send()
        .await
        .unwrap();
    assert_eq!(refreshed.status(), StatusCode::OK);
    assert!(
        full_set_cookie(&refreshed).unwrap().contains("; Secure"),
        "a TLS refresh marks the cookie Secure"
    );
}

#[tokio::test]
async fn auth_native_tls_listener_and_audit_log_redaction() {
    let openssl_ok = std::process::Command::new("openssl")
        .arg("version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !openssl_ok {
        eprintln!("openssl not available on PATH: skipping native TLS listener check");
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();

    let cert_path = root.join("cert.pem");
    let key_path = root.join("key.pem");
    let gen_cert = std::process::Command::new("openssl")
        .args([
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-days",
            "1",
            "-subj",
            "/CN=dashboard.example.test",
            "-keyout",
            key_path.to_str().unwrap(),
            "-out",
            cert_path.to_str().unwrap(),
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(gen_cert.success(), "openssl self-signed cert generation");

    fs::set_permissions(&key_path, fs::Permissions::from_mode(0o644)).unwrap();
    let free_port = StdTcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    write_config(
        &root,
        &json!({
            "version": 2,
            "dashboard_auth": { "enabled": true },
            "dashboard_tls": {
                "https_listener": {
                    "enabled": true,
                    "port": free_port,
                    "cert_path": cert_path,
                    "key_path": key_path,
                },
                "public_origin": "https://dashboard.example.test"
            }
        }),
    );
    let srv_bad_perm = SpawnedPublic::start_in(dir, root, &[]).await;
    assert!(
        srv_bad_perm.tls_addr.is_none(),
        "0644 key must keep TLS listener off"
    );
    let plain_ok = Client::new()
        .get(format!("{}/api/health", srv_bad_perm.base))
        .send()
        .await
        .unwrap();
    assert_eq!(plain_ok.status(), StatusCode::OK);
    drop(srv_bad_perm);

    let dir2 = tempfile::tempdir().unwrap();
    let root2 = fs::canonicalize(dir2.path()).unwrap();
    fs::set_permissions(&root2, fs::Permissions::from_mode(0o700)).unwrap();
    let cert2 = root2.join("cert.pem");
    let key2 = root2.join("key.pem");
    let gen2 = std::process::Command::new("openssl")
        .args([
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-days",
            "1",
            "-subj",
            "/CN=dashboard.example.test",
            "-keyout",
            key2.to_str().unwrap(),
            "-out",
            cert2.to_str().unwrap(),
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(gen2.success());
    fs::set_permissions(&key2, fs::Permissions::from_mode(0o600)).unwrap();

    let tls_port = StdTcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    write_config(
        &root2,
        &json!({
            "version": 2,
            "dashboard_auth": { "enabled": true },
            "dashboard_tls": {
                "https_listener": {
                    "enabled": true,
                    "port": tls_port,
                    "cert_path": cert2,
                    "key_path": key2,
                },
                "public_origin": "https://dashboard.example.test"
            }
        }),
    );
    let srv_tls = SpawnedPublic::start_in(dir2, root2.clone(), &[]).await;
    let tls_addr = srv_tls
        .tls_addr
        .clone()
        .expect("0600 key must start native TLS listener");
    let setup_file = root2.join("auth/setup-code");
    let setup_code = fs::read_to_string(&setup_file).unwrap().trim().to_owned();

    let client = Client::builder()
        .danger_accept_invalid_certs(true)
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();

    let plain_check = read_json(
        client
            .get(format!("{}/api/auth/check", srv_tls.base))
            .header(header::HOST, "dashboard.example.test")
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(plain_check["secureTransport"], false);

    let https_setup = client
        .post(format!("https://{tls_addr}/api/auth/setup"))
        .header(header::HOST, "dashboard.example.test")
        .header(header::ORIGIN, "https://dashboard.example.test")
        .json(&json!({
            "username": USERNAME,
            "password": PASSWORD,
            "setupCode": setup_code,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(https_setup.status(), StatusCode::CREATED);
    let set_cookie = full_set_cookie(&https_setup).unwrap();
    assert!(
        set_cookie.ends_with("; Secure; SameSite=Strict"),
        "unexpected TLS cookie: {set_cookie}"
    );
    let body = read_json(https_setup).await;
    assert_eq!(body["username"], USERNAME);
    assert!(
        !setup_file.exists(),
        "setup-code must be removed after setup"
    );

    tokio::time::sleep(Duration::from_millis(50)).await;
    let logs = srv_tls.stderr.lock().unwrap().clone();
    let cookie_pair = set_cookie.split(';').next().unwrap();
    for secret in [
        setup_code.as_str(),
        &setup_code.replace('-', ""),
        PASSWORD,
        cookie_pair,
    ] {
        assert!(
            !logs.contains(secret),
            "secret leaked into server audit log"
        );
    }
}

#[tokio::test]
async fn codex_candidates_requires_admin_session_and_refuses_anonymous_and_device_scope() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    let browser = srv.login(USERNAME, PASSWORD, Some(true)).await;
    let pair = srv
        .req(Method::POST, "/api/auth/devices/pair")
        .json(&json!({
            "username": USERNAME,
            "password": PASSWORD,
            "deviceName": "TrayFixture",
            "platform": "mac"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(pair.status(), StatusCode::CREATED);
    let device_token = read_json(pair).await["token"].as_str().unwrap().to_owned();
    let before = srv.downstream_hits.load(Ordering::SeqCst);

    let anon = srv
        .req(Method::GET, "/api/accounts/codex-candidates")
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), StatusCode::UNAUTHORIZED);

    let device = srv
        .req(Method::GET, "/api/accounts/codex-candidates")
        .header(header::AUTHORIZATION, format!("Bearer {device_token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(device.status(), StatusCode::FORBIDDEN);
    assert_eq!(read_json(device).await["code"], "device_scope");
    assert_eq!(srv.downstream_hits.load(Ordering::SeqCst), before);

    let admin = srv
        .req(Method::GET, "/api/accounts/codex-candidates")
        .header(header::COOKIE, &browser)
        .send()
        .await
        .unwrap();
    assert_eq!(admin.status(), StatusCode::OK);
    assert_eq!(srv.downstream_hits.load(Ordering::SeqCst), before + 1);
}

const SESSION_CAP: usize = 500;

async fn fill_browsers(srv: &InProcessServer, count: usize, remember: Option<bool>) -> Vec<String> {
    let mut cookies = Vec::with_capacity(count);
    for _ in 0..count {
        cookies.push(srv.login(USERNAME, PASSWORD, remember).await);
    }
    cookies
}

async fn browser_answer(srv: &InProcessServer, cookie: &str) -> StatusCode {
    srv.req(Method::GET, "/api/auth/session")
        .header(header::COOKIE, cookie)
        .send()
        .await
        .unwrap()
        .status()
}

async fn browsers_out(srv: &InProcessServer, browsers: &[String]) -> Vec<usize> {
    let mut out = Vec::new();
    for (index, cookie) in browsers.iter().enumerate() {
        if browser_answer(srv, cookie).await != StatusCode::OK {
            out.push(index);
        }
    }
    out
}

fn stored_browsers(root: &Path) -> usize {
    let doc: Value =
        serde_json::from_str(&fs::read_to_string(root.join("auth/sessions.json")).unwrap())
            .unwrap();
    doc["sessions"].as_array().unwrap().len()
}

#[tokio::test]
async fn auth_a_remembered_browser_keeps_its_place_when_the_list_is_full() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    let remembered = srv.login(USERNAME, PASSWORD, Some(true)).await;
    let older = fill_browsers(&srv, SESSION_CAP - 1, Some(false)).await;
    let latest = srv.login(USERNAME, PASSWORD, Some(false)).await;

    assert_eq!(stored_browsers(&srv.root), SESSION_CAP);
    assert_eq!(
        browser_answer(&srv, &remembered).await,
        StatusCode::OK,
        "a browser that asked to be remembered still answers signed in on a full list"
    );
    let out = browsers_out(&srv, &older[..3]).await;
    assert_eq!(out.len(), 1, "exactly one browser makes room: {out:?}");
    assert!(
        out[0] < 2,
        "a browser that signed in first makes room: {out:?}"
    );
    assert_eq!(
        browser_answer(&srv, older.last().unwrap()).await,
        StatusCode::OK
    );
    assert_eq!(
        browser_answer(&srv, &latest).await,
        StatusCode::OK,
        "the browser signing in now is never the one that goes"
    );
}

#[tokio::test]
async fn auth_a_full_list_of_remembered_browsers_drops_the_longest_unused() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    let browsers = fill_browsers(&srv, SESSION_CAP, Some(true)).await;
    let latest = srv.login(USERNAME, PASSWORD, Some(true)).await;

    assert_eq!(stored_browsers(&srv.root), SESSION_CAP);
    let out = browsers_out(&srv, &browsers[..3]).await;
    assert_eq!(
        out.len(),
        1,
        "with every browser remembered, exactly one makes room: {out:?}"
    );
    assert!(
        out[0] < 2,
        "with every browser remembered, the longest unused makes room: {out:?}"
    );
    assert_eq!(
        browser_answer(&srv, browsers.last().unwrap()).await,
        StatusCode::OK
    );
    assert_eq!(browser_answer(&srv, &latest).await, StatusCode::OK);
}

#[tokio::test]
async fn auth_a_full_list_without_remember_drops_the_longest_unused() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    let browsers = fill_browsers(&srv, SESSION_CAP, Some(false)).await;
    let latest = srv.login(USERNAME, PASSWORD, Some(false)).await;

    assert_eq!(stored_browsers(&srv.root), SESSION_CAP);
    let out = browsers_out(&srv, &browsers[..3]).await;
    assert_eq!(
        out.len(),
        1,
        "with no browser remembered, exactly one makes room: {out:?}"
    );
    assert!(
        out[0] < 2,
        "with no browser remembered, the longest unused makes room: {out:?}"
    );
    assert_eq!(
        browser_answer(&srv, browsers.last().unwrap()).await,
        StatusCode::OK
    );
    assert_eq!(browser_answer(&srv, &latest).await, StatusCode::OK);
}

#[tokio::test]
async fn auth_a_browser_in_use_keeps_its_place_when_the_list_is_full() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    let browsers = fill_browsers(&srv, SESSION_CAP, Some(false)).await;
    assert_eq!(browser_answer(&srv, &browsers[0]).await, StatusCode::OK);

    let latest = srv.login(USERNAME, PASSWORD, Some(false)).await;

    assert_eq!(stored_browsers(&srv.root), SESSION_CAP);
    assert_eq!(
        browser_answer(&srv, &browsers[0]).await,
        StatusCode::OK,
        "the browser used a moment ago is not the one that goes while another can"
    );
    let out = browsers_out(&srv, &browsers[1..4]).await;
    assert_eq!(
        out.len(),
        1,
        "exactly one browser that signed in earlier makes room: {out:?}"
    );
    assert!(
        out[0] < 2,
        "a browser that signed in first makes room: {out:?}"
    );
    assert_eq!(
        browser_answer(&srv, browsers.last().unwrap()).await,
        StatusCode::OK
    );
    assert_eq!(browser_answer(&srv, &latest).await, StatusCode::OK);
}

#[tokio::test]
async fn auth_a_restart_on_a_full_list_keeps_the_same_browsers() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    let remembered = srv.login(USERNAME, PASSWORD, Some(true)).await;
    let older = fill_browsers(&srv, SESSION_CAP - 1, Some(false)).await;
    let latest = srv.login(USERNAME, PASSWORD, Some(false)).await;

    let (_keep, root) = srv.stop_and_keep_root().await;
    let srv = InProcessServer::reopen(root.clone()).await;

    assert_eq!(stored_browsers(&root), SESSION_CAP);
    assert_eq!(
        browser_answer(&srv, &remembered).await,
        StatusCode::OK,
        "a restart on a full file keeps the browser that was kept"
    );
    let out = browsers_out(&srv, &older[..3]).await;
    assert_eq!(out.len(), 1, "exactly one browser makes room: {out:?}");
    assert!(
        out[0] < 2,
        "a browser that signed in first makes room: {out:?}"
    );
    assert_eq!(
        browser_answer(&srv, older.last().unwrap()).await,
        StatusCode::OK
    );
    assert_eq!(browser_answer(&srv, &latest).await, StatusCode::OK);
}

type Page = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn open_page(srv: &InProcessServer, cookie: &str) -> Page {
    let mut upgrade = format!("ws://{}/ws", srv.addr)
        .into_client_request()
        .unwrap();
    upgrade
        .headers_mut()
        .insert("cookie", cookie.parse().unwrap());
    let (mut page, _) = connect_async(upgrade).await.unwrap();
    srv.auth.events().publish(DashboardEvent::StatusChanged {});
    assert_eq!(
        page.next().await.unwrap().unwrap(),
        Message::Text(r#"{"type":"status-changed"}"#.into()),
        "the dashboard answers the page that just opened"
    );
    page
}

async fn page_is_open(srv: &InProcessServer, page: &mut Page, why: &str) {
    srv.auth.events().publish(DashboardEvent::StatusChanged {});
    assert_eq!(
        page.next().await.unwrap().unwrap(),
        Message::Text(r#"{"type":"status-changed"}"#.into()),
        "{why}"
    );
}

async fn close_page(mut page: Page) {
    page.close(None).await.unwrap();
    while let Some(answer) = page.next().await {
        if matches!(answer, Ok(Message::Close(_)) | Err(_)) {
            return;
        }
    }
}

#[tokio::test]
async fn auth_an_open_page_keeps_its_place_when_the_list_is_full() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    let opened = srv.login(USERNAME, PASSWORD, Some(false)).await;
    let mut page = open_page(&srv, &opened).await;
    let idle = fill_browsers(&srv, SESSION_CAP - 1, Some(true)).await;
    let latest = srv.login(USERNAME, PASSWORD, Some(false)).await;

    assert_eq!(stored_browsers(&srv.root), SESSION_CAP);
    assert_eq!(
        browser_answer(&srv, &opened).await,
        StatusCode::OK,
        "a page that is open now never makes room while another can, though it never asked to be remembered"
    );
    page_is_open(&srv, &mut page, "the open page keeps its socket").await;
    let out = browsers_out(&srv, &idle[..3]).await;
    assert_eq!(
        out.len(),
        1,
        "exactly one idle remembered browser makes room: {out:?}"
    );
    assert!(
        out[0] < 2,
        "the longest unused remembered browser makes room: {out:?}"
    );
    assert_eq!(
        browser_answer(&srv, idle.last().unwrap()).await,
        StatusCode::OK
    );
    assert_eq!(browser_answer(&srv, &latest).await, StatusCode::OK);
}

#[tokio::test]
async fn auth_a_closed_page_that_was_not_remembered_makes_room_on_a_full_list() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    let opened = srv.login(USERNAME, PASSWORD, Some(false)).await;
    let page = open_page(&srv, &opened).await;
    let idle = fill_browsers(&srv, SESSION_CAP - 1, Some(true)).await;
    close_page(page).await;

    let latest = srv.login(USERNAME, PASSWORD, Some(false)).await;

    assert_eq!(stored_browsers(&srv.root), SESSION_CAP);
    assert_eq!(
        browser_answer(&srv, &opened).await,
        StatusCode::UNAUTHORIZED,
        "a page closed before the sign-in, that never asked to be remembered, is the one that goes"
    );
    assert_eq!(browser_answer(&srv, &idle[0]).await, StatusCode::OK);
    assert_eq!(
        browser_answer(&srv, idle.last().unwrap()).await,
        StatusCode::OK
    );
    assert_eq!(browser_answer(&srv, &latest).await, StatusCode::OK);
}

async fn session_body(srv: &InProcessServer, cookie: &str) -> Value {
    let text = srv
        .req(Method::GET, "/api/auth/session")
        .header(header::COOKIE, cookie)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    serde_json::from_str(&text).unwrap()
}

async fn after_sign_out_others(dead_remember: bool, by_password: bool) {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    let keeper = srv.login(USERNAME, PASSWORD, Some(true)).await;
    fill_browsers(&srv, SESSION_CAP - 1, Some(dead_remember)).await;
    let mut password = PASSWORD.to_owned();
    let request = if by_password {
        password = "fixture-dashboard-password-2-Longer!".to_owned();
        srv.req(Method::POST, "/api/auth/password")
            .header(header::COOKIE, &keeper)
            .header(header::ORIGIN, srv.origin())
            .json(&json!({"currentPassword": PASSWORD, "newPassword": password}))
    } else {
        srv.req(Method::POST, "/api/auth/sessions/revoke-others")
            .header(header::COOKIE, &keeper)
            .header(header::ORIGIN, srv.origin())
            .json(&json!({}))
    };
    assert_eq!(request.send().await.unwrap().status(), StatusCode::OK);
    let mut fresh = Vec::new();
    for _ in 0..5 {
        let cookie = srv.login(USERNAME, &password, Some(false)).await;
        assert_eq!(browser_answer(&srv, &cookie).await, StatusCode::OK);
        fresh.push(cookie);
    }
    let out = browsers_out(&srv, &fresh).await;
    let others = session_body(&srv, fresh.last().unwrap()).await["otherBrowsers"].clone();
    assert!(
        out.is_empty(),
        "a browser signed in after the sign-out was thrown out: {out:?} otherBrowsers={others} stored={}",
        stored_browsers(&srv.root)
    );
}

#[tokio::test]
async fn a_remembered_browser_ended_by_sign_out_others_makes_room_first() {
    after_sign_out_others(true, false).await;
}

#[tokio::test]
async fn a_remembered_browser_ended_by_a_new_password_makes_room_first() {
    after_sign_out_others(true, true).await;
}

#[tokio::test]
async fn a_browser_ended_by_sign_out_others_makes_room_first() {
    after_sign_out_others(false, false).await;
}

async fn connect(srv: &InProcessServer, cookie: &str) -> Page {
    let mut upgrade = format!("ws://{}/ws", srv.addr)
        .into_client_request()
        .unwrap();
    upgrade
        .headers_mut()
        .insert("cookie", cookie.parse().unwrap());
    connect_async(upgrade).await.unwrap().0
}

async fn signer_with_open_pages(open: usize) {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    let cookies = fill_browsers(&srv, SESSION_CAP, Some(true)).await;
    let mut pages = Vec::new();
    for cookie in cookies.iter().take(open) {
        pages.push(connect(&srv, cookie).await);
    }
    let reply = srv
        .req(Method::POST, "/api/auth/login")
        .header(header::ORIGIN, srv.origin())
        .json(&json!({"username": USERNAME, "password": PASSWORD, "rememberMe": false}))
        .send()
        .await
        .unwrap();
    let status = reply.status();
    let cookie = extract_cookie(&reply);
    let body = reply.text().await.unwrap();
    assert!(
        cookie.is_some(),
        "a sign-in with {open} pages open answered {status} with {body} and gave no session"
    );
    assert_eq!(browser_answer(&srv, &cookie.unwrap()).await, StatusCode::OK);
}

#[tokio::test]
async fn a_sign_in_with_500_open_pages_keeps_its_place() {
    signer_with_open_pages(SESSION_CAP).await;
}

#[tokio::test]
async fn a_sign_in_with_499_open_pages_keeps_its_place() {
    signer_with_open_pages(SESSION_CAP - 1).await;
}

async fn gone(mut page: Page) {
    page.close(None).await.unwrap();
    while page.next().await.is_some() {}
}

async fn two_pages(keep_one: bool) -> StatusCode {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    let opened = srv.login(USERNAME, PASSWORD, Some(false)).await;
    let first = connect(&srv, &opened).await;
    let second = connect(&srv, &opened).await;
    gone(first).await;
    let _held = if keep_one {
        Some(second)
    } else {
        gone(second).await;
        None
    };
    fill_browsers(&srv, SESSION_CAP - 1, Some(true)).await;
    srv.login(USERNAME, PASSWORD, Some(false)).await;
    browser_answer(&srv, &opened).await
}

#[tokio::test]
async fn a_page_open_now_keeps_its_place_on_a_full_list() {
    assert_eq!(two_pages(true).await, StatusCode::OK);
}

#[tokio::test]
async fn a_page_closed_before_the_sign_in_makes_room() {
    assert_eq!(two_pages(false).await, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_thrown_out_page_is_closed_and_answers_signed_out() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    let cookies = fill_browsers(&srv, SESSION_CAP, Some(false)).await;
    let mut pages = Vec::new();
    for cookie in &cookies {
        pages.push(connect(&srv, cookie).await);
    }
    let signer = srv.login(USERNAME, PASSWORD, Some(false)).await;
    let mut oldest = pages.remove(0);
    match tokio::time::timeout(Duration::from_secs(20), oldest.next()).await {
        Ok(Some(Ok(Message::Close(Some(frame))))) => assert_eq!(u16::from(frame.code), 4001),
        Ok(other) => panic!("the thrown-out page answered {other:?}, not the signed-out close"),
        Err(_) => panic!("the thrown-out page was not closed within 20 s"),
    }
    assert_eq!(session_body(&srv, &signer).await["otherBrowsers"], 499);
    let reply = srv
        .req(Method::GET, "/api/auth/session")
        .header(header::COOKIE, &cookies[0])
        .send()
        .await
        .unwrap();
    assert_eq!(reply.status(), StatusCode::UNAUTHORIZED);
    assert!(reply.headers().get(header::SET_COOKIE).is_none());
    page_is_open(&srv, &mut pages[0], "the next oldest page stays").await;
}

fn state_file(srv: &InProcessServer) -> PathBuf {
    srv.root.join("auth/state.json")
}

const MAX_EPOCH_SIZE: usize = 262_144;

fn write_state(srv: &InProcessServer, epoch: i64) {
    write_private(
        &state_file(srv),
        &json!({"version": 1, "sessionEpoch": epoch}).to_string(),
    );
}

fn read_epoch(srv: &InProcessServer) -> i64 {
    let text = fs::read_to_string(state_file(srv)).unwrap();
    let doc: Value = serde_json::from_str(&text).unwrap();
    doc["sessionEpoch"].as_i64().unwrap()
}

fn unreadable(path: &Path) {
    fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
}

fn readable_again(path: &Path, bytes: &[u8]) {
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(path, bytes).unwrap();
}

fn sealed_bytes(path: &Path) -> Vec<u8> {
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    let bytes = fs::read(path).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
    bytes
}

async fn status_of(srv: &InProcessServer, path: &str, cookie: Option<&str>) -> StatusCode {
    let request = srv.req(Method::GET, path);
    let request = match cookie {
        Some(cookie) => request.header(header::COOKIE, cookie),
        None => request,
    };
    request.send().await.unwrap().status()
}

async fn ws_status(srv: &InProcessServer, path: &str, headers: &[(&str, &str)]) -> u16 {
    let mut request = format!("ws://{}{path}", srv.addr)
        .into_client_request()
        .unwrap();
    for (name, value) in headers {
        request
            .headers_mut()
            .insert(name.parse::<HeaderName>().unwrap(), value.parse().unwrap());
    }
    match connect_async(request).await {
        Ok(_) => 101,
        Err(tokio_tungstenite::tungstenite::Error::Http(response)) => response.status().as_u16(),
        Err(other) => panic!("the socket answered {other}"),
    }
}

async fn get_with(srv: &InProcessServer, path: &str, cookie: &str) -> reqwest::Response {
    srv.req(Method::GET, path)
        .header(header::COOKIE, cookie)
        .send()
        .await
        .unwrap()
}

async fn signed_post(srv: &InProcessServer, path: &str, cookie: &str) -> reqwest::Response {
    srv.req(Method::POST, path)
        .header(header::COOKIE, cookie)
        .header(header::ORIGIN, srv.origin())
        .json(&json!({}))
        .send()
        .await
        .unwrap()
}

fn sessions_bytes(root: &Path) -> Vec<u8> {
    fs::read(root.join("auth/sessions.json")).unwrap()
}

async fn next_close(page: &mut Page) -> Option<u16> {
    match tokio::time::timeout(Duration::from_secs(20), page.next()).await {
        Ok(Some(Ok(Message::Close(Some(frame))))) => Some(u16::from(frame.code)),
        _ => None,
    }
}

fn states_that_are_not_a_state() -> Vec<(&'static str, Vec<u8>)> {
    let mut too_large = b"{\"version\":1,\"sessionEpoch\":1,\"pad\":\"".to_vec();
    too_large.resize(MAX_EPOCH_SIZE + 1, b'a');
    too_large.extend_from_slice(b"\"}");
    vec![
        ("not json", b"not a state".to_vec()),
        (
            "another version",
            br#"{"version":2,"sessionEpoch":1}"#.to_vec(),
        ),
        ("no number", br#"{"version":1}"#.to_vec()),
        ("too large", too_large),
    ]
}

#[tokio::test]
async fn an_unread_epoch_writes_nothing_and_ends_nobody() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    write_state(&srv, 1);
    let first = srv.login(USERNAME, PASSWORD, Some(true)).await;
    let second = srv.login(USERNAME, PASSWORD, Some(false)).await;
    let saved = fs::read(state_file(&srv)).unwrap();
    let records = sessions_bytes(&srv.root);
    unreadable(&state_file(&srv));
    for cookie in [first.as_str(), second.as_str()] {
        let session = get_with(&srv, "/api/auth/session", cookie).await;
        assert_eq!(session.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(read_json(session).await["code"], "auth_unavailable");
        assert_eq!(
            status_of(&srv, "/api/accounts/dashboard", Some(cookie)).await,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(ws_status(&srv, "/ws", &[("cookie", cookie)]).await, 503);
        assert_eq!(
            signed_post(&srv, "/api/auth/sessions/revoke-others", cookie)
                .await
                .status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
        let check = get_with(&srv, "/api/auth/check", cookie).await;
        assert!(check.headers().get(header::SET_COOKIE).is_none());
        assert_eq!(read_json(check).await["authenticated"], json!(false));
    }
    assert_eq!(srv.downstream_hits.load(Ordering::SeqCst), 0);
    assert_eq!(sessions_bytes(&srv.root), records);
    assert_eq!(sealed_bytes(&state_file(&srv)), saved);

    readable_again(&state_file(&srv), &saved);
    for cookie in [first.as_str(), second.as_str()] {
        assert_eq!(
            status_of(&srv, "/api/auth/session", Some(cookie)).await,
            StatusCode::OK,
            "the same browser is signed in once the epoch reads"
        );
    }
}

#[tokio::test]
async fn the_check_says_it_could_not_check_and_the_browser_is_not_signed_out() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    write_state(&srv, 1);
    let kept = srv.login(USERNAME, PASSWORD, Some(true)).await;
    let records = sessions_bytes(&srv.root);
    unreadable(&state_file(&srv));

    let check = get_with(&srv, "/api/auth/check", &kept).await;
    assert_eq!(check.status(), StatusCode::OK);
    assert!(check.headers().get(header::SET_COOKIE).is_none());
    let body = read_json(check).await;
    assert_eq!(
        body["authenticated"],
        json!(false),
        "a record says nothing while the epoch cannot be read"
    );
    assert_eq!(
        body["signedOutReason"],
        json!("unchecked"),
        "the page is told that nobody could check the browser"
    );
    assert_eq!(
        sessions_bytes(&srv.root),
        records,
        "the record of a browser nobody could check is left as it is"
    );
}

#[tokio::test]
async fn a_request_while_the_epoch_cannot_be_read_is_refused_and_the_browser_stays() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    write_state(&srv, 1);
    let cookie = srv.login(USERNAME, PASSWORD, Some(true)).await;
    assert_eq!(
        status_of(&srv, "/api/auth/session", Some(&cookie)).await,
        StatusCode::OK
    );

    let saved = fs::read(state_file(&srv)).unwrap();
    unreadable(&state_file(&srv));

    let refused = get_with(&srv, "/api/auth/session", &cookie).await;
    let status = refused.status();
    let body = read_json(refused).await;

    readable_again(&state_file(&srv), &saved);
    assert_eq!(
        status_of(&srv, "/api/auth/session", Some(&cookie)).await,
        StatusCode::OK,
        "the next request, once the epoch reads again, signs the same browser in as before"
    );
    assert_eq!(
        status,
        StatusCode::SERVICE_UNAVAILABLE,
        "an answer that needs a signed-in browser is refused while sign-in cannot be checked"
    );
    assert_eq!(body["code"], "auth_unavailable");
}

#[tokio::test]
async fn a_device_token_beside_a_kept_record_is_served_while_the_epoch_cannot_be_read() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    write_state(&srv, 1);
    let kept = srv.login(USERNAME, PASSWORD, Some(true)).await;
    let pair = srv
        .req(Method::POST, "/api/auth/devices/pair")
        .json(&json!({
            "username": USERNAME,
            "password": PASSWORD,
            "deviceName": "Desk",
            "platform": "windows"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(pair.status(), StatusCode::CREATED);
    let token = read_json(pair).await["token"].as_str().unwrap().to_owned();

    let seen = srv
        .req(Method::GET, "/api/auth/devices/me")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::COOKIE, &kept)
        .send()
        .await
        .unwrap();
    assert_eq!(seen.status(), StatusCode::OK);

    unreadable(&state_file(&srv));
    let served = srv
        .req(Method::GET, "/api/auth/devices/me")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::COOKIE, &kept)
        .send()
        .await
        .unwrap();
    assert_eq!(
        served.status(),
        StatusCode::OK,
        "a device token with a kept record beside it is served as on live"
    );
}

#[tokio::test]
async fn the_socket_keeps_its_404_and_403_and_refuses_503_while_the_epoch_cannot_be_read() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    write_state(&srv, 1);
    let kept = srv.login(USERNAME, PASSWORD, Some(true)).await;
    assert_eq!(ws_status(&srv, "/ws", &[("cookie", &kept)]).await, 101);

    unreadable(&state_file(&srv));
    assert_eq!(ws_status(&srv, "/not-ws", &[("cookie", &kept)]).await, 404);
    assert_eq!(
        ws_status(
            &srv,
            "/ws",
            &[("cookie", &kept), ("origin", "https://elsewhere.example")]
        )
        .await,
        403
    );
    assert_eq!(ws_status(&srv, "/ws", &[("cookie", &kept)]).await, 503);
}

#[tokio::test]
async fn a_page_stays_open_through_one_unreadable_config() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    write_state(&srv, 1);
    let cookie = srv.login(USERNAME, PASSWORD, Some(true)).await;
    let mut page = open_page(&srv, &cookie).await;

    let config = srv.root.join("config.yaml");
    let saved = fs::read(&config).unwrap();
    write_private(&config, "dashboard_auth: [not closed\n");
    tokio::time::sleep(Duration::from_millis(250)).await;

    srv.auth.events().publish(DashboardEvent::StatusChanged {});
    match tokio::time::timeout(Duration::from_millis(1200), page.next()).await {
        Err(_) => {}
        Ok(other) => {
            panic!("the page was closed or answered while the config could not be read: {other:?}")
        }
    }

    write_private(&config, std::str::from_utf8(&saved).unwrap());
    page_is_open(
        &srv,
        &mut page,
        "the same page is served again once the config reads",
    )
    .await;
}

#[tokio::test]
async fn a_config_that_says_the_sign_in_changed_closes_the_page() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    write_state(&srv, 1);
    let cookie = srv.login(USERNAME, PASSWORD, Some(true)).await;
    let mut page = open_page(&srv, &cookie).await;

    let mut doc = configured_auth_doc(None);
    doc["dashboard_auth"]["password_hash"] =
        json!(bcrypt::hash("fixture-dashboard-password-2-Longer!", 4).unwrap());
    write_config(&srv.root, &doc);

    srv.auth.events().publish(DashboardEvent::StatusChanged {});
    match tokio::time::timeout(Duration::from_secs(20), page.next()).await {
        Ok(Some(Ok(Message::Close(Some(frame))))) => {
            assert_eq!(
                u16::from(frame.code),
                4001,
                "the page is closed as signed out when the config says the sign-in changed"
            )
        }
        Ok(other) => panic!("the page answered {other:?}, not the signed-out close"),
        Err(_) => panic!("the page was not closed within 20 s after the config changed"),
    }
}

#[tokio::test]
async fn a_page_stays_open_while_the_epoch_cannot_be_read() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    write_state(&srv, 1);
    let cookie = srv.login(USERNAME, PASSWORD, Some(true)).await;
    let mut page = open_page(&srv, &cookie).await;

    let saved = fs::read(state_file(&srv)).unwrap();
    unreadable(&state_file(&srv));
    srv.auth.events().publish(DashboardEvent::StatusChanged {});
    match tokio::time::timeout(Duration::from_millis(900), page.next()).await {
        Err(_) => {}
        Ok(other) => {
            panic!("the page was closed or answered while the epoch could not be read: {other:?}")
        }
    }

    readable_again(&state_file(&srv), &saved);
    page_is_open(
        &srv,
        &mut page,
        "the same page is served again once the epoch reads",
    )
    .await;
}

#[tokio::test]
async fn another_epoch_still_ends_the_browser_for_good() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    write_state(&srv, 1);
    let first = srv.login(USERNAME, PASSWORD, Some(true)).await;
    let second = srv.login(USERNAME, PASSWORD, Some(true)).await;

    let reply = signed_post(&srv, "/api/auth/sessions/revoke-others", &second).await;
    assert_eq!(reply.status(), StatusCode::OK);
    let renewed = extract_cookie(&reply).expect("the browser that asked keeps a session");
    assert_eq!(
        status_of(&srv, "/api/auth/session", Some(&first)).await,
        StatusCode::UNAUTHORIZED,
        "sign out other browsers still signs the other browser out"
    );
    assert_eq!(
        status_of(&srv, "/api/auth/session", Some(&renewed)).await,
        StatusCode::OK
    );

    let mine = read_epoch(&srv);
    write_state(&srv, mine + 1);
    assert_eq!(
        status_of(&srv, "/api/auth/session", Some(&renewed)).await,
        StatusCode::UNAUTHORIZED,
        "a readable epoch that is another one still ends the browser for good"
    );
    write_state(&srv, mine);
    assert_eq!(
        status_of(&srv, "/api/auth/session", Some(&renewed)).await,
        StatusCode::UNAUTHORIZED,
        "the browser stays ended once the old epoch is put back"
    );
}

#[tokio::test]
async fn a_readable_other_epoch_ends_the_browser_and_it_stays_ended() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    write_state(&srv, 1);
    let cookie = srv.login(USERNAME, PASSWORD, Some(true)).await;
    write_state(&srv, 2);
    let ended = get_with(&srv, "/api/auth/session", &cookie).await;
    assert_eq!(ended.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(read_json(ended).await["code"], "session_revoked");
    write_state(&srv, 1);
    assert_eq!(
        status_of(&srv, "/api/auth/session", Some(&cookie)).await,
        StatusCode::UNAUTHORIZED,
        "a sign-out that was recorded does not come back with the old epoch"
    );
}

#[tokio::test]
async fn a_browser_a_damaged_file_signed_out_signs_in_again_and_is_served() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    write_state(&srv, 1);
    let kept = srv.login(USERNAME, PASSWORD, Some(true)).await;
    assert_eq!(
        status_of(&srv, "/api/auth/session", Some(&kept)).await,
        StatusCode::OK
    );

    fs::write(state_file(&srv), b"not a state").unwrap();
    assert_eq!(
        status_of(&srv, "/api/auth/session", Some(&kept)).await,
        StatusCode::UNAUTHORIZED,
        "the browser a damaged file cannot vouch for is signed out"
    );

    let fresh = srv
        .req(Method::POST, "/api/auth/login")
        .header(header::COOKIE, &kept)
        .header(header::ORIGIN, srv.origin())
        .json(&json!({
            "username": USERNAME,
            "password": PASSWORD,
            "rememberMe": true
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        fresh.status(),
        StatusCode::OK,
        "the browser that was signed out signs in again and is answered"
    );
    let renewed = extract_cookie(&fresh).expect("the sign-in answers with a session");
    assert_eq!(
        status_of(&srv, "/api/auth/session", Some(&renewed)).await,
        StatusCode::OK,
        "the browser the sign-in answered is served"
    );
    let repaired: Value =
        serde_json::from_str(&fs::read_to_string(state_file(&srv)).unwrap()).unwrap();
    assert_eq!(repaired["version"], json!(1), "the file is a state again");
}

#[tokio::test]
async fn a_damaged_state_file_ends_the_browser_and_is_repaired_at_once() {
    let mut shapes = states_that_are_not_a_state();
    let state = || br#"{"version":1,"sessionEpoch":1}"#.to_vec();
    shapes.push(("the wrong mode", state()));
    shapes.push(("a link", state()));

    for (shape, bytes) in shapes {
        let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
        write_state(&srv, 1);
        let cookie = srv.login(USERNAME, PASSWORD, Some(true)).await;
        let before = read_epoch(&srv);
        match shape {
            "a link" => {
                let other = srv.root.join("auth/state-copy.json");
                fs::write(&other, &bytes).unwrap();
                fs::set_permissions(&other, fs::Permissions::from_mode(0o600)).unwrap();
                fs::remove_file(state_file(&srv)).unwrap();
                std::os::unix::fs::symlink(&other, state_file(&srv)).unwrap();
            }
            "the wrong mode" => {
                fs::write(state_file(&srv), &bytes).unwrap();
                fs::set_permissions(state_file(&srv), fs::Permissions::from_mode(0o644)).unwrap();
            }
            _ => fs::write(state_file(&srv), &bytes).unwrap(),
        }

        let ended = get_with(&srv, "/api/auth/session", &cookie).await;
        assert_eq!(
            ended.status(),
            StatusCode::UNAUTHORIZED,
            "{shape}: a damaged file ends the browser it cannot vouch for"
        );
        assert_eq!(
            read_json(ended).await["code"],
            "session_revoked",
            "{shape}: the browser is told it was signed out"
        );
        let repaired = read_epoch(&srv);
        assert_ne!(
            repaired, before,
            "{shape}: the file is repaired at once with a new epoch"
        );
        let written = fs::read(state_file(&srv)).unwrap();
        assert_eq!(
            status_of(&srv, "/api/auth/session", Some(&cookie)).await,
            StatusCode::UNAUTHORIZED,
            "{shape}: the browser stays ended"
        );
        assert_eq!(
            fs::read(state_file(&srv)).unwrap(),
            written,
            "{shape}: a second request writes nothing more"
        );
    }
}

#[tokio::test]
async fn a_damaged_state_file_closes_the_open_page_as_signed_out() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    write_state(&srv, 1);
    let cookie = srv.login(USERNAME, PASSWORD, Some(true)).await;
    let mut page = open_page(&srv, &cookie).await;

    fs::write(state_file(&srv), b"not a state").unwrap();
    srv.auth.events().publish(DashboardEvent::StatusChanged {});
    assert_eq!(
        next_close(&mut page).await,
        Some(4001),
        "the page is closed as signed out when the state file is damaged"
    );
    assert!(
        serde_json::from_str::<Value>(&fs::read_to_string(state_file(&srv)).unwrap()).is_ok(),
        "the file reads again after the page's check repaired it"
    );
}

#[tokio::test]
async fn a_credential_that_was_not_read_ends_nobody_and_is_right_again() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    write_state(&srv, 1);
    let cookie = srv.login(USERNAME, PASSWORD, Some(true)).await;
    let stamp_file = srv.root.join("auth/credential.json");
    let stamp = fs::read(&stamp_file).unwrap();
    let config = fs::read(srv.root.join("config.yaml")).unwrap();

    let mut other = configured_auth_doc(None);
    other["dashboard_auth"]["password_hash"] =
        json!(bcrypt::hash("fixture-dashboard-password-2-Longer!", 4).unwrap());
    write_config(&srv.root, &other);
    unreadable(&stamp_file);

    let records = sessions_bytes(&srv.root);
    let epoch = read_epoch(&srv);
    let refused = get_with(&srv, "/api/auth/session", &cookie).await;
    assert_eq!(
        refused.status(),
        StatusCode::SERVICE_UNAVAILABLE,
        "a digest that was not read means the browser was not checked"
    );
    assert_eq!(read_json(refused).await["code"], "auth_unavailable");
    assert_eq!(
        sessions_bytes(&srv.root),
        records,
        "nobody is written down as signed out because a digest failed to read"
    );
    assert_eq!(read_epoch(&srv), epoch, "the epoch is not bumped for it");

    readable_again(&stamp_file, &stamp);
    write_private(
        &srv.root.join("config.yaml"),
        std::str::from_utf8(&config).unwrap(),
    );
    assert_eq!(
        status_of(&srv, "/api/auth/session", Some(&cookie)).await,
        StatusCode::OK,
        "the same browser is signed in once the digest reads again"
    );
}

#[tokio::test]
async fn another_credential_still_ends_every_browser_for_good() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    write_state(&srv, 1);
    let cookie = srv.login(USERNAME, PASSWORD, Some(true)).await;

    let mut doc = configured_auth_doc(None);
    doc["dashboard_auth"]["password_hash"] =
        json!(bcrypt::hash("fixture-dashboard-password-2-Longer!", 4).unwrap());
    write_config(&srv.root, &doc);

    assert_eq!(
        status_of(&srv, "/api/auth/session", Some(&cookie)).await,
        StatusCode::UNAUTHORIZED,
        "another credential ends the browsers that were signed in under the old one"
    );
    assert_eq!(
        status_of(&srv, "/api/auth/session", Some(&cookie)).await,
        StatusCode::UNAUTHORIZED,
        "and it stays ended"
    );
}

const OTHER_PASSWORD: &str = "fixture-dashboard-password-2-Longer!";

async fn sign_in(srv: &InProcessServer, password: &str) -> (StatusCode, Option<String>) {
    let answer = srv
        .req(Method::POST, "/api/auth/login")
        .header(header::ORIGIN, srv.origin())
        .json(&json!({"username": USERNAME, "password": password, "rememberMe": true}))
        .send()
        .await
        .unwrap();
    (answer.status(), extract_cookie(&answer))
}

async fn served_status(srv: &InProcessServer, cookie: Option<&String>) -> Option<StatusCode> {
    let cookie = cookie?;
    Some(
        srv.req(Method::GET, "/api/auth/session")
            .header(header::COOKIE, cookie)
            .send()
            .await
            .unwrap()
            .status(),
    )
}

fn another_password(root: &Path) {
    let mut doc = configured_auth_doc(None);
    doc["dashboard_auth"]["password_hash"] = json!(bcrypt::hash(OTHER_PASSWORD, 4).unwrap());
    write_config(root, &doc);
}

#[tokio::test]
async fn a_sign_in_repairs_a_state_file_nobody_can_read() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    write_state(&srv, 1);
    unreadable(&state_file(&srv));
    let (status, cookie) = sign_in(&srv, PASSWORD).await;
    let after = served_status(&srv, cookie.as_ref()).await;
    assert_eq!(
        (status, after),
        (StatusCode::OK, Some(StatusCode::OK)),
        "the right password is the way out of a state file nobody can read"
    );
    assert!(read_epoch(&srv) >= 1, "the sign-in wrote a state file");
}

#[tokio::test]
async fn a_sign_in_repairs_a_digest_nobody_can_read() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    write_state(&srv, 1);
    let first = sign_in(&srv, PASSWORD).await;
    assert_eq!(first.0, StatusCode::OK);
    another_password(&srv.root);
    unreadable(&srv.root.join("auth/credential.json"));
    let (status, cookie) = sign_in(&srv, OTHER_PASSWORD).await;
    let after = served_status(&srv, cookie.as_ref()).await;
    let again = served_status(&srv, cookie.as_ref()).await;
    assert_eq!(
        (status, after, again),
        (StatusCode::OK, Some(StatusCode::OK), Some(StatusCode::OK)),
        "the new password is the way out of a digest nobody can read"
    );
    assert!(
        serde_json::from_slice::<Value>(&fs::read(srv.root.join("auth/credential.json")).unwrap())
            .is_ok(),
        "the sign-in wrote the digest"
    );
}

#[tokio::test]
async fn a_sign_in_with_files_that_read_is_served() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    write_state(&srv, 1);
    assert_eq!(sign_in(&srv, PASSWORD).await.0, StatusCode::OK);
    another_password(&srv.root);
    let (status, cookie) = sign_in(&srv, OTHER_PASSWORD).await;
    let after = served_status(&srv, cookie.as_ref()).await;
    assert_eq!((status, after), (StatusCode::OK, Some(StatusCode::OK)));
}

#[tokio::test]
async fn a_sign_in_that_settles_a_digest_ends_the_browsers_of_the_old_password() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    write_state(&srv, 1);
    let old = srv.login(USERNAME, PASSWORD, Some(true)).await;
    assert_eq!(
        status_of(&srv, "/api/auth/session", Some(&old)).await,
        StatusCode::OK
    );
    another_password(&srv.root);
    unreadable(&srv.root.join("auth/credential.json"));

    let (status, cookie) = sign_in(&srv, OTHER_PASSWORD).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        status_of(&srv, "/api/auth/session", Some(&old)).await,
        StatusCode::UNAUTHORIZED,
        "the browser of the old password is ended by the sign-in that settles the digest"
    );
    assert_eq!(
        served_status(&srv, cookie.as_ref()).await,
        Some(StatusCode::OK)
    );
}

#[tokio::test]
async fn a_second_sign_in_with_files_that_read_ends_nobody() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    write_state(&srv, 1);
    let first = srv.login(USERNAME, PASSWORD, Some(true)).await;
    let (status, second) = sign_in(&srv, PASSWORD).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        status_of(&srv, "/api/auth/session", Some(&first)).await,
        StatusCode::OK,
        "a sign-in nobody had to repair anything for ends nobody"
    );
    assert_eq!(
        served_status(&srv, second.as_ref()).await,
        Some(StatusCode::OK)
    );
}

#[tokio::test]
async fn the_dashboard_starts_with_a_digest_nobody_can_read() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    write_state(&srv, 1);
    let cookie = srv.login(USERNAME, PASSWORD, Some(true)).await;
    let (_keep, root) = srv.stop_and_keep_root().await;
    unreadable(&root.join("auth/credential.json"));
    let srv = InProcessServer::reopen(root.clone()).await;

    let refused = get_with(&srv, "/api/auth/session", &cookie).await;
    assert_eq!(
        refused.status(),
        StatusCode::SERVICE_UNAVAILABLE,
        "the dashboard starts, and a kept browser is told nobody could check it"
    );
    assert_eq!(read_json(refused).await["code"], "auth_unavailable");
    let check = get_with(&srv, "/api/auth/check", &cookie).await;
    assert_eq!(
        read_json(check).await["signedOutReason"],
        json!("unchecked")
    );

    fs::set_permissions(
        root.join("auth/credential.json"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    assert_eq!(
        status_of(&srv, "/api/auth/session", Some(&cookie)).await,
        StatusCode::OK,
        "the same browser is served once the digest reads"
    );
}

#[tokio::test]
async fn the_dashboard_starts_with_a_digest_nobody_can_read_and_a_sign_in_repairs_it() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    write_state(&srv, 1);
    srv.login(USERNAME, PASSWORD, Some(true)).await;
    let (_keep, root) = srv.stop_and_keep_root().await;
    unreadable(&root.join("auth/credential.json"));
    let srv = InProcessServer::reopen(root.clone()).await;

    let (status, cookie) = sign_in(&srv, PASSWORD).await;
    assert_eq!(
        (status, served_status(&srv, cookie.as_ref()).await),
        (StatusCode::OK, Some(StatusCode::OK)),
        "a sign-in settles a digest the dashboard could not read at start"
    );
    assert!(
        serde_json::from_slice::<Value>(&fs::read(root.join("auth/credential.json")).unwrap())
            .is_ok(),
        "the file reads again"
    );
}

#[tokio::test]
async fn a_state_file_that_is_a_link_is_ended_and_replaced() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    write_state(&srv, 1);
    let cookie = srv.login(USERNAME, PASSWORD, Some(true)).await;
    let target = srv.root.join("auth/state-target.json");
    fs::write(&target, br#"{"version":7}"#).unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
    let kept = fs::read(&target).unwrap();
    fs::remove_file(state_file(&srv)).unwrap();
    std::os::unix::fs::symlink(&target, state_file(&srv)).unwrap();

    let ended = get_with(&srv, "/api/auth/session", &cookie).await;
    assert_eq!(
        ended.status(),
        StatusCode::UNAUTHORIZED,
        "a state file that is a link is damaged like any other"
    );
    assert_eq!(read_json(ended).await["code"], "session_revoked");
    assert!(
        !fs::symlink_metadata(state_file(&srv))
            .unwrap()
            .file_type()
            .is_symlink(),
        "the link is replaced by a state file"
    );
    assert!(read_epoch(&srv) >= 1, "the file reads again");
    assert_eq!(
        fs::read(&target).unwrap(),
        kept,
        "the link's target is left as it was"
    );
}

#[tokio::test]
async fn a_digest_that_is_a_link_is_ended_and_replaced() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    write_state(&srv, 1);
    let cookie = srv.login(USERNAME, PASSWORD, Some(true)).await;
    another_password(&srv.root);
    let stamp_file = srv.root.join("auth/credential.json");
    let target = srv.root.join("auth/credential-target.json");
    fs::write(&target, b"{}").unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
    let kept = fs::read(&target).unwrap();
    fs::remove_file(&stamp_file).unwrap();
    std::os::unix::fs::symlink(&target, &stamp_file).unwrap();

    assert_eq!(
        status_of(&srv, "/api/auth/session", Some(&cookie)).await,
        StatusCode::UNAUTHORIZED,
        "a digest that is a link is damaged like any other, and the browser is ended"
    );
    assert!(
        !fs::symlink_metadata(&stamp_file)
            .unwrap()
            .file_type()
            .is_symlink(),
        "the link is replaced by a digest"
    );
    assert!(
        serde_json::from_slice::<Value>(&fs::read(&stamp_file).unwrap()).is_ok(),
        "the digest reads again"
    );
    assert_eq!(
        fs::read(&target).unwrap(),
        kept,
        "the link's target is left as it was"
    );
    let (status, fresh) = sign_in(&srv, OTHER_PASSWORD).await;
    assert_eq!(
        (status, served_status(&srv, fresh.as_ref()).await),
        (StatusCode::OK, Some(StatusCode::OK))
    );
}

async fn page_message(srv: &InProcessServer, page: &mut Page) -> String {
    srv.auth.events().publish(DashboardEvent::StatusChanged {});
    match tokio::time::timeout(Duration::from_millis(1500), page.next()).await {
        Err(_) => "silent".into(),
        Ok(Some(Ok(Message::Text(_)))) => "event".into(),
        Ok(Some(Ok(Message::Close(Some(frame))))) => format!("close {}", u16::from(frame.code)),
        Ok(_) => "gone".into(),
    }
}

#[tokio::test]
async fn a_page_of_an_unread_digest_gets_nothing_and_stays() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    write_state(&srv, 1);
    let cookie = srv.login(USERNAME, PASSWORD, Some(true)).await;
    let mut page = open_page(&srv, &cookie).await;
    let config = fs::read(srv.root.join("config.yaml")).unwrap();
    let stamp = fs::read(srv.root.join("auth/credential.json")).unwrap();
    another_password(&srv.root);
    unreadable(&srv.root.join("auth/credential.json"));

    assert_eq!(
        page_message(&srv, &mut page).await,
        "silent",
        "the page of a digest nobody could read is served nothing"
    );

    write_private(
        &srv.root.join("config.yaml"),
        std::str::from_utf8(&config).unwrap(),
    );
    readable_again(&srv.root.join("auth/credential.json"), &stamp);
    assert_eq!(
        page_message(&srv, &mut page).await,
        "event",
        "the same page is served again once the digest reads"
    );
}

#[tokio::test]
async fn the_page_of_the_old_password_is_closed_by_the_sign_in_that_settles_it() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    write_state(&srv, 1);
    let old = srv.login(USERNAME, PASSWORD, Some(true)).await;
    let mut page = open_page(&srv, &old).await;
    another_password(&srv.root);
    unreadable(&srv.root.join("auth/credential.json"));

    assert_eq!(page_message(&srv, &mut page).await, "silent");
    let (status, fresh) = sign_in(&srv, OTHER_PASSWORD).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        page_message(&srv, &mut page).await,
        "close 4001",
        "the page of the old password is closed by the sign-in that settles the digest"
    );
    assert_eq!(
        served_status(&srv, fresh.as_ref()).await,
        Some(StatusCode::OK)
    );
}

#[tokio::test]
async fn a_deleted_digest_after_a_password_change_ends_the_browser_of_the_old_password() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    write_state(&srv, 1);
    let old = srv.login(USERNAME, PASSWORD, Some(true)).await;
    another_password(&srv.root);
    let stamp_file = srv.root.join("auth/credential.json");
    unreadable(&stamp_file);
    assert_eq!(
        status_of(&srv, "/api/auth/session", Some(&old)).await,
        StatusCode::SERVICE_UNAVAILABLE,
        "the digest could not be read this once"
    );
    fs::remove_file(&stamp_file).unwrap();
    assert_eq!(
        status_of(&srv, "/api/auth/session", Some(&old)).await,
        StatusCode::UNAUTHORIZED,
        "a digest that was not read and is then missing is not a new installation"
    );
}

#[tokio::test]
async fn a_digest_that_is_missing_at_start_ends_nobody() {
    let srv = InProcessServer::start_with_doc(configured_auth_doc(None)).await;
    write_state(&srv, 1);
    let cookie = srv.login(USERNAME, PASSWORD, Some(true)).await;
    let (_keep, root) = srv.stop_and_keep_root().await;
    fs::remove_file(root.join("auth/credential.json")).unwrap();
    let srv = InProcessServer::reopen(root.clone()).await;
    assert_eq!(
        status_of(&srv, "/api/auth/session", Some(&cookie)).await,
        StatusCode::OK,
        "a first start without a digest signs nobody out"
    );
    assert!(
        serde_json::from_slice::<Value>(&fs::read(root.join("auth/credential.json")).unwrap())
            .is_ok(),
        "the start writes the digest"
    );
}
