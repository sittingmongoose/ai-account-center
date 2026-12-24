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
