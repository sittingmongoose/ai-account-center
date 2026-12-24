//! Asking Codex, through the agent, to renew a pinned login before its access token ends.
use super::{Producer, row_needs_reauth};
use aac_files::login_rollback::CodexPin;
use serde_json::{Value, json};

pub(super) const RENEW_VERB: &str = "codex-renew";

/// True when the inventory row carries a refresh token, so Codex has something to renew with.
pub(super) fn renewable(login: &Value) -> bool {
    login["_refreshTokenPresent"] == true
}

/// True when the inventory row says this login is inside the renewal lead and can be renewed.
pub(super) fn due(login: &Value, now: i64) -> bool {
    renewable(login)
        && login["_accessEndsAt"]
            .as_i64()
            .is_some_and(|ends| ends <= now.saturating_add(aac_agent::codex_renew::RENEW_DUE_MS))
}

pub(super) fn refused(reply: &(Option<Value>, Option<String>)) -> bool {
    row_needs_reauth(false, reply.1.as_deref(), reply.0.as_ref())
}

impl Producer {
    /// One reading of a codex login, renewing first when the login is due and once more after a
    /// refusal. Only the final reply is returned, so a row never flashes a sign-in it recovered from.
    pub(super) async fn codex_login_reply(
        &self,
        platform: &str,
        alias: Option<&str>,
        login: &Value,
        pin: &CodexPin,
        now: i64,
    ) -> (Option<Value>, Option<String>) {
        if due(login, now) {
            self.codex_renewed(platform, alias, pin).await;
            return self
                .read_primary_reply(platform, alias, "codex", login, now)
                .await;
        }
        let reply = self
            .read_primary_reply(platform, alias, "codex", login, now)
            .await;
        if !renewable(login) || !refused(&reply) || !self.codex_renewed(platform, alias, pin).await
        {
            return reply;
        }
        self.read_primary_reply(platform, alias, "codex", login, now)
            .await
    }

    async fn codex_renewed(&self, platform: &str, alias: Option<&str>, pin: &CodexPin) -> bool {
        self.ask(
            platform,
            alias,
            RENEW_VERB,
            &json!({"pinIdentity": pin.identity, "pinEmail": pin.email}),
        )
        .await
        .is_ok_and(|answer| answer["outcome"] == "renewed")
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::RENEW_VERB;
    use crate::account_usage::producer::{AskFixture, Producer};
    use crate::agent_transport::Agents;
    use aac_files::login_rollback::CodexPin;
    use serde_json::{Value, json};
    use std::sync::{Arc, Mutex};

    const NOW: i64 = 1_795_280_400_000;
    const DAY_MS: i64 = 86_400_000;
    const IDENTITY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn login(refresh: Option<bool>, ends_at: Option<i64>) -> Value {
        let mut row = json!({
            "locator": "1".repeat(64),
            "selectors": ["t3"],
            "identity": {"kind": "codex-principal-v1", "key": IDENTITY},
            "revision": "9".repeat(64),
            "email": "fixture@example.test",
        });
        if let Some(present) = refresh {
            row["_refreshTokenPresent"] = json!(present);
        }
        if let Some(ends) = ends_at {
            row["_accessEndsAt"] = json!(ends);
        }
        row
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
        producer
    }

    /// Every reading refuses until the renewal answers, so the second read proves the renewal.
    fn ending_login(asked: Arc<Mutex<Vec<String>>>) -> AskFixture {
        let renewed = Arc::new(Mutex::new(false));
        Arc::new(move |_, _, verb, args| {
            asked.lock().unwrap().push(verb.to_owned());
            if verb == RENEW_VERB {
                *renewed.lock().unwrap() = true;
                return Ok(json!({"outcome": "renewed", "endsAt": NOW + 10 * DAY_MS}));
            }
            let served = *renewed.lock().unwrap();
            Ok(json!({
                "version": 1,
                "action": "collect",
                "candidate": args["candidate"],
                "failureCode": if served { Value::Null } else { json!("needs_sign_in") },
                "sample": served.then(|| json!({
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
                })),
            }))
        })
    }

    fn pin() -> CodexPin {
        CodexPin {
            identity: IDENTITY.into(),
            email: "fixture@example.test".into(),
        }
    }

    #[tokio::test]
    async fn an_ended_login_is_renewed_and_read_in_the_same_pass() {
        let dir = tempfile::tempdir().expect("root");
        let asked = Arc::new(Mutex::new(Vec::new()));
        let producer = producer(dir.path(), ending_login(Arc::clone(&asked)));
        let row = login(Some(true), Some(NOW - 3_600_000));
        let (sample, failure) = producer
            .codex_login_reply("ubuntu", None, &row, &pin(), NOW)
            .await;
        assert_eq!(failure, None);
        assert_eq!(sample.expect("a reading after the renewal")["status"], "ok");
        assert_eq!(
            *asked.lock().unwrap(),
            [RENEW_VERB.to_owned(), "failover-collect".to_owned()],
            "one renewal, then one fresh reading"
        );
    }

    /// A reading that answers, which a renewal must never interrupt.
    fn healthy_login(asked: Arc<Mutex<Vec<String>>>) -> AskFixture {
        Arc::new(move |_, _, verb, args| {
            asked.lock().unwrap().push(verb.to_owned());
            Ok(json!({
                "version": 1,
                "action": "collect",
                "candidate": args["candidate"],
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

    #[tokio::test]
    async fn a_login_with_days_left_is_read_without_renewing() {
        let dir = tempfile::tempdir().expect("root");
        let asked = Arc::new(Mutex::new(Vec::new()));
        let producer = producer(dir.path(), healthy_login(Arc::clone(&asked)));
        let row = login(Some(true), Some(NOW + 4 * DAY_MS));
        let (sample, failure) = producer
            .codex_login_reply("ubuntu", None, &row, &pin(), NOW)
            .await;
        assert_eq!(failure, None);
        assert_eq!(sample.expect("a reading")["status"], "ok");
        assert_eq!(
            *asked.lock().unwrap(),
            ["failover-collect".to_owned()],
            "nothing is started while nothing is due"
        );
    }

    #[tokio::test]
    async fn an_agent_without_the_renewal_field_is_read_as_before() {
        let dir = tempfile::tempdir().expect("root");
        let asked = Arc::new(Mutex::new(Vec::new()));
        let producer = producer(dir.path(), ending_login(Arc::clone(&asked)));
        let row = login(None, None);
        let (sample, failure) = producer
            .codex_login_reply("ubuntu", None, &row, &pin(), NOW)
            .await;
        assert!(sample.is_none());
        assert_eq!(failure.as_deref(), Some("needs_sign_in"));
        assert_eq!(
            *asked.lock().unwrap(),
            ["failover-collect".to_owned()],
            "nothing is asked of an agent that cannot answer it"
        );
    }

    #[tokio::test]
    async fn a_refused_reading_with_a_refresh_token_renews_before_it_is_reported() {
        let dir = tempfile::tempdir().expect("root");
        let asked = Arc::new(Mutex::new(Vec::new()));
        let producer = producer(dir.path(), ending_login(Arc::clone(&asked)));
        let row = login(Some(true), Some(NOW + 5 * DAY_MS));
        let (sample, failure) = producer
            .codex_login_reply("ubuntu", None, &row, &pin(), NOW)
            .await;
        assert_eq!(failure, None);
        assert!(sample.is_some());
        assert!(asked.lock().unwrap().contains(&RENEW_VERB.to_owned()));
    }
}
