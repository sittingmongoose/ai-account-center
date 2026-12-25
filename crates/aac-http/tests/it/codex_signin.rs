#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used)]

use aac_files::codex_registry;
use base64::Engine;
use futures_util::StreamExt;
use reqwest::{Client, StatusCode, header};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, Read},
    net::{Ipv4Addr, TcpListener},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
    sync::oneshot,
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

const LIMIT: Duration = Duration::from_secs(90);
const USERNAME: &str = "fixture";
const PASSWORD: &str = "fixture-password";
const ACCOUNT: &str = "account-work";
const EMAIL: &str = "work@example.test";
const BLOCKED_PROXY: &str = "http://127.0.0.1:9";

const CODEX: &str = r#"#!/bin/sh
case " $* " in *" login "*) ;; *) exit 1 ;; esac
exec 9>"$HOME/alive"
printf '%s\n' '1. Open this link' '   https://auth.openai.com/codex/device' \
    '2. Enter this one-time code' '   ABCD-12345'
read -r answer <"$HOME/approve"
cat "$HOME/issued.json" >"$CODEX_HOME/auth.json"
"#;

const MUSE: &str = r#"#!/bin/sh
exec 9>"$HOME/alive"
printf '%s\n' 'Open https://auth.meta.com/device and enter' 'ABCD-12345'
read -r answer <"$HOME/approve"
"#;

const SSH: &str = r#"#!/usr/bin/python3
import os, subprocess, sys, threading
if '-G' in sys.argv[1:]:
    sys.exit(0)
remote = subprocess.Popen(
    ['/bin/sh', '-c', sys.argv[-1]], env=ENVIRONMENT, start_new_session=True,
    stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
discards = []

def send():
    while True:
        chunk = os.read(0, 65536)
        if not chunk:
            break
        if b'"action":"discard"' in chunk:
            discards.append(True)
        try:
            remote.stdin.write(chunk)
            remote.stdin.flush()
        except OSError:
            break
    try:
        remote.stdin.close()
    except OSError:
        pass

def copy(source, target):
    while True:
        chunk = os.read(source.fileno(), 65536)
        if not chunk:
            return
        try:
            while chunk:
                chunk = chunk[os.write(target, chunk):]
        except OSError:
            return

threading.Thread(target=send, daemon=True).start()
outputs = [threading.Thread(target=copy, args=(remote.stdout, 1)),
           threading.Thread(target=copy, args=(remote.stderr, 2))]
for output in outputs:
    output.start()
for output in outputs:
    output.join()
status = remote.wait()
if discards:
    with open(DISCARDED, 'w') as log:
        log.write('discarded\n')
sys.exit(status)
"#;

#[derive(Clone, Copy, PartialEq, Eq)]
enum LoginOn {
    TheDashboardsComputer,
    AnotherComputer,
}

fn folder(path: &Path) {
    fs::create_dir_all(path).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

fn private(path: &Path, text: &str) {
    folder(path.parent().unwrap());
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

fn program(path: &Path, text: &str) {
    folder(path.parent().unwrap());
    aac_test_support::write_executable(path, text, 0o700).unwrap();
}

fn fifo(path: &Path) {
    let made = std::process::Command::new("/usr/bin/mkfifo")
        .arg(path)
        .status()
        .unwrap();
    assert!(made.success());
}

fn login(refresh: &str) -> String {
    let jwt = |claims: &Value| {
        format!(
            "e30.{}.c2ln",
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claims.to_string())
        )
    };
    let claims = json!({"email": EMAIL,
        "https://api.openai.com/auth": {"chatgpt_account_id": ACCOUNT}});
    json!({"auth_mode": "chatgpt", "last_refresh": "2026-12-14T00:00:00Z", "tokens": {
        "id_token": jwt(&claims), "access_token": jwt(&claims),
        "refresh_token": refresh, "account_id": ACCOUNT}})
    .to_string()
}

fn end_of_the_program_holding(path: &Path) -> oneshot::Receiver<()> {
    let (finished, ended) = oneshot::channel();
    let path = path.to_owned();
    std::thread::spawn(move || {
        let mut held = fs::File::open(path).unwrap();
        held.read_to_end(&mut Vec::new()).unwrap();
        let _ = finished.send(());
    });
    ended
}

async fn within<T>(what: &str, waited: impl Future<Output = T>) -> T {
    tokio::time::timeout(LIMIT, waited)
        .await
        .unwrap_or_else(|_| panic!("timed out: {what}"))
}

struct World {
    _dashboard: Child,
    _scope: tempfile::TempDir,
    login_home: PathBuf,
    instance: PathBuf,
    discarded: fs::File,
    events: WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>,
    client: Client,
    base: String,
    cookie: String,
}

impl World {
    async fn open(login_on: LoginOn) -> Self {
        let scope = tempfile::tempdir().unwrap();
        let root = scope.path().canonicalize().unwrap();
        let dashboard_home = root.join("dashboard");
        let login_home = match login_on {
            LoginOn::TheDashboardsComputer => dashboard_home.clone(),
            LoginOn::AnotherComputer => root.join("login"),
        };
        let ccs = dashboard_home.join(".ccs");
        let [package, stubs, runtime, reports, registry] =
            ["package", "stubs", "runtime", "reports", "registry"].map(|name| root.join(name));
        for path in [
            &dashboard_home,
            &login_home,
            &ccs,
            &package,
            &stubs,
            &runtime,
            &reports,
            &registry,
        ] {
            folder(path);
        }
        let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let computers: Value = serde_json::from_slice(
            &fs::read(repository.join("web-dashboard/public/computers.json")).unwrap(),
        )
        .unwrap();
        private(
            &package.join("web-dashboard/public/computers.json"),
            &json!({"ubuntu": computers["ubuntu"], "mac": computers["mac"]}).to_string(),
        );

        let agent = aac_test_support::built_program("aac-agent", "aac-agent");
        let version = std::process::Command::new(&agent)
            .arg("--version")
            .output()
            .unwrap();
        let version: Value = serde_json::from_slice(&version.stdout).unwrap();
        let binary = fs::read(&agent).unwrap();
        let artifacts: Vec<Value> = [version["target"].as_str().unwrap(), "aarch64-apple-darwin"]
            .iter()
            .map(|target| {
                json!({"file": agent, "version": version["version"], "target": target,
                "sha256": aac_core::sha256_hex(&binary)})
            })
            .collect();
        private(
            &package.join("config/agent-artifacts.json"),
            &json!({"artifacts": artifacts}).to_string(),
        );
        let installed = login_home.join(".cache/ai-account-center/bin/aac-agent");
        folder(installed.parent().unwrap());
        fs::copy(&agent, &installed).unwrap();

        program(&login_home.join(".local/bin/codex"), CODEX);
        program(&login_home.join(".local/bin/muse"), MUSE);
        for name in ["approve", "alive"] {
            fifo(&login_home.join(name));
        }
        let discarded = root.join("discarded");
        fifo(&discarded);
        let discarded_held = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&discarded)
            .unwrap();
        private(&login_home.join("issued.json"), &login("new"));
        let (instance, settings) = match login_on {
            LoginOn::TheDashboardsComputer => {
                let instance = login_home.join(".codex-t3/work");
                let settings = json!({"providerInstances": {"codex_0": {"driver": "codex",
                    "displayName": EMAIL, "config": {"homePath": instance}}}})
                .to_string();
                (instance, settings)
            }
            LoginOn::AnotherComputer => {
                let shadow = aac_test_support::t3_shadow_name(&login_home, false, |bytes| {
                    aac_core::sha256_hex(bytes)
                });
                private(&login_home.join(".codex/auth.json"), &login("shared"));
                (
                    login_home.join(".codex-t3").join(&shadow),
                    aac_test_support::t3_codex_settings(&[(&shadow, EMAIL)]),
                )
            }
        };
        private(&instance.join("auth.json"), &login("old"));
        private(&login_home.join(".t3/userdata/settings.json"), &settings);

        let identity = aac_core::sha256_hex(
            serde_json::to_vec(&json!(["codex", [ACCOUNT, null, null, null, EMAIL]])).unwrap(),
        );
        private(
            &ccs.join("logins-step3.json"),
            &json!({"version": 1, "since": "2026-11-29T22:41:20Z",
                "codex": {"work": {"identity": identity, "email": EMAIL}}})
            .to_string(),
        );
        let mut profiles = codex_registry::Registry::empty();
        profiles
            .create(
                "work",
                "2026-11-01T00:00:00Z",
                vec![("email".into(), codex_registry::Field::Str(EMAIL.into()))],
            )
            .unwrap();
        private(
            &ccs.join("codex-profiles.yaml"),
            &codex_registry::emit(&profiles).unwrap(),
        );
        private(
            &ccs.join("account-usage-sources.json"),
            &json!({"version": 1, "sources": [{"provider": "muse", "platform": "mac",
                "sshHost": computers["mac"]["sshAlias"]}]})
            .to_string(),
        );
        private(
            &ccs.join("config.yaml"),
            &serde_yaml::to_string(&json!({"version": 2, "dashboard_auth": {
                "enabled": true, "username": USERNAME,
                "password_hash": bcrypt::hash(PASSWORD, 4).unwrap()}}))
            .unwrap(),
        );

        for name in ["simlock", "browser-check", "pm-mail"] {
            program(&stubs.join(name), "#!/bin/sh\nexit 1\n");
        }
        let remote_environment = json!({"HOME": login_home, "PATH": "/usr/bin:/bin",
            "XDG_RUNTIME_DIR": runtime, "HTTP_PROXY": BLOCKED_PROXY,
            "HTTPS_PROXY": BLOCKED_PROXY});
        let ssh = SSH
            .replace("ENVIRONMENT", &remote_environment.to_string())
            .replace("DISCARDED", &json!(discarded).to_string());
        program(&stubs.join("ssh"), &ssh);
        private(&root.join("identity"), "fixture");
        private(&root.join("known_hosts"), "fixture");

        let probe = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);
        let mut command = Command::new(env!("CARGO_BIN_EXE_ai-account-center"));
        command
            .args(["dashboard", "--no-open", "--host", "127.0.0.1", "--port"])
            .arg(port.to_string())
            .arg("--config-dir")
            .arg(&ccs)
            .env_clear()
            .env(
                "PATH",
                std::env::join_paths([stubs.clone(), "/usr/bin".into(), "/bin".into()]).unwrap(),
            )
            .env("HOME", &dashboard_home)
            .env("CCS_HOME", &dashboard_home)
            .env("CCS_DIR", &ccs)
            .env("XDG_RUNTIME_DIR", &runtime)
            .env("HTTP_PROXY", BLOCKED_PROXY)
            .env("HTTPS_PROXY", BLOCKED_PROXY)
            .env("NO_PROXY", "127.0.0.1,localhost")
            .env("AAC_AGENT_REPORTS_DIR", &reports)
            .env("AAC_PM_MAIL_REGISTRY_DIR", &registry)
            .env("AAC_AGENT_PACKAGE_ROOT", &package)
            .env("AAC_AGENT_TRANSPORT", "on")
            .env("AAC_AGENT_IDENTITY_FILE", root.join("identity"))
            .env("AAC_AGENT_KNOWN_HOSTS_FILE", root.join("known_hosts"))
            .env("AAC_STATUS_DOORBELL", "off")
            .env("AAC_STORE_SHARE_BACKUP_DIR", "off")
            .env("AAC_STORE", "off")
            .env("AAC_RUST_GROUP_RENEWAL", "off")
            .env("AAC_CURSOR_BILLING_ENABLED", "0")
            .env("CCS_MUSE_SIGNIN", "on")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        if login_on == LoginOn::AnotherComputer {
            command.env("AAC_DASHBOARD_COMPUTER", "none");
        }
        let mut dashboard = command.spawn().unwrap();
        let mut lines = BufReader::new(dashboard.stdout.take().unwrap()).lines();
        within("the listener", async {
            while let Some(line) = lines.next_line().await.unwrap() {
                if line.contains("public listening on") {
                    return;
                }
            }
            panic!("the dashboard ended before it listened");
        })
        .await;
        tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });

        let base = format!("http://127.0.0.1:{port}");
        let client = Client::builder().no_proxy().timeout(LIMIT).build().unwrap();
        let signed_in = client
            .post(format!("{base}/api/auth/login"))
            .header(header::ORIGIN, &base)
            .header(header::CONTENT_TYPE, "application/json")
            .body(json!({"username": USERNAME, "password": PASSWORD}).to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(signed_in.status(), StatusCode::OK);
        let cookie = signed_in.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let mut socket = format!("{}/ws", base.replace("http://", "ws://"))
            .into_client_request()
            .unwrap();
        socket
            .headers_mut()
            .insert(header::ORIGIN, base.parse().unwrap());
        socket
            .headers_mut()
            .insert(header::COOKIE, cookie.parse().unwrap());
        let (events, _) = connect_async(socket).await.unwrap();

        Self {
            _scope: scope,
            login_home,
            instance,
            discarded: discarded_held,
            events,
            client,
            base,
            cookie,
            _dashboard: dashboard,
        }
    }

    async fn post(&self, path: &str) -> (StatusCode, Value) {
        let reply = self
            .client
            .post(format!("{}{path}", self.base))
            .header(header::ORIGIN, &self.base)
            .header(header::COOKIE, &self.cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .body("{}")
            .send()
            .await
            .unwrap();
        let status = reply.status();
        let body = reply.bytes().await.unwrap();
        (status, serde_json::from_slice(&body).unwrap())
    }

    async fn job(&mut self, id: &str, wanted: &[&str]) -> Value {
        within("a job event", async {
            loop {
                let frame = self.events.next().await.unwrap().unwrap();
                let Message::Text(text) = frame else {
                    continue;
                };
                let event: Value = serde_json::from_str(&text).unwrap();
                if event["type"] != "signin-job" || event["job"]["id"] != id {
                    continue;
                }
                let job = event["job"].clone();
                let state = job["state"].as_str().unwrap();
                if wanted.contains(&state) {
                    return job;
                }
                assert!(
                    !["succeeded", "failed", "cancelled"].contains(&state),
                    "{job}"
                );
            }
        })
        .await
    }

    async fn waiting_for_the_code(&mut self, account: &str) -> String {
        let (status, body) = self
            .post(&format!("/api/accounts/{account}/signin-again"))
            .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");
        let id = body["job"]["id"].as_str().unwrap().to_owned();
        let job = self.job(&id, &["waiting", "awaiting_code"]).await;
        assert_eq!(job["verification"]["userCode"], "ABCD-12345", "{job}");
        id
    }

    async fn approve(&self) {
        let approve = self.login_home.join("approve");
        within(
            "the approval",
            tokio::task::spawn_blocking(move || fs::write(approve, "yes\n")),
        )
        .await
        .unwrap()
        .unwrap();
    }

    async fn staged_login_discarded(&self) {
        let reader = self.discarded.try_clone().unwrap();
        within(
            "the discard",
            tokio::task::spawn_blocking(move || {
                std::io::BufReader::new(reader).read_line(&mut String::new())
            }),
        )
        .await
        .unwrap()
        .unwrap();
    }

    fn instance_login(&self) -> String {
        fs::read_to_string(self.instance.join("auth.json")).unwrap()
    }

    fn shared_home_login(&self) -> Option<String> {
        fs::read_to_string(self.login_home.join(".codex/auth.json")).ok()
    }

    fn staged_homes(&self) -> usize {
        fs::read_dir(self.login_home.join(".ccs/codex-signin"))
            .map(|entries| entries.count())
            .unwrap_or(0)
    }
}

async fn signs_in_from_the_button(login_on: LoginOn) {
    let mut world = World::open(login_on).await;
    let ended = end_of_the_program_holding(&world.login_home.join("alive"));
    let id = world.waiting_for_the_code("codex:work").await;
    assert_eq!(world.instance_login(), login("old"));

    world.approve().await;
    let job = world.job(&id, &["succeeded"]).await;

    assert_eq!(job["result"]["email"], EMAIL, "{job}");
    assert_eq!(world.instance_login(), login("new"));
    assert_eq!(
        world.shared_home_login(),
        (login_on == LoginOn::AnotherComputer).then(|| login("shared"))
    );
    assert_eq!(world.staged_homes(), 0);
    within("the program's end", ended).await.unwrap();
}

async fn cancels_a_waiting_sign_in(login_on: LoginOn) {
    let mut world = World::open(login_on).await;
    let ended = end_of_the_program_holding(&world.login_home.join("alive"));
    let id = world.waiting_for_the_code("codex:work").await;

    let (status, body) = world
        .post(&format!("/api/accounts/signin-jobs/{id}/cancel"))
        .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    within("the program's end", ended).await.unwrap();
    let job = world.job(&id, &["cancelled"]).await;
    assert!(job["error"].is_null(), "{job}");
    if login_on == LoginOn::AnotherComputer {
        world.staged_login_discarded().await;
    }
    assert_eq!(world.instance_login(), login("old"));
    assert_eq!(world.staged_homes(), 0);
}

#[tokio::test]
async fn codex_signin_from_the_button_installs_a_login_on_another_computer() {
    signs_in_from_the_button(LoginOn::AnotherComputer).await;
}

#[tokio::test]
async fn codex_signin_from_the_button_installs_a_login_on_the_dashboards_computer() {
    signs_in_from_the_button(LoginOn::TheDashboardsComputer).await;
}

#[tokio::test]
async fn codex_signin_cancel_ends_the_program_on_another_computer() {
    cancels_a_waiting_sign_in(LoginOn::AnotherComputer).await;
}

#[tokio::test]
async fn codex_signin_cancel_ends_the_program_on_the_dashboards_computer() {
    cancels_a_waiting_sign_in(LoginOn::TheDashboardsComputer).await;
}

#[tokio::test]
async fn codex_signin_relay_also_starts_the_muse_sign_in_on_the_mac() {
    let mut world = World::open(LoginOn::AnotherComputer).await;
    let ended = end_of_the_program_holding(&world.login_home.join("alive"));
    let id = world.waiting_for_the_code("muse:usage").await;

    let (status, body) = world
        .post(&format!("/api/accounts/signin-jobs/{id}/cancel"))
        .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    within("the program's end", ended).await.unwrap();
}
