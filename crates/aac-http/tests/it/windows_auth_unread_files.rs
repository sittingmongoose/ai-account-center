use aac_http::public_auth::{DashboardAuth, HubCache};
use axum::Router;
use reqwest::{Client, Method, header};
use serde_json::{Value, json};
use std::{
    fs,
    net::SocketAddr,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Command,
};

const PASSWORD: &str = "fixture-dashboard-password-1";
const OTHER: &str = "fixture-dashboard-password-2-Longer!";
const USERNAME: &str = "fixture-admin";

fn config(root: &Path, password: &str) {
    let doc = json!({"version": 2, "dashboard_auth": {"enabled": true, "username": USERNAME,
        "password_hash": bcrypt::hash(password, 4).unwrap()}});
    fs::write(
        root.join("config.yaml"),
        serde_yaml::to_string(&doc).unwrap(),
    )
    .unwrap();
}

struct Server {
    base: String,
    handle: tokio::task::JoinHandle<()>,
    _auth: DashboardAuth,
}

async fn start(root: &Path) -> Server {
    let auth = DashboardAuth::open(root.to_path_buf()).expect("open");
    let router = auth.protect(auth.mount_edges(Router::new(), HubCache::default(), None));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let handle = tokio::spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    Server {
        base,
        handle,
        _auth: auth,
    }
}

async fn stop(server: Server) {
    server.handle.abort();
    let _ = server.handle.await;
}

async fn sign_in(server: &Server, password: &str) -> (u16, Option<String>) {
    let answer = Client::new()
        .post(format!("{}/api/auth/login", server.base))
        .header(header::ORIGIN, &server.base)
        .header(header::CONTENT_TYPE, "application/json")
        .body(json!({"username": USERNAME, "password": password, "rememberMe": true}).to_string())
        .send()
        .await
        .unwrap();
    let cookie = answer
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.split(';').next().unwrap().to_owned());
    (answer.status().as_u16(), cookie)
}

async fn served(server: &Server, cookie: &Option<String>) -> u16 {
    let Some(cookie) = cookie else { return 0 };
    Client::new()
        .request(Method::GET, format!("{}/api/auth/session", server.base))
        .header(header::COOKIE, cookie)
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

async fn kept() -> (tempfile::TempDir, PathBuf, Server, Option<String>) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    config(&root, PASSWORD);
    let server = start(&root).await;
    fs::write(
        root.join("auth/state.json"),
        r#"{"version":1,"sessionEpoch":1}"#,
    )
    .unwrap();
    let cookie = sign_in(&server, PASSWORD).await.1;
    assert_eq!(served(&server, &cookie).await, 200);
    (dir, root, server, cookie)
}

fn hold(path: &Path) -> fs::File {
    fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(path)
        .unwrap()
}

fn icacls(path: &Path, words: &[&str]) {
    let out = Command::new("icacls")
        .arg(path)
        .args(words)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "icacls: {}",
        String::from_utf8_lossy(&out.stdout)
    );
}

fn deny_read(path: &Path) {
    let who = std::env::var("USERNAME").unwrap();
    icacls(path, &["/deny", &format!("{who}:(RD)")]);
}

fn allow_read(path: &Path) {
    let who = std::env::var("USERNAME").unwrap();
    icacls(path, &["/remove:d", &who]);
}

#[tokio::test]
async fn a_held_state_file_refuses_503_and_the_same_cookie_returns() {
    let (_dir, root, server, cookie) = kept().await;
    let records = fs::read(root.join("auth/sessions.json")).unwrap();
    let held = hold(&root.join("auth/state.json"));
    let during = served(&server, &cookie).await;
    drop(held);
    let after = served(&server, &cookie).await;
    let unchanged = fs::read(root.join("auth/sessions.json")).unwrap() == records;
    assert_eq!(
        (during, after, unchanged),
        (503, 200, true),
        "a state file another program holds open is not read, and nothing is written"
    );
}

#[tokio::test]
async fn a_damaged_state_file_is_401_and_is_repaired() {
    let (_dir, root, server, cookie) = kept().await;
    fs::write(root.join("auth/state.json"), "junk").unwrap();
    let answered = served(&server, &cookie).await;
    let repaired =
        serde_json::from_slice::<Value>(&fs::read(root.join("auth/state.json")).unwrap()).is_ok();
    assert_eq!(
        (answered, repaired),
        (401, true),
        "a damaged state file ends the browser and is repaired at once"
    );
}

#[tokio::test]
async fn the_right_password_repairs_a_state_file_the_account_may_not_read() {
    let (_dir, root, server, cookie) = kept().await;
    deny_read(&root.join("auth/state.json"));
    let during = served(&server, &cookie).await;
    let (status, fresh) = sign_in(&server, PASSWORD).await;
    let after = (served(&server, &fresh).await, served(&server, &fresh).await);
    allow_read(&root.join("auth/state.json"));
    assert_eq!(
        (during, status, after),
        (503, 200, (200, 200)),
        "a state file the account may not read is not read, and the right password repairs it"
    );
}

#[tokio::test]
async fn the_right_password_repairs_a_digest_the_account_may_not_read() {
    let (_dir, root, server, old) = kept().await;
    config(&root, OTHER);
    deny_read(&root.join("auth/credential.json"));
    let during = served(&server, &old).await;
    let (status, fresh) = sign_in(&server, OTHER).await;
    let after = (served(&server, &fresh).await, served(&server, &fresh).await);
    let was = served(&server, &old).await;
    allow_read(&root.join("auth/credential.json"));
    assert_eq!(
        (during, status, after, was),
        (503, 200, (200, 200), 401),
        "a digest the account may not read is not read, the new password repairs it, and the old password's browser is ended"
    );
}

#[tokio::test]
async fn the_dashboard_starts_with_both_files_held_and_serves_them_again() {
    let (_dir, root, server, cookie) = kept().await;
    stop(server).await;
    let held = (
        hold(&root.join("auth/state.json")),
        hold(&root.join("auth/credential.json")),
    );
    let server = start(&root).await;
    let during = served(&server, &cookie).await;
    drop(held);
    let after = served(&server, &cookie).await;
    assert_eq!(
        (during, after),
        (503, 200),
        "the dashboard starts with both files held, and serves the same browser once they read"
    );
}
