//! Asking Codex, through the agent, to renew a pinned login before its access token ends.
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

impl Producer {
    /// One reading of a codex login. When the reading is refused or the token has already ended, the
    /// login is renewed once and read again with the revision the renewal gave it. A fresh inventory
    /// comes back so the pass that asked keeps using it.
    pub(super) async fn codex_login_reply(
        &self,
        scope: &Scope,
        login: &Value,
        pin: &CodexPin,
        now: i64,
    ) -> ((Option<Value>, Option<String>), Option<Value>) {
        let (platform, alias) = scope.target();
        let reply = self
            .read_primary_reply(platform, alias, "codex", login, now)
            .await;
        if !renewable(login) || !(refused(&reply) || ended(login, now)) {
            return (reply, None);
        }
        if !self.codex_renewed(scope, pin, true).await {
            return (reply, None);
        }
        let Some(fresh) = self.inventory_of(scope).await else {
            return (reply, None);
        };
        match super::codex_instances::own_login(&Some(fresh.clone()), pin) {
            Ok(again) => (
                self.read_primary_reply(platform, alias, "codex", again, now)
                    .await,
                Some(fresh),
            ),
            Err(_) => (reply, Some(fresh)),
        }
    }

    /// Renew every pinned login that is due on every Linux computer AAC reads Codex from, one
    /// computer after another. A computer that cannot be read is skipped until the next round.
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
                let Ok(login) = super::codex_instances::own_login(&Some(inventory.clone()), pin)
                else {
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

    struct Agent {
        revision: AtomicU64,
        asked: Mutex<Vec<String>>,
        present: bool,
        ends: i64,
        answers: bool,
    }

    impl Agent {
        fn new(present: bool, ends: i64, answers: bool) -> Arc<Self> {
            Arc::new(Self {
                revision: AtomicU64::new(1),
                asked: Mutex::new(Vec::new()),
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
    }

    fn agent(agent: &Arc<Agent>) -> AskFixture {
        let held = Arc::clone(agent);
        Arc::new(move |_, _, verb, args| {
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
        let producer = producer(dir.path(), agent(&agent));
        let login = agent.login();
        let ((sample, failure), fresh) = producer
            .codex_login_reply(&primary(), &login, &pin(), NOW)
            .await;
        assert_eq!(failure, None, "{sample:?}");
        assert_eq!(
            sample.expect("the reading of the renewed login")["status"],
            "ok"
        );
        assert!(fresh.is_some(), "the pass keeps the fresh inventory");
        assert_eq!(
            agent.asked(),
            [
                "failover-collect".to_owned(),
                format!("{RENEW_VERB} refused"),
                "failover-collect".to_owned()
            ]
        );
    }

    #[tokio::test]
    async fn a_reading_with_days_left_is_never_interrupted() {
        let dir = tempfile::tempdir().expect("root");
        let agent = Agent::new(true, NOW + 4 * DAY_MS, true);
        let producer = producer(dir.path(), agent(&agent));
        let login = agent.login();
        let ((sample, failure), fresh) = producer
            .codex_login_reply(&primary(), &login, &pin(), NOW)
            .await;
        assert_eq!(failure, None);
        assert!(sample.is_some() && fresh.is_none());
        assert_eq!(agent.asked(), ["failover-collect".to_owned()]);
    }

    #[tokio::test]
    async fn an_agent_without_the_new_fields_is_read_as_before() {
        let dir = tempfile::tempdir().expect("root");
        let agent = Agent::new(false, 0, false);
        let producer = producer(dir.path(), agent(&agent));
        let login = agent.login();
        let ((sample, failure), fresh) = producer
            .codex_login_reply(&primary(), &login, &pin(), NOW)
            .await;
        assert!(sample.is_none());
        assert_eq!(failure.as_deref(), Some("needs_sign_in"));
        assert!(fresh.is_none());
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
        let producer = producer(dir.path(), agent(&agent));
        let login = agent.login();
        let ((sample, _), _) = producer
            .codex_login_reply(&primary(), &login, &pin(), NOW)
            .await;
        assert!(sample.is_none());
        assert_eq!(
            agent.asked(),
            [
                "failover-collect".to_owned(),
                format!("{RENEW_VERB} refused"),
                "failover-collect".to_owned()
            ],
            "the renewal is asked for by name, and read once more after it"
        );
    }

    #[tokio::test]
    async fn the_round_renews_each_pinned_login_that_is_due() {
        let dir = tempfile::tempdir().expect("root");
        let agent = Agent::new(true, NOW - 60_000, true);
        let producer = producer(dir.path(), agent(&agent));
        write_switch(&producer_root(dir.path()), IDENTITY);
        producer.codex_renewal_round(NOW).await;
        assert_eq!(
            agent.asked(),
            ["failover-inventory".to_owned(), RENEW_VERB.to_owned()]
        );
    }

    #[tokio::test]
    async fn the_round_leaves_a_login_that_is_not_due_alone() {
        let dir = tempfile::tempdir().expect("root");
        let agent = Agent::new(true, NOW + 5 * DAY_MS, true);
        let producer = producer(dir.path(), agent(&agent));
        write_switch(&producer_root(dir.path()), IDENTITY);
        producer.codex_renewal_round(NOW).await;
        assert_eq!(agent.asked(), ["failover-inventory".to_owned()]);
    }

    fn producer_root(root: &std::path::Path) -> std::path::PathBuf {
        root.join("ccs")
    }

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
