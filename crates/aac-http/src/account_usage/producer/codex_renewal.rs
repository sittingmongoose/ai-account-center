use super::{Producer, row_needs_reauth};
use aac_files::login_rollback::CodexPin;
use serde_json::{Value, json};

pub(super) const RENEW_VERB: &str = "codex-renew";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Scope {
    Primary {
        platform: &'static str,
        alias: Option<String>,
    },
    Computer(String),
}

impl Scope {
    fn target(&self) -> (&'static str, Option<&str>) {
        match self {
            Scope::Primary { platform, alias } => (platform, alias.as_deref()),
            Scope::Computer(id) => ("ubuntu", Some(id.as_str())),
        }
    }
}

pub(super) fn renewable(login: &Value) -> bool {
    login["_refreshTokenPresent"] == true
}

pub(super) fn due(login: &Value, now: i64) -> bool {
    renewable(login)
        && login["_accessEndsAt"]
            .as_i64()
            .is_some_and(|ends| ends <= now.saturating_add(aac_agent::codex_renew::RENEW_DUE_MS))
}

pub(super) fn ended(login: &Value, now: i64) -> bool {
    login["_accessEndsAt"]
        .as_i64()
        .is_some_and(|ends| ends <= now)
}

pub(super) fn refused(reply: &(Option<Value>, Option<String>)) -> bool {
    row_needs_reauth(false, reply.1.as_deref(), reply.0.as_ref())
}

pub(super) struct Renewed {
    pub(super) reply: (Option<Value>, Option<String>),
    pub(super) inventory: Option<Value>,
    pub(super) login: Value,
}

impl Producer {
    pub(super) async fn codex_login_reply(
        &self,
        scope: &Scope,
        login: &Value,
        pin: &CodexPin,
        now: i64,
    ) -> Renewed {
        let (platform, alias) = scope.target();
        let reply = self
            .read_primary_reply(platform, alias, "codex", login, now)
            .await;
        if !renewable(login) || !(refused(&reply) || ended(login, now)) {
            return Renewed {
                reply,
                inventory: None,
                login: login.clone(),
            };
        }
        if !self.codex_renewed(scope, pin, true).await {
            return Renewed {
                reply,
                inventory: None,
                login: login.clone(),
            };
        }
        let Some(fresh) = self.inventory_of(scope).await else {
            return Renewed {
                reply,
                inventory: None,
                login: login.clone(),
            };
        };
        match super::codex_instances::own_login(&Some(fresh.clone()), pin) {
            Ok(again) => Renewed {
                reply: self
                    .read_primary_reply(platform, alias, "codex", again, now)
                    .await,
                inventory: Some(fresh),
                login: again.clone(),
            },
            Err(_) => Renewed {
                reply,
                inventory: Some(fresh),
                login: login.clone(),
            },
        }
    }

    pub(super) async fn codex_renewal_round(&self, now: i64) {
        let Some(pins) = self.codex_pins().await else {
            return;
        };
        if pins.is_empty() {
            return;
        }
        for scope in self.codex_renewal_scopes().await {
            let Some(inventory) = self.inventory_of(&scope).await else {
                continue;
            };
            for pin in pins.values() {
                let listed = Some(inventory.clone());
                let Ok(login) = super::codex_instances::own_login(&listed, pin) else {
                    continue;
                };
                if due(login, now) {
                    self.codex_renewed(&scope, pin, false).await;
                }
            }
        }
    }

    async fn inventory_of(&self, scope: &Scope) -> Option<Value> {
        match scope {
            Scope::Primary { platform, alias } => {
                self.instance_inventory("codex", platform, alias.as_deref())
                    .await
            }
            Scope::Computer(id) => self.computer_inventory(id, "codex").await,
        }
    }

    async fn codex_renewed(&self, scope: &Scope, pin: &CodexPin, refused: bool) -> bool {
        let mut request = json!({"pinIdentity": pin.identity, "pinEmail": pin.email});
        if refused {
            request["refused"] = json!(true);
        }
        let (platform, alias) = scope.target();
        self.ask(platform, alias, RENEW_VERB, &request)
            .await
            .is_ok_and(|answer| answer["outcome"] == "renewed")
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::{RENEW_VERB, Scope};
    use crate::account_usage::producer::{AskFixture, Producer};
    use crate::agent_transport::Agents;
    use aac_files::login_rollback::CodexPin;
    use serde_json::{Value, json};
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    };

    const NOW: i64 = 1_795_280_400_000;
    const DAY_MS: i64 = 86_400_000;
    const IDENTITY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const HERE: &str = "<here>";

    struct Agent {
        revision: AtomicU64,
        asked: Mutex<Vec<String>>,
        calls: Mutex<Vec<(String, String)>>,
        present: bool,
        ends: i64,
        answers: bool,
    }

    impl Agent {
        fn new(present: bool, ends: i64, answers: bool) -> Arc<Self> {
            Arc::new(Self {
                revision: AtomicU64::new(1),
                asked: Mutex::new(Vec::new()),
                calls: Mutex::new(Vec::new()),
                present,
                ends,
                answers,
            })
        }

        fn login(&self) -> Value {
            let mut row = json!({
                "locator": "1".repeat(64),
                "selectors": ["t3"],
                "identity": {"kind": "codex-principal-v1", "key": IDENTITY},
                "revision": format!("{:064x}", self.revision.load(Ordering::SeqCst)),
                "email": "fixture@example.test",
            });
            if self.present {
                row["_refreshTokenPresent"] = json!(true);
                row["_accessEndsAt"] = json!(self.ends);
            }
            row
        }

        fn asked(&self) -> Vec<String> {
            self.asked.lock().unwrap().clone()
        }

        fn calls(&self) -> Vec<(String, String)> {
            self.calls.lock().unwrap().clone()
        }

        fn renewed_on(&self) -> Vec<String> {
            let mut hosts: Vec<String> = self
                .calls()
                .into_iter()
                .filter(|(_, verb)| verb == RENEW_VERB)
                .map(|(host, _)| host)
                .collect();
            hosts.sort();
            hosts
        }
    }

    fn fake_agent(source: &Arc<Agent>) -> AskFixture {
        let held = Arc::clone(source);
        Arc::new(move |_, alias, verb, args| {
            held.calls
                .lock()
                .unwrap()
                .push((alias.unwrap_or(HERE).to_owned(), verb.to_owned()));
            held.asked.lock().unwrap().push(format!(
                "{verb}{}",
                if args.get("refused") == Some(&json!(true)) {
                    " refused"
                } else {
                    ""
                }
            ));
            if verb == RENEW_VERB {
                held.revision.fetch_add(1, Ordering::SeqCst);
                return Ok(json!({"outcome": "renewed", "endsAt": NOW + 10 * DAY_MS}));
            }
            if verb == "failover-inventory" {
                return Ok(json!({
                    "version": 1,
                    "action": "inventory",
                    "candidates": [held.login()],
                }));
            }
            let candidate = &args["candidate"];
            if candidate["revision"]
                != json!(format!("{:064x}", held.revision.load(Ordering::SeqCst)))
            {
                return Ok(json!({
                    "version": 1,
                    "action": "collect",
                    "failureCode": "source_changed",
                }));
            }
            if !held.answers {
                return Ok(json!({
                    "version": 1,
                    "action": "collect",
                    "candidate": candidate,
                    "failureCode": "needs_sign_in",
                }));
            }
            Ok(json!({
                "version": 1,
                "action": "collect",
                "candidate": candidate,
                "failureCode": Value::Null,
                "sample": {
                    "provider": "codex",
                    "platform": "ubuntu",
                    "status": "ok",
                    "sampledAt": "2026-11-29T14:00:00.000Z",
                    "fetchedAt": "2026-11-29T14:00:00.000Z",
                    "windows": [{
                        "key": "five_hour",
                        "label": "5-hour usage",
                        "usedPercent": 18.0,
                        "remainingPercent": 82.0,
                        "resetAt": "2026-11-29T19:00:00.000Z",
                        "windowMinutes": 300
                    }]
                },
            }))
        })
    }

    fn producer(root: &std::path::Path, ask: AskFixture) -> Producer {
        let ccs = root.join("ccs");
        std::fs::create_dir_all(&ccs).expect("ccs");
        let agents = Arc::new(Agents::new(ccs.clone()).with_fixture_registry());
        let owners =
            aac_files::registry::Owners::defaults(aac_files::registry::rows().expect("registry"));
        let mut producer =
            Producer::shared(ccs, owners, agents, Arc::default(), Arc::default()).with_home(None);
        producer.ask_fixture = Some(ask);
        producer.dashboard_computer_fixture = Some(Some("ubuntu"));
        producer
    }

    fn pin() -> CodexPin {
        CodexPin {
            identity: IDENTITY.into(),
            email: "fixture@example.test".into(),
        }
    }

    fn primary() -> Scope {
        Scope::Primary {
            platform: "ubuntu",
            alias: Some("ubuntu".into()),
        }
    }

    #[tokio::test]
    async fn an_ended_login_is_renewed_and_read_at_its_new_revision() {
        let dir = tempfile::tempdir().expect("root");
        let agent = Agent::new(true, NOW - 3_600_000, true);
        let producer = producer(dir.path(), fake_agent(&agent));
        let login = agent.login();
        let renewed = producer
            .codex_login_reply(&primary(), &login, &pin(), NOW)
            .await;
        let (sample, failure) = renewed.reply;
        assert_eq!(failure, None, "{sample:?}");
        assert_eq!(
            sample.expect("the reading of the renewed login")["status"],
            "ok"
        );
        assert!(
            renewed.inventory.is_some(),
            "the pass keeps the fresh inventory"
        );
        assert_eq!(
            agent.asked(),
            [
                "failover-collect".to_owned(),
                format!("{RENEW_VERB} refused"),
                "failover-inventory".to_owned(),
                "failover-collect".to_owned()
            ]
        );
    }

    #[tokio::test]
    async fn a_reading_with_days_left_is_never_interrupted() {
        let dir = tempfile::tempdir().expect("root");
        let agent = Agent::new(true, NOW + 4 * DAY_MS, true);
        let producer = producer(dir.path(), fake_agent(&agent));
        let login = agent.login();
        let renewed = producer
            .codex_login_reply(&primary(), &login, &pin(), NOW)
            .await;
        assert_eq!(renewed.reply.1, None);
        assert!(renewed.reply.0.is_some() && renewed.inventory.is_none());
        assert_eq!(agent.asked(), ["failover-collect".to_owned()]);
    }

    #[tokio::test]
    async fn an_agent_without_the_new_fields_is_read_as_before() {
        let dir = tempfile::tempdir().expect("root");
        let agent = Agent::new(false, 0, false);
        let producer = producer(dir.path(), fake_agent(&agent));
        let login = agent.login();
        let renewed = producer
            .codex_login_reply(&primary(), &login, &pin(), NOW)
            .await;
        assert!(renewed.reply.0.is_none());
        assert_eq!(renewed.reply.1.as_deref(), Some("needs_sign_in"));
        assert!(renewed.inventory.is_none());
        assert_eq!(
            agent.asked(),
            ["failover-collect".to_owned()],
            "nothing is asked of an agent that cannot answer it"
        );
    }

    #[tokio::test]
    async fn a_refused_reading_with_days_left_asks_for_the_renewal_by_name() {
        let dir = tempfile::tempdir().expect("root");
        let agent = Agent::new(true, NOW + 5 * DAY_MS, false);
        let producer = producer(dir.path(), fake_agent(&agent));
        let login = agent.login();
        let renewed = producer
            .codex_login_reply(&primary(), &login, &pin(), NOW)
            .await;
        assert!(renewed.reply.0.is_none());
        assert_eq!(
            agent.asked(),
            [
                "failover-collect".to_owned(),
                format!("{RENEW_VERB} refused"),
                "failover-inventory".to_owned(),
                "failover-collect".to_owned()
            ],
            "the renewal is asked for by name, and read once more after it"
        );
    }

    #[tokio::test]
    async fn a_renewed_reading_is_found_at_the_login_s_new_revision() {
        let dir = tempfile::tempdir().expect("root");
        let agent = Agent::new(true, NOW - 3_600_000, true);
        let producer = producer(dir.path(), fake_agent(&agent));
        let before = agent.login();
        let renewed = producer
            .codex_login_reply(&primary(), &before, &pin(), NOW)
            .await;
        let found = super::super::CodexFound::new(None, &renewed.login, renewed.reply);
        assert_eq!(
            found.login["revision"],
            json!(format!("{:064x}", 2)),
            "{}",
            found.login
        );
        assert_ne!(found.login["revision"], before["revision"]);
    }

    #[cfg(target_os = "linux")]
    const STAND_IN_CODEX: &str = r#"#!/usr/bin/python3
import base64, json, os, sys

home = os.environ['CODEX_HOME']
auth = os.path.join(home, 'auth.json')
with open(auth) as handle:
    current = json.load(handle)
claims = base64.urlsafe_b64encode(json.dumps({'exp': 1893456000}).encode()).decode().rstrip('=')
current['tokens']['access_token'] = 'e30.' + claims + '.c2ln'
current['last_refresh'] = 'renewed-by-the-stand-in'
with open(auth, 'w') as handle:
    json.dump(current, handle)
for line in sys.stdin:
    request = json.loads(line)
    if 'id' not in request:
        continue
    token = None if os.environ.get('AAC_FIXTURE_REFUSE') else 'x'
    answer = {'authMethod': 'chatgpt', 'authToken': token} if request['method'] == 'getAuthStatus' else {}
    print(json.dumps({'id': request['id'], 'result': answer}), flush=True)
"#;

    #[cfg(target_os = "linux")]
    fn agent_binary() -> std::path::PathBuf {
        if let Some(path) = std::env::var_os("AAC_AGENT_BIN") {
            return std::path::PathBuf::from(path);
        }
        let exe = std::env::current_exe().expect("test binary");
        exe.parent()
            .and_then(|deps| deps.parent())
            .map(|folder| folder.join("aac-agent"))
            .filter(|path| path.is_file())
            .expect("the built agent beside the test binary: cargo build -p aac-agent")
    }

    #[cfg(target_os = "linux")]
    fn login_at(ends: i64, account: &str, email: &str) -> String {
        use base64::Engine;
        let claims = |value: Value| {
            format!(
                "e30.{}.c2ln",
                base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(value.to_string())
            )
        };
        json!({
            "auth_mode": "chatgpt",
            "tokens": {
                "id_token": claims(json!({
                    "email": email,
                    "https://api.openai.com/auth": {"chatgpt_account_id": account}
                })),
                "access_token": claims(json!({"exp": ends / 1000})),
                "refresh_token": "SYNTHETIC-NEVER-EXPOSE-REFRESH",
                "account_id": account,
            },
            "last_refresh": "2026-12-01T00:00:00.000Z",
        })
        .to_string()
    }

    #[cfg(target_os = "linux")]
    fn switch_for(ccs: &std::path::Path, identity: &str, email: &str) {
        use std::os::unix::fs::PermissionsExt;
        let file = ccs.join("logins-step3.json");
        std::fs::write(
            &file,
            json!({
                "version": 1,
                "since": "2026-11-29T22:41:20Z",
                "codex": {"work": {"identity": identity, "email": email}},
                "claudeRenewalHost": "ubuntu",
            })
            .to_string(),
        )
        .expect("switch");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))
            .expect("switch mode");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn the_round_renews_a_due_login_through_the_collection_and_the_built_agent() {
        use std::os::unix::fs::PermissionsExt;
        let email = "fixture@example.test";
        let account = "acct-fixture";
        let identity = aac_core::sha256_hex(
            serde_json::to_vec(&json!(["codex", [account, null, null, null, email]])).unwrap(),
        );
        let dir = tempfile::tempdir().expect("root");
        let package = tempfile::tempdir().expect("package");
        let root = dir.path().canonicalize().expect("root path");
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).expect("mode");
        let home = root.join("home");
        let folder = home.join(".codex-t3").join("work");
        let bin = home.join(".local").join("bin");
        for path in [&home, &folder, &bin] {
            std::fs::create_dir_all(path).expect("home");
        }
        std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).expect("home mode");
        aac_test_support::write_executable(bin.join("codex"), STAND_IN_CODEX, 0o755)
            .expect("stand-in codex");
        let auth = folder.join("auth.json");
        std::fs::write(&auth, login_at(NOW + 2 * DAY_MS, account, email)).expect("login");
        std::fs::set_permissions(&auth, std::fs::Permissions::from_mode(0o600))
            .expect("login mode");
        let before = std::fs::read_to_string(&auth).expect("login");
        switch_for(&root, &identity, email);
        let computers = json!({"ubuntu":{"label":"Ubuntu","os":"linux"}}).to_string();
        for (file, text) in [
            (root.join("computers.json"), computers.clone()),
            (
                package.path().join("web-dashboard/public/computers.json"),
                computers,
            ),
        ] {
            std::fs::create_dir_all(file.parent().expect("folder")).expect("computers folder");
            std::fs::write(&file, text).expect("computers");
        }
        let handshake = aac_agent::handshake();
        let shim = format!(
            "#!/bin/sh\nHOME='{}'\nexport HOME\nexec '{}' \"$@\"\n",
            home.display(),
            agent_binary().display()
        );
        aac_test_support::write_executable(package.path().join("agent-shim"), &shim, 0o755)
            .expect("shim");
        std::fs::create_dir_all(package.path().join("config")).expect("config");
        std::fs::write(
            package.path().join("config/agent-artifacts.json"),
            json!({"artifacts":[{
                "target": handshake.target,
                "version": handshake.version,
                "file": "agent-shim",
                "sha256": aac_core::sha256_hex(shim.as_bytes()),
            }]})
            .to_string(),
        )
        .expect("catalog");
        let agents = Arc::new(
            Agents::with_default(root.clone(), true)
                .with_fixture_package(package.path().to_path_buf()),
        );
        let owners =
            aac_files::registry::Owners::defaults(aac_files::registry::rows().expect("registry"));
        let mut producer =
            Producer::shared(root.clone(), owners, agents, Arc::default(), Arc::default())
                .with_home(None);
        producer.dashboard_computer_fixture = Some(Some("ubuntu"));
        let asked = producer
            .ask(
                "ubuntu",
                None,
                RENEW_VERB,
                &json!({"pinIdentity": identity, "pinEmail": email}),
            )
            .await
            .expect("the dashboard's own gate lets the renewal through");
        assert_eq!(asked["outcome"], "renewed", "{asked}");
        let renewed = std::fs::read_to_string(&auth).expect("login");
        assert_ne!(renewed, before, "the login is what the renewal answers");
        assert!(renewed.contains("renewed-by-the-stand-in"), "{renewed}");
        std::fs::write(&auth, login_at(NOW + 2 * DAY_MS, account, email)).expect("login again");
        let listed = producer
            .instance_inventory("codex", "ubuntu", None)
            .await
            .expect("the inventory of the login");
        let row = super::super::codex_instances::own_login(
            &Some(listed.clone()),
            &CodexPin {
                identity: identity.clone(),
                email: email.into(),
            },
        )
        .cloned()
        .unwrap_or_else(|why| panic!("{why:?} {listed}"));
        assert_eq!(row["_refreshTokenPresent"], json!(true), "{row}");
        assert!(
            row["_accessEndsAt"]
                .as_i64()
                .is_some_and(|ends| ends <= NOW + 3 * DAY_MS),
            "{row}"
        );
        producer.codex_renewal_round(NOW).await;
        let after = std::fs::read_to_string(&auth).expect("login");
        assert!(
            after.contains("renewed-by-the-stand-in"),
            "the round renews a due login: {after}"
        );
    }

    #[cfg(unix)]
    fn agent_skipping(source: &Arc<Agent>, off: &str) -> AskFixture {
        let inner = fake_agent(source);
        let off = off.to_owned();
        Arc::new(move |platform, alias, verb, args| {
            if alias == Some(off.as_str()) {
                return Err("transport fixture unavailable");
            }
            inner(platform, alias, verb, args)
        })
    }

    #[cfg(unix)]
    fn two_computers(root: &std::path::Path) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let ccs = producer_root(root);
        std::fs::create_dir_all(&ccs).expect("ccs");
        std::fs::set_permissions(&ccs, std::fs::Permissions::from_mode(0o700)).expect("ccs mode");
        let file = ccs.join("computers.json");
        std::fs::write(
            &file,
            br#"{"ubuntu":{"label":"Ubuntu","os":"linux","sshAlias":"ubuntu"},
                  "second":{"label":"Second","os":"linux","sshAlias":"second"}}"#,
        )
        .expect("computers");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))
            .expect("computers mode");
        ccs
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_round_renews_a_due_login_on_every_computer_the_first_one_included() {
        let dir = tempfile::tempdir().expect("root");
        let ccs = two_computers(dir.path());
        let agent = Agent::new(true, NOW - 60_000, true);
        let producer = producer(dir.path(), fake_agent(&agent));
        write_switch(&ccs, IDENTITY);
        producer.codex_renewal_round(NOW).await;
        assert_eq!(
            agent.renewed_on(),
            [HERE.to_owned(), "second".to_owned()],
            "{:?}",
            agent.calls()
        );
        let mut read: Vec<String> = agent
            .calls()
            .into_iter()
            .filter(|(_, verb)| verb == "failover-inventory")
            .map(|(host, _)| host)
            .collect();
        read.sort();
        assert_eq!(
            read,
            [HERE.to_owned(), "second".to_owned()],
            "{:?}",
            agent.calls()
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_round_starts_nothing_while_no_login_is_due() {
        let dir = tempfile::tempdir().expect("root");
        let ccs = two_computers(dir.path());
        let agent = Agent::new(true, NOW + 5 * DAY_MS, true);
        let producer = producer(dir.path(), fake_agent(&agent));
        write_switch(&ccs, IDENTITY);
        producer.codex_renewal_round(NOW).await;
        assert!(agent.renewed_on().is_empty(), "{:?}", agent.calls());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_computer_that_cannot_be_read_is_skipped_and_the_round_goes_on() {
        let dir = tempfile::tempdir().expect("root");
        let ccs = two_computers(dir.path());
        let agent = Agent::new(true, NOW - 60_000, true);
        let producer = producer(dir.path(), agent_skipping(&agent, "second"));
        write_switch(&ccs, IDENTITY);
        producer.codex_renewal_round(NOW).await;
        assert_eq!(agent.renewed_on(), [HERE.to_owned()], "{:?}", agent.calls());
    }

    #[cfg(unix)]
    fn producer_root(root: &std::path::Path) -> std::path::PathBuf {
        root.join("ccs")
    }

    #[cfg(unix)]
    fn write_switch(ccs: &std::path::Path, identity: &str) {
        use std::os::unix::fs::PermissionsExt;
        let file = ccs.join("logins-step3.json");
        let body = json!({
            "version": 1,
            "since": "2026-11-29T22:41:20Z",
            "codex": {"work": {"identity": identity, "email": "fixture@example.test"}},
            "claudeRenewalHost": "ubuntu",
        })
        .to_string();
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        let mut opened = options.open(&file).expect("switch");
        use std::io::Write;
        opened.write_all(body.as_bytes()).expect("switch body");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))
            .expect("switch mode");
    }
}
