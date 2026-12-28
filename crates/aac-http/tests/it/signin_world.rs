#![allow(clippy::unwrap_used)]

use aac_files::codex_registry;
use base64::Engine;
use futures_util::StreamExt;
use reqwest::{Client, StatusCode, header};
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    net::{Ipv4Addr, TcpListener},
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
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
const ROUND_DONE: &str = "codex renewal round done";
const USERNAME: &str = "fixture";
const PASSWORD: &str = "fixture-password";
const ACCOUNT: &str = "account-work";
pub(crate) const EMAIL: &str = "work@example.test";
const BLOCKED_PROXY: &str = "http://127.0.0.1:9";

pub(crate) const AGY_EMAIL: &str = "person@example.test";
pub(crate) const AGY_PAGE: &str = "https://accounts.google.com/o/oauth2/auth?fixture=1";

const AGY: &str = r#"#!/bin/sh
[ "$1 $2" = 'login --no-browser' ] || exit 1
exec 9>"LOGIN_HOME/alive"
printf '%s\n' 'PAGE'
read -r code || exit 1
[ "$code" = good-code ] || exit 1
umask 077
mkdir -p "$HOME/.gemini/antigravity-cli"
cat "LOGIN_HOME/agy-issued.json" >"$HOME/.gemini/antigravity-cli/antigravity-oauth-token"
"#;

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
if os.path.exists(UNREACHABLE):
    sys.exit(255)
if 'login --no-browser' in sys.argv[-1]:
    with open(CONNECTION, 'w') as log:
        log.write(str(os.getpid()))
remote = subprocess.Popen(
    ['/bin/sh', '-c', sys.argv[-1]], env=ENVIRONMENT, start_new_session=True,
    stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
discards = []

holding = []

def send():
    while True:
        chunk = os.read(0, 65536)
        if not chunk:
            break
        if os.path.exists(UNSENT) and open(UNSENT, 'rb').read() in chunk:
            os.remove(UNSENT)
            with open(ASKED, 'w') as asked:
                asked.write('asked\n')
            with open(RELEASE) as release:
                release.readline()
            os._exit(255)
        if os.path.exists(HELD) and open(HELD, 'rb').read() in chunk:
            holding.append(True)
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
        if holding and target == 1:
            holding.clear()
            with open(ASKED, 'w') as asked:
                asked.write('asked\n')
            with open(RELEASE) as release:
                if release.readline() == 'lose\n':
                    os._exit(255)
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

const USER_NAMESPACES_NEEDED: &str = "the dashboard was not ready: these restart tests give it its own process numbers, which need user namespaces; Linux allows them again with kernel.apparmor_restrict_unprivileged_userns=0, and a computer that forbids them fails here";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Numbering {
    AsBefore,
    Shifted,
}

impl Numbering {
    fn command(self, program: &str) -> Command {
        let mut command = Command::new("/usr/bin/unshare");
        command.args([
            "--map-current-user",
            "--pid",
            "--fork",
            "--kill-child=KILL",
            "--mount-proc",
            "/bin/sh",
            "-c",
        ]);
        command.arg(match self {
            Self::AsBefore => "\"$0\" \"$@\"; exit",
            Self::Shifted => {
                "i=0; while [ $i -lt 100 ]; do /bin/true; i=$((i+1)); done; \"$0\" \"$@\"; exit"
            }
        });
        command.arg(program);
        command
    }
}

struct Launch {
    numbering: Option<Numbering>,
    login_on: LoginOn,
    root: PathBuf,
    dashboard_home: PathBuf,
    stubs: PathBuf,
    package: PathBuf,
    runtime: PathBuf,
    reports: PathBuf,
    registry: PathBuf,
    ccs: PathBuf,
}

struct Dashboard {
    rounds: std::sync::Arc<std::sync::Mutex<usize>>,
    round_line: std::sync::Arc<tokio::sync::Notify>,
    process: Child,
    events: WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>,
    client: Client,
    base: String,
    cookie: String,
    printed: Arc<Printed>,
}

struct Printed {
    lines: std::sync::Mutex<Vec<String>>,
    count: tokio::sync::watch::Sender<usize>,
}

impl Default for Printed {
    fn default() -> Self {
        Self {
            lines: std::sync::Mutex::default(),
            count: tokio::sync::watch::channel(0).0,
        }
    }
}

impl Printed {
    fn note(&self, line: &str) {
        let mut lines = self.lines.lock().unwrap_or_else(|error| error.into_inner());
        lines.push(line.to_owned());
        let count = lines.len();
        self.count.send_replace(count);
    }

    async fn awaited(&self, wanted: &str) {
        let mut count = self.count.subscribe();
        loop {
            let seen = self
                .lines
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .iter()
                .any(|line| line.contains(wanted));
            if seen {
                return;
            }
            if count.changed().await.is_err() {
                return;
            }
        }
    }
}

impl Launch {
    async fn start(&self) -> Dashboard {
        let probe = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);
        let program = env!("CARGO_BIN_EXE_ai-account-center");
        let mut command = self.numbering.map_or_else(
            || Command::new(program),
            |numbering| numbering.command(program),
        );
        command
            .args(["dashboard", "--no-open", "--host", "127.0.0.1", "--port"])
            .arg(port.to_string())
            .arg("--config-dir")
            .arg(&self.ccs)
            .env_clear()
            .env(
                "PATH",
                std::env::join_paths([self.stubs.clone(), "/usr/bin".into(), "/bin".into()])
                    .unwrap(),
            )
            .env("HOME", &self.dashboard_home)
            .env("CCS_HOME", &self.dashboard_home)
            .env("CCS_DIR", &self.ccs)
            .env("XDG_RUNTIME_DIR", &self.runtime)
            .env("HTTP_PROXY", BLOCKED_PROXY)
            .env("HTTPS_PROXY", BLOCKED_PROXY)
            .env("NO_PROXY", "127.0.0.1,localhost")
            .env("AAC_AGENT_REPORTS_DIR", &self.reports)
            .env("AAC_PM_MAIL_REGISTRY_DIR", &self.registry)
            .env("AAC_AGENT_PACKAGE_ROOT", &self.package)
            .env("AAC_AGENT_TRANSPORT", "on")
            .env("AAC_AGENT_IDENTITY_FILE", self.root.join("identity"))
            .env("AAC_AGENT_KNOWN_HOSTS_FILE", self.root.join("known_hosts"))
            .env("AAC_STATUS_DOORBELL", "off")
            .env("AAC_STORE_SHARE_BACKUP_DIR", "off")
            .env("AAC_STORE", "off")
            .env("AAC_RUST_GROUP_RENEWAL", "off")
            .env("AAC_CURSOR_BILLING_ENABLED", "0")
            .env("CCS_MUSE_SIGNIN", "on")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if self.login_on == LoginOn::AnotherComputer {
            command.env("AAC_DASHBOARD_COMPUTER", "none");
        }
        let mut dashboard = command.spawn().unwrap();
        let rounds = std::sync::Arc::new(std::sync::Mutex::new(0));
        let round_line = std::sync::Arc::new(tokio::sync::Notify::new());
        let sink = rounds.clone();
        let told = round_line.clone();
        let mut lines = BufReader::new(dashboard.stdout.take().unwrap()).lines();
        let mut errors = dashboard.stderr.take();
        let printed = Arc::new(Printed::default());
        let recording = Arc::clone(&printed);
        within("the listener and the first maintenance pass", async {
            let mut awaited = vec!["public listening on", "account maintenance pass done"];
            let mut spoken: Vec<String> = Vec::new();
            while let Some(line) = lines.next_line().await.unwrap() {
                recording.note(&line);
                awaited.retain(|wanted| !line.contains(wanted));
                if awaited.is_empty() {
                    return;
                }
                spoken.push(line);
            }
            let mut said = String::new();
            if let Some(pipe) = &mut errors {
                let _ = tokio::io::AsyncReadExt::read_to_string(pipe, &mut said).await;
            }
            let namespaces = said.contains("unshare") || said.contains("user namespaces");
            panic!(
                "{}: the dashboard printed {spoken:?} and said {said:?}",
                if namespaces {
                    USER_NAMESPACES_NEEDED
                } else {
                    "the dashboard ended before it was ready"
                }
            );
        })
        .await;
        tokio::spawn(async move {
            while let Ok(Some(line)) = lines.next_line().await {
                recording.note(&line);
                if line.contains(ROUND_DONE) {
                    *sink.lock().unwrap() += 1;
                    told.notify_waiters();
                }
            }
        });
        tokio::spawn(async move {
            if let Some(pipe) = &mut errors {
                let mut said = String::new();
                let _ = tokio::io::AsyncReadExt::read_to_string(pipe, &mut said).await;
            }
        });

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

        Dashboard {
            rounds,
            round_line,
            process: dashboard,
            events,
            client,
            base,
            cookie,
            printed,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoginOn {
    TheDashboardsComputer,
    AnotherComputer,
}

pub(crate) fn folder(path: &Path) {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

pub(crate) fn private(path: &Path, text: &str) {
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

pub(crate) fn login(refresh: &str) -> String {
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

pub(crate) fn end_of_the_program_holding(path: &Path) -> oneshot::Receiver<()> {
    let (finished, ended) = oneshot::channel();
    let path = path.to_owned();
    std::thread::spawn(move || {
        let mut held = fs::File::open(path).unwrap();
        held.read_to_end(&mut Vec::new()).unwrap();
        let _ = finished.send(());
    });
    ended
}

pub(crate) async fn within<T>(what: &str, waited: impl Future<Output = T>) -> T {
    tokio::time::timeout(LIMIT, waited)
        .await
        .unwrap_or_else(|_| panic!("timed out: {what}"))
}

pub(crate) struct HeldAnswer {
    asked: PathBuf,
    release: PathBuf,
}

impl HeldAnswer {
    pub(crate) async fn arrived(&self) {
        let asked = tokio::net::unix::pipe::OpenOptions::new()
            .read_write(true)
            .open_receiver(&self.asked)
            .unwrap();
        within(
            "the held answer",
            BufReader::new(asked).read_line(&mut String::new()),
        )
        .await
        .unwrap();
    }

    pub(crate) async fn deliver(self) {
        self.end("deliver\n").await;
    }

    pub(crate) async fn lose(self) {
        self.end("lose\n").await;
    }

    async fn end(self, word: &'static str) {
        within(
            "the release",
            tokio::task::spawn_blocking(move || fs::write(self.release, word)),
        )
        .await
        .unwrap()
        .unwrap();
    }
}

pub(crate) struct World {
    dashboard: Dashboard,
    launch: Launch,
    _scope: tempfile::TempDir,
    pub(crate) login_home: PathBuf,
    pub(crate) instance: PathBuf,
    pub(crate) ccs: PathBuf,
    pub(crate) agy_login: PathBuf,
    pub(crate) scope: PathBuf,
    _discarded: fs::File,
}

impl World {
    pub(crate) async fn open(login_on: LoginOn) -> Self {
        Self::open_with(login_on, CODEX, login("old")).await
    }

    pub(crate) async fn open_with(login_on: LoginOn, codex: &str, instance_login: String) -> Self {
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

        program(&login_home.join(".local/bin/codex"), codex);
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
        private(&instance.join("auth.json"), &instance_login);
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
        let agy_login = antigravity_logins(&login_home, &ccs);
        let ssh = SSH
            .replace("UNREACHABLE", &json!(root.join("unreachable")).to_string())
            .replace("UNSENT", &json!(root.join("unsent")).to_string())
            .replace("HELD", &json!(root.join("held")).to_string())
            .replace("ASKED", &json!(root.join("asked")).to_string())
            .replace("RELEASE", &json!(root.join("release")).to_string())
            .replace("CONNECTION", &json!(root.join("connection")).to_string())
            .replace("ENVIRONMENT", &remote_environment.to_string())
            .replace("DISCARDED", &json!(discarded).to_string());
        program(&stubs.join("ssh"), &ssh);
        private(&root.join("identity"), "fixture");
        private(&root.join("known_hosts"), "fixture");

        let launch = Launch {
            numbering: None,
            login_on,
            root: root.clone(),
            dashboard_home,
            stubs,
            package,
            runtime,
            reports,
            registry,
            ccs: ccs.clone(),
        };
        let dashboard = launch.start().await;

        Self {
            scope: root,
            _scope: scope,
            login_home,
            instance,
            ccs,
            agy_login,
            _discarded: discarded_held,
            dashboard,
            launch,
        }
    }

    pub(crate) async fn wait_for_round(&self, count: usize, waited: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + waited;
        loop {
            let told = self.dashboard.round_line.notified();
            if *self.dashboard.rounds.lock().unwrap() >= count {
                return true;
            }
            if tokio::time::timeout_at(deadline, told).await.is_err() {
                return *self.dashboard.rounds.lock().unwrap() >= count;
            }
        }
    }

    pub(crate) async fn stop_the_dashboard(&mut self) {
        if self.launch.numbering.is_none() {
            within("the dashboard's end", self.dashboard.process.kill())
                .await
                .unwrap();
            return;
        }
        let outer = self.dashboard.process.id().unwrap();
        let first = fs::read_to_string(format!("/proc/{outer}/task/{outer}/children")).unwrap();
        let killed = std::process::Command::new("/bin/kill")
            .args(["-KILL", first.trim()])
            .status()
            .unwrap();
        assert!(killed.success());
        within(
            "the end of everything numbered with the dashboard",
            self.dashboard.process.wait(),
        )
        .await
        .unwrap();
    }

    pub(crate) fn dashboard_pid(&self) -> Option<u32> {
        self.dashboard.process.id()
    }

    pub(crate) async fn restart_as(&mut self, numbering: Numbering) {
        self.stop_the_dashboard().await;
        self.launch.numbering = Some(numbering);
        self.start_the_dashboard().await;
    }

    pub(crate) async fn start_the_dashboard(&mut self) {
        self.dashboard = self.launch.start().await;
    }

    pub(crate) async fn until_printed(&self, wanted: &str) {
        self.dashboard.printed.awaited(wanted).await;
    }

    pub(crate) fn stop_before_sending(&self, request: &str) -> HeldAnswer {
        let held = self.asked_and_released();
        fs::write(self.scope.join("unsent"), request).unwrap();
        held
    }

    fn asked_and_released(&self) -> HeldAnswer {
        let held = HeldAnswer {
            asked: self.scope.join("asked"),
            release: self.scope.join("release"),
        };
        fifo(&held.asked);
        fifo(&held.release);
        held
    }

    pub(crate) fn hold_the_answer_to(&self, request: &str) -> HeldAnswer {
        let held = self.asked_and_released();
        fs::write(self.scope.join("held"), request).unwrap();
        held
    }

    pub(crate) async fn cancel_while_saving(&self, id: &str) {
        let (status, body) = self
            .post(&format!("/api/accounts/signin-jobs/{id}/cancel"))
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["state"], "verifying", "{body}");
    }

    pub(crate) fn set_the_shared_login(&self, text: &str) {
        private(&self.login_home.join(".codex/auth.json"), text);
    }

    pub(crate) fn agent_value(&self, verb: &str, args: Value) -> Value {
        let request = json!({"protocol":1,"verb":verb,"id":"test","deadlineMs":30000,"args":args});
        let mut child = std::process::Command::new(
            self.login_home
                .join(".cache/ai-account-center/bin/aac-agent"),
        )
        .env_clear()
        .env("HOME", &self.login_home)
        .env("PATH", "/usr/bin:/bin")
        .env("CODEX_HOME", self.login_home.join(".codex"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
        writeln!(child.stdin.take().unwrap(), "{request}").unwrap();
        let output = child.wait_with_output().unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        let event: Value = serde_json::from_str(text.lines().last().unwrap()).unwrap();
        assert_eq!(event["type"], "result", "{event}");
        event["value"].clone()
    }

    pub(crate) async fn post(&self, path: &str) -> (StatusCode, Value) {
        self.send(path, json!({})).await
    }

    pub(crate) async fn get(&self, path: &str) -> (StatusCode, Value) {
        let reply = self
            .dashboard
            .client
            .get(format!("{}{path}", self.dashboard.base))
            .header(header::ORIGIN, &self.dashboard.base)
            .header(header::COOKIE, &self.dashboard.cookie)
            .send()
            .await
            .unwrap();
        let status = reply.status();
        let body = reply.bytes().await.unwrap();
        (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
    }

    pub(crate) async fn send(&self, path: &str, body: Value) -> (StatusCode, Value) {
        let reply = self
            .dashboard
            .client
            .post(format!("{}{path}", self.dashboard.base))
            .header(header::ORIGIN, &self.dashboard.base)
            .header(header::COOKIE, &self.dashboard.cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .body(body.to_string())
            .send()
            .await
            .unwrap();
        let status = reply.status();
        let body = reply.bytes().await.unwrap();
        (status, serde_json::from_slice(&body).unwrap())
    }

    pub(crate) async fn job(&mut self, id: &str, wanted: &[&str]) -> Value {
        within("a job event", async {
            loop {
                let frame = self.dashboard.events.next().await.unwrap().unwrap();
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

    pub(crate) async fn approve(&self) {
        let approve = self.login_home.join("approve");
        within(
            "the approval",
            tokio::task::spawn_blocking(move || fs::write(approve, "yes\n")),
        )
        .await
        .unwrap()
        .unwrap();
    }

    pub(crate) async fn staged_login_discarded(&self) {
        let discarded = tokio::net::unix::pipe::OpenOptions::new()
            .read_write(true)
            .open_receiver(self.scope.join("discarded"))
            .unwrap();
        within(
            "the discard",
            BufReader::new(discarded).read_line(&mut String::new()),
        )
        .await
        .unwrap();
    }
}

pub(crate) fn agy_identity() -> String {
    aac_core::sha256_hex(serde_json::to_vec(&json!(["antigravity", AGY_EMAIL, "1234"])).unwrap())
}

pub(crate) fn saved_antigravity_login(name: &str) -> String {
    json!({"auth_method": "consumer", "token": {"access_token": format!("access-{name}"),
        "refresh_token": format!("refresh-{name}"), "token_type": "Bearer",
        "expiry": "2099-01-01T00:00:00Z"}})
    .to_string()
}

pub(crate) fn antigravity_login(email: &str, name: &str) -> String {
    let mut login: Value = serde_json::from_str(&saved_antigravity_login(name)).unwrap();
    login["id_token_email"] = json!(email);
    login["token"]["expires_in"] = json!(3599);
    login.to_string()
}

fn antigravity_logins(login_home: &Path, ccs: &Path) -> PathBuf {
    let agy = AGY
        .replace("LOGIN_HOME", login_home.to_str().unwrap())
        .replace("PAGE", AGY_PAGE);
    program(&login_home.join(".local/bin/agy"), &agy);
    let held = login_home
        .join(".t3/userdata/providers/antigravity")
        .join(aac_core::sha256_hex(b"antigravity-work"))
        .join("antigravity-acp/antigravity-oauth-token");
    private(&held, &antigravity_login(AGY_EMAIL, "old"));
    let saved = saved_antigravity_login("old");
    let fingerprint = aac_core::sha256_hex(saved.as_bytes());
    private(
        &ccs.join(format!(
            "antigravity-instances/alpha/ubuntu/credential-{fingerprint}.bin"
        )),
        &saved,
    );
    let identity = json!({"email": AGY_EMAIL, "subject": "1234",
        "verifiedAt": "2026-12-01T00:00:00.000Z", "source": "provider-userinfo"});
    private(
        &ccs.join("antigravity-profiles/registry-000000000001.json"),
        &json!({"version": 1, "revision": 1, "active": null, "transaction": null, "profiles": [{
            "id": "alpha", "email": AGY_EMAIL, "identityKey": agy_identity(),
            "credential": {"fingerprint": fingerprint, "format": "antigravity-consumer-json",
                "identity": identity, "savedAt": "2026-12-01T00:00:00.000Z"}}]})
        .to_string(),
    );
    held
}
