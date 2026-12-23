use super::codex_instances::Computers;
use super::observations::{Asked, Ending, Login};
use super::reading::{self, Grade};
use super::{FallbackComputer, Producer, identity_key, rows, valid_candidate};
use crate::antigravity_runtime::{RegistryRead, read_registry};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

const KIND: &str = "antigravity-subject";
const CACHED_MESSAGE: &str =
    "Live Antigravity usage is temporarily unavailable; showing the last saved sample.";
const NO_QUOTA_MESSAGE: &str =
    "The last answer said this Antigravity account has no quota, and no newer reading has arrived.";
const KEPT: [&str; 7] = [
    "sampledAt",
    "fetchedAt",
    "windows",
    "quotaMethod",
    "source",
    "platform",
    "host",
];
const READ: [&str; 4] = ["sampledAt", "fetchedAt", "windows", "quotaMethod"];

pub(super) struct Account {
    email: String,
    identity: Value,
    quota_key: String,
}

fn accounts(root: &Path) -> BTreeMap<String, Account> {
    match read_registry(root) {
        RegistryRead::Available(state) => state
            .profiles
            .iter()
            .map(|profile| {
                (
                    profile.id.clone(),
                    Account {
                        email: profile.email.clone(),
                        identity: json!({"kind": KIND, "key": profile.identity_key}),
                        quota_key: profile.identity_key.clone(),
                    },
                )
            })
            .collect(),
        RegistryRead::Absent | RegistryRead::Unreadable => BTreeMap::new(),
    }
}

fn reading_of(row: &Value) -> Value {
    let mut reading = json!({"status": row["status"]});
    for field in KEPT {
        if let Some(value) = row.get(field).filter(|value| !value.is_null()) {
            reading[field] = value.clone();
        }
    }
    reading
}

fn copied(template: &Value, from: &Value, fields: &[&str]) -> Value {
    let mut row = template.clone();
    if let Some(row) = row.as_object_mut() {
        for field in fields {
            match from.get(*field).filter(|value| !value.is_null()) {
                Some(value) => row.insert((*field).to_owned(), value.clone()),
                None => row.remove(*field),
            };
        }
        row.remove("cacheReason");
    }
    row
}

fn from_computer(row: &mut Value, (id, label): (&str, &str)) {
    row["source"] = json!(format!("Verified quota on {label} (fallback)"));
    row["host"] = json!(id);
    row["hostLabel"] = json!(label);
}

fn cached_row(template: &Value, saved: &reading::Saved, computers: &Computers) -> Option<Value> {
    let mut row = copied(template, &saved.reading, &KEPT);
    if let Some((id, _)) = &saved.host {
        let label = computers.label(id)?;
        from_computer(&mut row, (id, &label));
    }
    row["status"] = json!("cached");
    row["cacheReason"] = json!("read_failed");
    row["message"] = json!(CACHED_MESSAGE);
    Some(row)
}

fn fallback_row(template: &Value, found: &Found) -> Option<Value> {
    let sample = found.sample.as_ref()?;
    let mut shown = copied(template, sample, &READ);
    if shown["quotaMethod"] != aac_agent::agy_usage::METHOD_AGY_USAGE
        && let Some(fields) = shown.as_object_mut()
    {
        fields.remove("quotaMethod");
    }
    if found.grade == Grade::Fresh {
        shown["status"] = json!("ok");
        shown["message"] = Value::Null;
    } else {
        shown["status"] = json!("cached");
        shown["cacheReason"] = json!(if found.limited {
            "rate_limited"
        } else {
            "read_failed"
        });
        shown["message"] = json!(CACHED_MESSAGE);
    }
    from_computer(&mut shown, (&found.computer.id, &found.computer.label));
    Some(shown)
}

fn no_quota_row(template: &Value, computer: Option<&FallbackComputer>) -> Value {
    let mut answer = copied(template, &Value::Null, &READ);
    answer["status"] = json!("no_quota");
    answer["windows"] = json!([]);
    match computer {
        Some(computer) => {
            answer["message"] = Value::Null;
            from_computer(&mut answer, (&computer.id, &computer.label));
        }
        None => answer["message"] = json!(NO_QUOTA_MESSAGE),
    }
    answer
}

fn newest(shown: impl IntoIterator<Item = Value>) -> Option<Value> {
    shown
        .into_iter()
        .filter_map(|row| {
            let grade = reading::grade(Some(&row), None);
            let at = rows::stamp(&row["sampledAt"])?;
            (grade >= Grade::Stale).then_some((at, grade, row))
        })
        .max_by(|(at, grade, _), (other_at, other_grade, _)| {
            at.cmp(other_at).then(grade.cmp(other_grade))
        })
        .map(|(_, _, row)| row)
}

fn login<'a>(inventory: &'a Option<Value>, account: &Account) -> Option<&'a Value> {
    inventory
        .as_ref()?
        .get("candidates")?
        .as_array()?
        .iter()
        .filter(|row| {
            valid_candidate(row, "antigravity")
                && row["identity"]["kind"] == KIND
                && row["identity"]["key"] == account.identity["key"]
                && row["email"]
                    .as_str()
                    .is_some_and(|email| email.eq_ignore_ascii_case(&account.email))
        })
        .min_by(|a, b| a["locator"].as_str().cmp(&b["locator"].as_str()))
}

struct Found<'a> {
    computer: &'a FallbackComputer,
    sample: Option<Value>,
    grade: Grade,
    limited: bool,
    asked: Asked,
}

enum Search<'a> {
    Reading(Found<'a>),
    NoQuota(&'a FallbackComputer, Asked),
}

fn better<'a>(best: Option<Found<'a>>, found: Found<'a>) -> Found<'a> {
    match best {
        Some(best) if best.grade >= found.grade => best,
        _ => found,
    }
}

impl Producer {
    pub(super) async fn antigravity_rows(&self, shown: &[Value], now: i64) -> Vec<Value> {
        use futures_util::{StreamExt, stream};
        let shown_at = self.asked();
        if shown.is_empty() {
            return Vec::new();
        }
        let root = self.root.clone();
        let accounts = tokio::task::spawn_blocking(move || accounts(&root))
            .await
            .unwrap_or_default();
        let computers = Computers::new(self.agents.linux_usage_computers().await);
        let native: Vec<&str> = shown
            .iter()
            .flat_map(|row| {
                row["capabilities"]["antigravityHostIds"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
            })
            .collect();
        let fallbacks = Self::fallback_computers(&computers, &native);
        let (accounts, computers, fallbacks) = (&accounts, &computers, fallbacks.as_deref());
        stream::iter(shown.iter().cloned())
            .map(|row| async move {
                self.antigravity_row(row, shown_at, accounts, computers, fallbacks, now)
                    .await
            })
            .buffered(2)
            .collect()
            .await
    }

    async fn antigravity_held(&self, row: &Value, account: &Account, key: &str, now: i64) -> bool {
        if crate::antigravity_quota::rate_limited(row) || self.held(key, now).await {
            return true;
        }
        let root = self.root.clone();
        let quota_key = account.quota_key.clone();
        tokio::task::spawn_blocking(move || {
            crate::antigravity_quota::Cooldowns::default().read(&root, &quota_key, now) > now
        })
        .await
        .unwrap_or(true)
    }

    async fn end_account(&self, account: &Account, key: &str, ending: Ending<'_>, asked: Asked) {
        self.end_reading(key, &account.identity, ending, asked)
            .await;
    }

    async fn antigravity_search<'a>(
        &self,
        account: &Account,
        key: &str,
        computers: &'a [FallbackComputer],
        now: i64,
    ) -> Option<Search<'a>> {
        let mut best = None;
        for computer in computers {
            let there = Login {
                computer: Some(&computer.id),
                own: false,
            };
            let (listed, inventory) = self.fallback_inventory(computer, "antigravity").await;
            let Some(login) = login(inventory, account) else {
                if super::inventory_whole(inventory) {
                    self.end_account(account, key, Ending::SignedOut(there), *listed)
                        .await;
                }
                continue;
            };
            let asked = self.asked();
            let (sample, failure) = self
                .read_primary_reply("ubuntu", Some(&computer.id), "antigravity", login, now)
                .await;
            if failure.as_deref() == Some("inactive_subscription") {
                return Some(Search::NoQuota(computer, asked));
            }
            let grade = reading::grade(sample.as_ref(), failure.as_deref());
            if reading::login_refused(sample.as_ref(), failure.as_deref()) {
                self.end_account(account, key, Ending::Refused(there), asked)
                    .await;
            }
            let limited = failure.as_deref() == Some("rate_limited");
            let found = Found {
                computer,
                sample: sample.filter(|_| grade >= Grade::Stale),
                grade,
                limited,
                asked,
            };
            if grade == Grade::Fresh {
                return Some(Search::Reading(found));
            }
            best = Some(better(best, found));
            if limited {
                break;
            }
        }
        best.map(Search::Reading)
    }

    async fn antigravity_row(
        &self,
        row: Value,
        shown_at: Asked,
        accounts: &BTreeMap<String, Account>,
        computers: &Computers,
        fallbacks: Option<&[FallbackComputer]>,
        now: i64,
    ) -> Value {
        let Some(account) = row["capabilities"]["antigravityProfileId"]
            .as_str()
            .and_then(|id| accounts.get(id))
            .filter(|account| {
                row["email"]
                    .as_str()
                    .is_some_and(|email| email.eq_ignore_ascii_case(&account.email))
            })
        else {
            return row;
        };
        let key = identity_key(&self.root, "antigravity", &account.identity);
        match reading::grade(Some(&row), None) {
            Grade::Fresh => {
                let record = reading::saved_record(
                    &key,
                    &account.identity,
                    &reading_of(&row),
                    json!({"email": account.email}),
                    None,
                );
                self.keep_observation(key, record, shown_at).await;
                return row;
            }
            Grade::Refused if row["status"] == "no_quota" => {
                let seen = reading::moment(&row["sampledAt"]);
                self.end_account(account, &key, Ending::NoQuota { seen }, shown_at)
                    .await;
                return row;
            }
            Grade::Refused => {
                self.end_account(account, &key, Ending::Refused(Login::OWN), shown_at)
                    .await;
                return row;
            }
            _ => {}
        }
        let search = match fallbacks {
            Some(fallbacks) if !self.antigravity_held(&row, account, &key, now).await => {
                self.antigravity_search(account, &key, fallbacks, now).await
            }
            _ => None,
        };
        let mut recovered = None;
        match search {
            Some(Search::NoQuota(computer, asked)) => {
                let seen = reading::moment(&row["sampledAt"]);
                self.end_account(account, &key, Ending::NoQuota { seen }, asked)
                    .await;
                return no_quota_row(&row, Some(computer));
            }
            Some(Search::Reading(found)) => {
                recovered = fallback_row(&row, &found);
                if let Some(shown) = recovered.as_ref().filter(|_| found.grade == Grade::Fresh) {
                    let record = reading::saved_record(
                        &key,
                        &account.identity,
                        &reading_of(shown),
                        json!({"email": account.email}),
                        Some((&found.computer.id, &found.computer.label)),
                    );
                    self.keep_observation(key.clone(), record, found.asked)
                        .await;
                }
            }
            None => {}
        }
        let stored = self.saved_observation(&key).await;
        let no_quota = reading::no_quota_through(stored.as_ref());
        let saved = reading::saved(stored, &key, &account.identity, now)
            .and_then(|saved| cached_row(&row, &saved, computers));
        let after_refusal = |shown: &Value| match no_quota {
            Some(Some(through)) => {
                reading::moment(&shown["sampledAt"]).is_some_and(|at| at > through)
            }
            Some(None) | None => true,
        };
        let candidates = recovered.into_iter().chain(saved).chain([row.clone()]);
        match newest(candidates.filter(after_refusal)) {
            Some(shown) => shown,
            None if no_quota.is_some() => no_quota_row(&row, None),
            None => row,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::account_usage::producer::Producer;
    use crate::account_usage::producer::tests::{State, others};
    use serde_json::{Value, json};
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    const EMAIL: &str = "alpha@example.test";
    const SUBJECT: &str = "104729";
    const PROFILE: &str = "alpha";

    fn identity_key(email: &str, subject: &str) -> String {
        aac_core::sha256_hex(json!(["antigravity", email, subject]).to_string())
    }

    fn now_ms() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("test fixture")
            .as_millis() as i64
    }

    fn iso(ms: i64) -> String {
        aac_num::ecma::to_iso_string(ms).expect("test fixture")
    }

    #[cfg(unix)]
    fn private(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
            .expect("test fixture");
    }

    #[cfg(not(unix))]
    fn private(_path: &Path, _mode: u32) {}

    fn fixture_root() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("test fixture");
        let root = std::fs::canonicalize(dir.path()).expect("test fixture");
        private(&root, 0o700);
        let profiles = root.join("antigravity-profiles");
        std::fs::create_dir(&profiles).expect("test fixture");
        private(&profiles, 0o700);
        let identity = json!({
            "email": EMAIL, "subject": SUBJECT,
            "verifiedAt": "2026-12-01T00:00:00.000Z", "source": "provider-userinfo"
        });
        let file = profiles.join("registry-000000000001.json");
        std::fs::write(
            &file,
            json!({
                "version": 1, "revision": 1, "active": null, "transaction": null,
                "profiles": [{
                    "id": PROFILE, "email": EMAIL,
                    "identityKey": identity_key(EMAIL, SUBJECT),
                    "credential": {
                        "fingerprint": "f".repeat(64), "format": "antigravity-oauth",
                        "identity": identity, "savedAt": "2026-12-01T00:00:00.000Z"
                    }
                }]
            })
            .to_string(),
        )
        .expect("test fixture");
        private(&file, 0o600);
        (dir, root)
    }

    fn quota_row(status: &str, sampled_at: Option<&str>, used: f64) -> Value {
        let measured = sampled_at.is_some();
        json!({
            "id": format!("antigravity:profile:{PROFILE}"),
            "provider": "antigravity", "providerLabel": "Antigravity",
            "label": EMAIL, "email": EMAIL, "platform": "ubuntu",
            "source": "Antigravity saved login on Ubuntu",
            "status": status, "message": null,
            "fetchedAt": sampled_at, "sampledAt": sampled_at, "isActive": false,
            "windows": if measured {
                json!([{"key":"gemini-5h","label":"Gemini Models · 5-hour","usedPercent":used}])
            } else {
                json!([])
            },
            "quotaMethod": "agy-usage",
            "capabilities": {
                "codexProfile": null, "claudeProfileId": null, "claudePlatforms": [],
                "antigravityProfileId": PROFILE, "antigravityHostIds": ["ubuntu"]
            }
        })
    }

    type Reply = Arc<dyn Fn(&str, &str, &Value) -> Result<Value, &'static str> + Send + Sync>;

    struct Computers {
        producer: Producer,
        calls: Arc<Mutex<Vec<String>>>,
    }

    impl Computers {
        fn new(root: &Path, reply: Reply) -> Self {
            let agents =
                crate::agent_transport::Agents::new(root.to_path_buf()).with_fixture_registry();
            let mut producer = Producer::shared(
                root.to_path_buf(),
                super::super::tests::collection_owners(),
                Arc::new(agents),
                Arc::default(),
                Arc::default(),
            )
            .with_home(None);
            let calls = Arc::new(Mutex::new(Vec::new()));
            let recorded = calls.clone();
            producer.ask_fixture = Some(Arc::new(move |platform, alias, verb, args| {
                assert_eq!(platform, "ubuntu");
                assert_eq!(args["provider"], "antigravity");
                let host = alias.expect("another computer");
                recorded
                    .lock()
                    .expect("calls")
                    .push(format!("{host}:{}", verb.trim_start_matches("failover-")));
                reply(host, verb, args)
            }));
            Self { producer, calls }
        }

        fn calls(&self) -> Vec<String> {
            std::mem::take(&mut *self.calls.lock().expect("calls"))
        }

        async fn shown(&self, row: Value) -> Value {
            self.producer.antigravity_rows(&[row], now_ms()).await[0].clone()
        }
    }

    fn signed_in(identity: String, at: i64, used: f64) -> Reply {
        on_1070ti(identity, move |args| {
            let at = iso(at);
            Ok(json!({
                "version":1,"action":"collect","candidate":args["candidate"],"failureCode":null,
                "sample":{"status":"ok","email":EMAIL,"sampledAt":at,"fetchedAt":at,
                    "quotaMethod":"agy-usage",
                    "windows":[{"key":"cli-gemini-5h","label":"Gemini Models · 5-hour","usedPercent":used}]}
            }))
        })
    }

    fn failing(code: &'static str) -> Reply {
        on_1070ti(identity_key(EMAIL, SUBJECT), move |args| {
            Ok(json!({
                "version":1,"action":"collect","candidate":args["candidate"],
                "failureCode":code,"retryAfterSeconds":600,"sample":null
            }))
        })
    }

    fn on_1070ti(
        identity: String,
        collect: impl Fn(&Value) -> Result<Value, &'static str> + Send + Sync + 'static,
    ) -> Reply {
        Arc::new(move |host, verb, args| match (host, verb) {
            ("1070ti", "failover-inventory") => Ok(json!({
                "version":1,"action":"inventory","candidates":[{
                    "locator":"1".repeat(64),"selectors":["t3"],"revision":"2".repeat(64),
                    "identity":{"kind":"antigravity-subject","key":identity},"email":EMAIL
                }]
            })),
            ("1070ti", "failover-collect") => collect(args),
            (_, "failover-inventory") => {
                Ok(json!({"version":1,"action":"inventory","candidates":[]}))
            }
            _ => panic!("unexpected call {host} {verb}"),
        })
    }

    fn down() -> Reply {
        Arc::new(|_, _, _| Err("transport fixture unavailable"))
    }

    const SEARCH: [&str; 4] = [
        "nas1:inventory",
        "odroid:inventory",
        "1070ti:inventory",
        "1070ti:collect",
    ];

    #[tokio::test]
    async fn an_antigravity_account_is_read_through_its_t3_sign_in_while_the_vm_is_down() {
        let (_dir, root) = fixture_root();
        let computers = Computers::new(
            &root,
            signed_in(identity_key(EMAIL, SUBJECT), now_ms(), 37.0),
        );
        let row = computers.shown(quota_row("error", None, 0.0)).await;
        assert_eq!(row["status"], "ok", "{row}");
        assert_eq!(row["windows"][0]["usedPercent"], 37.0, "{row}");
        assert_eq!(row["windows"][0]["key"], "cli-gemini-5h", "{row}");
        assert_eq!(row["quotaMethod"], "agy-usage", "{row}");
        assert_eq!(
            row["source"], "Verified quota on 1070ti (fallback)",
            "{row}"
        );
        assert_eq!(row["hostLabel"], "1070ti", "{row}");
        assert_eq!(computers.calls(), SEARCH);
    }

    #[tokio::test]
    async fn a_fresh_vm_reading_never_asks_another_computer() {
        let (_dir, root) = fixture_root();
        let computers = Computers::new(
            &root,
            signed_in(identity_key(EMAIL, SUBJECT), now_ms(), 37.0),
        );
        let at = iso(now_ms());
        let row = computers.shown(quota_row("ok", Some(&at), 12.0)).await;
        assert_eq!(row["status"], "ok", "{row}");
        assert_eq!(row["windows"][0]["usedPercent"], 12.0, "{row}");
        assert_eq!(row["source"], "Antigravity saved login on Ubuntu");
        assert!(computers.calls().is_empty());
    }

    #[tokio::test]
    async fn a_definite_answer_from_the_vm_is_never_replaced() {
        for status in ["needs_sign_in", "no_quota"] {
            let (_dir, root) = fixture_root();
            let computers = Computers::new(
                &root,
                signed_in(identity_key(EMAIL, SUBJECT), now_ms(), 37.0),
            );
            let row = computers.shown(quota_row(status, None, 0.0)).await;
            assert_eq!(row["status"], status, "{row}");
            assert!(computers.calls().is_empty(), "{status}");
        }
    }

    #[tokio::test]
    async fn a_t3_sign_in_for_another_google_account_is_never_read() {
        let (_dir, root) = fixture_root();
        let computers = Computers::new(
            &root,
            signed_in(identity_key(EMAIL, "999983"), now_ms(), 37.0),
        );
        let row = computers.shown(quota_row("error", None, 0.0)).await;
        assert_ne!(row["status"], "ok", "{row}");
        assert_eq!(row["windows"], json!([]), "{row}");
        assert_eq!(computers.calls(), SEARCH[..3]);
    }

    #[tokio::test]
    async fn a_row_for_another_account_is_never_read_elsewhere_or_saved() {
        let (_dir, root) = fixture_root();
        let computers = Computers::new(
            &root,
            signed_in(identity_key(EMAIL, SUBJECT), now_ms(), 37.0),
        );
        let at = iso(now_ms());
        let mut other = quota_row("ok", Some(&at), 12.0);
        other["email"] = json!("beta@example.test");
        computers.shown(other.clone()).await;
        other["status"] = json!("error");
        other["windows"] = json!([]);
        let row = computers.shown(other).await;
        assert_eq!(row["status"], "error", "{row}");
        assert!(computers.calls().is_empty());

        let mut cased = quota_row("error", None, 0.0);
        cased["email"] = json!(EMAIL.to_uppercase());
        let row = computers.shown(cased).await;
        assert_eq!(row["status"], "ok", "{row}");
        assert_eq!(computers.calls(), SEARCH);
    }

    #[tokio::test]
    async fn a_rate_limited_account_never_asks_another_computer() {
        let at = iso(now_ms() - 60_000);
        let mut cached = quota_row("cached", Some(&at), 12.0);
        cached["cacheReason"] = json!("rate_limited");
        let mut uncached = quota_row("error", None, 0.0);
        uncached["message"] =
            json!("Antigravity rate limited this account; AAC waits before reading it again.");
        for (why, row) in [
            ("a held saved reading", cached),
            ("a hold with no reading", uncached),
        ] {
            let (_dir, root) = fixture_root();
            let computers = Computers::new(
                &root,
                signed_in(identity_key(EMAIL, SUBJECT), now_ms(), 37.0),
            );
            let row = computers.shown(row).await;
            assert_ne!(row["status"], "ok", "{why}: {row}");
            assert!(computers.calls().is_empty(), "{why}");
        }

        let (_dir, root) = fixture_root();
        let now = now_ms();
        crate::antigravity_quota::Cooldowns::default().hold(
            &root,
            &identity_key(EMAIL, SUBJECT),
            now + 600_000,
            now,
        );
        let computers = Computers::new(&root, signed_in(identity_key(EMAIL, SUBJECT), now, 37.0));
        let row = computers.shown(quota_row("error", None, 0.0)).await;
        assert_ne!(row["status"], "ok", "the VM's own hold: {row}");
        assert!(computers.calls().is_empty());

        let (_dir, root) = fixture_root();
        let computers = Computers::new(&root, failing("rate_limited"));
        computers.shown(quota_row("error", None, 0.0)).await;
        assert_eq!(computers.calls(), SEARCH);
        computers.shown(quota_row("error", None, 0.0)).await;
        assert!(
            computers.calls().is_empty(),
            "the 1070ti's limit holds the account"
        );

        let (_dir, root) = fixture_root();
        let computers = Computers::new(
            &root,
            signed_in(identity_key(EMAIL, SUBJECT), now_ms(), 37.0),
        );
        let mut failed = quota_row("cached", Some(&at), 12.0);
        failed["cacheReason"] = json!("read_failed");
        let row = computers.shown(failed).await;
        assert_eq!(row["status"], "ok", "a failed read is not a hold: {row}");
    }

    #[tokio::test]
    async fn the_last_good_reading_survives_a_dashboard_restart() {
        let (_dir, root) = fixture_root();
        let at = iso(now_ms());
        let first = Computers::new(&root, down())
            .shown(quota_row("ok", Some(&at), 12.0))
            .await;
        assert_eq!(first["status"], "ok", "{first}");
        let restarted = Computers::new(&root, down());
        let row = restarted.shown(quota_row("error", None, 0.0)).await;
        assert_eq!(row["status"], "cached", "{row}");
        assert_eq!(row["windows"][0]["usedPercent"], 12.0, "{row}");
        assert_eq!(row["sampledAt"], json!(at), "{row}");
        assert_eq!(row["source"], "Antigravity saved login on Ubuntu", "{row}");
        assert_eq!(
            row["message"],
            "Live Antigravity usage is temporarily unavailable; showing the last saved sample."
        );

        let (_dir, root) = fixture_root();
        let fallback = Computers::new(
            &root,
            signed_in(identity_key(EMAIL, SUBJECT), now_ms(), 37.0),
        );
        fallback.shown(quota_row("error", None, 0.0)).await;
        let row = Computers::new(&root, down())
            .shown(quota_row("error", None, 0.0))
            .await;
        assert_eq!(row["status"], "cached", "{row}");
        assert_eq!(row["windows"][0]["usedPercent"], 37.0, "{row}");
        assert_eq!(
            row["source"], "Verified quota on 1070ti (fallback)",
            "{row}"
        );
    }

    #[tokio::test]
    async fn the_saved_view_shows_the_last_reading_while_a_read_is_in_progress() {
        let (_dir, root) = fixture_root();
        let credential = b"fixture-credential";
        let fingerprint = aac_core::sha256_hex(credential);
        let registry = root.join("antigravity-profiles/registry-000000000001.json");
        let text = std::fs::read_to_string(&registry).expect("test fixture");
        std::fs::write(&registry, text.replace(&"f".repeat(64), &fingerprint))
            .expect("test fixture");
        let mut folder = root.clone();
        for part in ["antigravity-instances", PROFILE, "ubuntu"] {
            folder.push(part);
            std::fs::create_dir(&folder).expect("test fixture");
            private(&folder, 0o700);
        }
        let file = folder.join(format!("credential-{fingerprint}.bin"));
        std::fs::write(&file, credential).expect("test fixture");
        private(&file, 0o600);

        let host = crate::antigravity_host::Host::native(&root, &root);
        let _reading = host.read_in_progress();
        let saved_view = async || {
            let rows = host.saved_accounts(now_ms()).expect("saved profiles");
            let restarted = Computers::new(&root, signed_in(identity_key(EMAIL, SUBJECT), 0, 0.0));
            let shown = restarted
                .producer
                .saved_view()
                .antigravity_rows(&rows, now_ms())
                .await;
            assert!(restarted.calls().is_empty(), "the saved view asks nobody");
            assert_eq!(shown.len(), 1, "{shown:?}");
            shown[0].clone()
        };

        let unread = saved_view().await;
        assert_eq!(unread["status"], "unavailable", "{unread}");
        assert_eq!(unread["windows"], json!([]), "{unread}");

        let at = iso(now_ms() - 3_600_000);
        Computers::new(&root, down())
            .shown(quota_row("ok", Some(&at), 12.0))
            .await;
        let saved = saved_view().await;
        assert_eq!(saved["status"], "cached", "{saved}");
        assert_eq!(saved["windows"][0]["usedPercent"], 12.0, "{saved}");
        assert_eq!(saved["sampledAt"], json!(at), "{saved}");
    }

    #[tokio::test]
    async fn a_refusal_forgets_the_readings_it_makes_untrue() {
        let (_dir, root) = fixture_root();
        let earlier = now_ms() - 120_000;
        Computers::new(
            &root,
            signed_in(identity_key(EMAIL, SUBJECT), earlier, 37.0),
        )
        .shown(quota_row("error", None, 0.0))
        .await;
        let row = Computers::new(&root, down())
            .shown(quota_row("no_quota", None, 0.0))
            .await;
        assert_eq!(row["status"], "no_quota", "{row}");
        let row = Computers::new(&root, down())
            .shown(quota_row("error", None, 0.0))
            .await;
        assert_eq!(
            row["windows"],
            json!([]),
            "no quota covers the 1070ti's old reading: {row}"
        );
        assert_ne!(row["status"], "cached", "{row}");

        let (_dir, root) = fixture_root();
        Computers::new(
            &root,
            signed_in(identity_key(EMAIL, SUBJECT), earlier, 37.0),
        )
        .shown(quota_row("error", None, 0.0))
        .await;
        Computers::new(&root, down())
            .shown(quota_row("needs_sign_in", None, 0.0))
            .await;
        let row = Computers::new(&root, down())
            .shown(quota_row("error", None, 0.0))
            .await;
        assert_eq!(
            row["source"], "Verified quota on 1070ti (fallback)",
            "the VM's sign-in says nothing about the 1070ti's: {row}"
        );

        let (_dir, root) = fixture_root();
        let at = iso(now_ms() - 60_000);
        Computers::new(&root, down())
            .shown(quota_row("ok", Some(&at), 12.0))
            .await;
        for status in ["needs_sign_in", "no_quota"] {
            Computers::new(&root, down())
                .shown(quota_row(status, None, 0.0))
                .await;
            let row = Computers::new(&root, down())
                .shown(quota_row("error", None, 0.0))
                .await;
            assert_ne!(row["status"], "cached", "{status}: {row}");
        }
        let later = iso(now_ms());
        Computers::new(&root, down())
            .shown(quota_row("ok", Some(&later), 18.0))
            .await;
        let row = Computers::new(&root, down())
            .shown(quota_row("error", None, 0.0))
            .await;
        assert_eq!(
            row["status"], "cached",
            "a reading after the refusal is kept: {row}"
        );
        assert_eq!(row["windows"][0]["usedPercent"], 18.0, "{row}");
    }

    #[tokio::test]
    async fn a_plan_without_quota_on_the_1070ti_is_shown_not_an_old_reading() {
        let (_dir, root) = fixture_root();
        Computers::new(
            &root,
            signed_in(identity_key(EMAIL, SUBJECT), now_ms() - 120_000, 37.0),
        )
        .shown(quota_row("error", None, 0.0))
        .await;
        let at = iso(now_ms() - 60_000);
        Computers::new(&root, down())
            .shown(quota_row("ok", Some(&at), 12.0))
            .await;
        let computers = Computers::new(&root, failing("inactive_subscription"));
        let row = computers.shown(quota_row("error", None, 0.0)).await;
        assert_eq!(row["status"], "no_quota", "{row}");
        assert_eq!(row["windows"], json!([]), "{row}");
        assert_eq!(
            row["source"], "Verified quota on 1070ti (fallback)",
            "{row}"
        );
        let row = Computers::new(&root, down())
            .shown(quota_row("error", None, 0.0))
            .await;
        assert_ne!(row["status"], "cached", "{row}");
    }

    #[tokio::test]
    async fn a_refused_t3_sign_in_forgets_only_its_own_reading() {
        let (_dir, root) = fixture_root();
        Computers::new(
            &root,
            signed_in(identity_key(EMAIL, SUBJECT), now_ms() - 60_000, 37.0),
        )
        .shown(quota_row("error", None, 0.0))
        .await;
        let row = Computers::new(&root, failing("needs_sign_in"))
            .shown(quota_row("error", None, 0.0))
            .await;
        assert_ne!(row["status"], "cached", "{row}");
        assert_eq!(row["windows"], json!([]), "{row}");
    }

    async fn assert_reading_stays_away(root: &Path, why: &str) {
        for restart in 1..=2 {
            let computers = Computers::new(root, down());
            let saved = computers
                .producer
                .saved_view()
                .antigravity_rows(&[quota_row("unavailable", None, 0.0)], now_ms())
                .await[0]
                .clone();
            assert_ne!(saved["status"], "cached", "{why} {restart}: {saved}");
            assert_eq!(saved["windows"], json!([]), "{why} {restart}: {saved}");
        }
    }

    async fn read_on_the_1070ti(root: &Path) {
        let row = Computers::new(
            root,
            signed_in(identity_key(EMAIL, SUBJECT), now_ms() - 60_000, 37.0),
        )
        .shown(quota_row("error", None, 0.0))
        .await;
        assert_eq!(row["status"], "ok", "{row}");
    }

    fn listing(incomplete: Value) -> Reply {
        Arc::new(move |_, verb, _| {
            assert_eq!(verb, "failover-inventory");
            Ok(json!({"version":1,"action":"inventory","candidates":[],
                "incompleteSelectors":incomplete}))
        })
    }

    #[tokio::test]
    async fn a_t3_sign_in_that_is_gone_takes_its_reading_with_it() {
        let (_dir, root) = fixture_root();
        read_on_the_1070ti(&root).await;
        let row = Computers::new(&root, listing(json!([])))
            .shown(quota_row("error", None, 0.0))
            .await;
        assert_ne!(row["status"], "cached", "{row}");
        let row = Computers::new(&root, down())
            .shown(quota_row("error", None, 0.0))
            .await;
        assert_ne!(row["status"], "cached", "{row}");
        assert_reading_stays_away(&root, "signed out on the 1070ti").await;

        for (why, reply) in [
            ("unreachable", down()),
            ("not fully listed", listing(json!(["t3"]))),
        ] {
            let (_dir, root) = fixture_root();
            read_on_the_1070ti(&root).await;
            for _ in 1..=2 {
                let row = Computers::new(&root, reply.clone())
                    .shown(quota_row("error", None, 0.0))
                    .await;
                assert_eq!(row["status"], "cached", "{why}: {row}");
                assert_eq!(row["windows"][0]["usedPercent"], 37.0, "{why}: {row}");
            }
        }
    }

    #[tokio::test]
    async fn a_refused_vm_sign_in_is_not_covered_by_another_computers_reading_after_a_restart() {
        let (_dir, root) = fixture_root();
        read_on_the_1070ti(&root).await;
        let row = Computers::new(&root, down())
            .shown(quota_row("needs_sign_in", None, 0.0))
            .await;
        assert_eq!(row["status"], "needs_sign_in", "{row}");
        assert_reading_stays_away(&root, "refused on the VM").await;

        read_on_the_1070ti(&root).await;
        let saved = saved_row(&root).await;
        assert_eq!(
            saved["status"], "cached",
            "a question asked after the refusal counts, whatever time its answer carries: {saved}"
        );
        assert_eq!(saved["windows"][0]["usedPercent"], 37.0, "{saved}");
    }

    async fn saved_row(root: &Path) -> Value {
        Computers::new(root, down())
            .producer
            .saved_view()
            .antigravity_rows(&[quota_row("unavailable", None, 0.0)], now_ms())
            .await[0]
            .clone()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_reading_asked_before_the_vms_refusal_is_not_shown_after_a_restart() {
        for (refused_first, why) in [(false, "asked before"), (true, "asked after")] {
            let (_dir, root) = fixture_root();
            let quiet = Computers::new(&root, down());
            let mut asking = quiet.producer.clone();
            let refusing = quiet.producer.clone();
            let refuse = move || {
                tokio::task::block_in_place(|| {
                    tokio::runtime::Handle::current().block_on(
                        refusing
                            .antigravity_rows(&[quota_row("needs_sign_in", None, 0.0)], now_ms()),
                    )
                });
            };
            if refused_first {
                refuse();
            }
            let reply = replying(move |args| {
                if !refused_first {
                    refuse();
                }
                Ok(json!({
                    "version":1,"action":"collect","candidate":args["candidate"],
                    "failureCode":null,"sample":sample_at(now_ms() + 3_000, 37.0)
                }))
            });
            asking.ask_fixture = Some(Arc::new(move |_, alias, verb, args| {
                reply(alias.expect("another computer"), verb, args)
            }));
            let row = asking
                .antigravity_rows(&[quota_row("error", None, 0.0)], now_ms())
                .await[0]
                .clone();
            assert_eq!(row["status"], "ok", "{why}: {row}");
            let saved = saved_row(&root).await;
            assert_eq!(saved["status"] == "cached", refused_first, "{why}: {saved}");
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Quota {
        None,
        Of(State),
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_rule_holds_through_every_two_passes_and_restarts() {
        use futures_util::{StreamExt, stream};
        let quiet = [Quota::Of(State::Unreachable); 2];
        let mut searched: Vec<[Quota; 2]> = others()
            .into_iter()
            .map(|others| others.map(Quota::Of))
            .collect();
        searched.push([Quota::None, Quota::Of(State::Unreachable)]);
        for first in [State::Refuses, State::SignedOut, State::Unreachable] {
            searched.push([Quota::Of(first), Quota::None]);
        }
        let mut worlds = vec![
            (Quota::Of(State::Reads { clock: 0 }), quiet),
            (Quota::Of(State::Refuses), quiet),
            (Quota::None, quiet),
        ];
        worlds.extend(
            searched
                .into_iter()
                .map(|others| (Quota::Of(State::Unreachable), others)),
        );
        let mut walks = Vec::new();
        for first in &worlds {
            for second in &worlds {
                for restart in [false, true] {
                    walks.push(([*first, *second], restart));
                }
            }
        }
        assert_eq!(walks.len(), 1_152);
        stream::iter(walks)
            .map(|(passes, restart)| tokio::spawn(two_passes(passes, restart)))
            .buffer_unordered(8)
            .for_each(|done| async { done.expect("one walk") })
            .await;
    }

    async fn two_passes(passes: [(Quota, [Quota; 2]); 2], restart: bool) {
        use crate::account_usage::producer::observations::tests::{Answer, Model, OWN};
        let (_dir, root) = fixture_root();
        let mut producer = Computers::new(&root, down()).producer;
        let mut model = Model::default();
        let mut asked = 0;
        for (pass, (own, others)) in passes.into_iter().enumerate() {
            if restart && pass == 1 {
                producer = Computers::new(&root, down()).producer;
            }
            let now = now_ms();
            let used = move |host: &str| match host {
                OWN => 10 * pass as u32 + 11,
                "nas1" => 10 * pass as u32 + 12,
                _ => 10 * pass as u32 + 13,
            };
            let state = move |host: &str| match host {
                OWN => own,
                "nas1" => others[0],
                "1070ti" => others[1],
                _ => Quota::Of(State::SignedOut),
            };
            producer.ask_fixture = Some(Arc::new(move |_, alias, verb, args| {
                let host = alias.expect("another computer");
                let failure = match state(host) {
                    Quota::Of(State::Unreachable) => return Err("transport fixture unavailable"),
                    Quota::Of(State::SignedOut) => {
                        return Ok(json!({"version":1,"action":"inventory","candidates":[]}));
                    }
                    Quota::Of(State::Refuses) => Some("needs_sign_in"),
                    Quota::Of(State::Reads { .. }) => None,
                    Quota::None => Some("inactive_subscription"),
                };
                if verb == "failover-inventory" {
                    return Ok(json!({
                        "version":1,"action":"inventory","candidates":[{
                            "locator":"1".repeat(64),"selectors":["t3"],"revision":"2".repeat(64),
                            "identity":{"kind":"antigravity-subject",
                                "key":identity_key(EMAIL, SUBJECT)},
                            "email":EMAIL
                        }]
                    }));
                }
                let sample = match state(host) {
                    Quota::Of(State::Reads { clock }) => {
                        sample_at(now + clock, f64::from(used(host)))
                    }
                    _ => Value::Null,
                };
                Ok(
                    json!({"version":1,"action":"collect","candidate":args["candidate"],
                    "failureCode":failure,"sample":sample}),
                )
            }));
            let at = iso(now);
            let row = match own {
                Quota::Of(State::Reads { .. }) => quota_row("ok", Some(&at), f64::from(used(OWN))),
                Quota::Of(State::Refuses) => quota_row("needs_sign_in", None, 0.0),
                Quota::None => quota_row("no_quota", None, 0.0),
                Quota::Of(_) => quota_row("error", None, 0.0),
            };
            producer.antigravity_rows(&[row], now).await;
            for login in [OWN, "nas1", "1070ti"] {
                asked += 1;
                let answer = match state(login) {
                    Quota::Of(State::Unreachable) => continue,
                    Quota::Of(State::SignedOut) => Answer::SignedOut,
                    Quota::Of(State::Refuses) => Answer::Refused,
                    Quota::Of(State::Reads { .. }) => Answer::Reading { used: used(login) },
                    Quota::None => Answer::NoQuota,
                };
                model.hear(login, answer, asked);
                if login == OWN || matches!(answer, Answer::Reading { .. } | Answer::NoQuota) {
                    break;
                }
            }
        }
        for at in 1..=2 {
            let saved = saved_row(&root).await;
            let shown = (
                saved["windows"][0]["usedPercent"].as_f64(),
                saved["status"] == "no_quota",
            );
            let expected = (
                model
                    .before_anyone_is_asked()
                    .map(|kept| f64::from(kept.used)),
                model.no_quota,
            );
            assert_eq!(
                shown, expected,
                "restart {at} after {passes:?} {restart}: {saved}"
            );
        }
    }

    #[tokio::test]
    async fn the_vms_own_reading_ends_when_its_sign_in_is_refused() {
        let (_dir, root) = fixture_root();
        let at = iso(now_ms() - 60_000);
        Computers::new(&root, down())
            .shown(quota_row("ok", Some(&at), 12.0))
            .await;
        Computers::new(&root, listing(json!([])))
            .shown(quota_row("error", None, 0.0))
            .await;
        let row = Computers::new(&root, down())
            .shown(quota_row("error", None, 0.0))
            .await;
        assert_eq!(
            row["windows"][0]["usedPercent"], 12.0,
            "other computers' lists say nothing about the VM's: {row}"
        );
        Computers::new(&root, down())
            .shown(quota_row("needs_sign_in", None, 0.0))
            .await;
        assert_reading_stays_away(&root, "refused").await;
    }

    fn replying(
        collect: impl Fn(&Value) -> Result<Value, &'static str> + Send + Sync + 'static,
    ) -> Reply {
        on_1070ti(identity_key(EMAIL, SUBJECT), collect)
    }

    fn sample_at(at: i64, used: f64) -> Value {
        let at = iso(at);
        json!({"status":"ok","email":EMAIL,"sampledAt":at,"fetchedAt":at,
            "quotaMethod":"agy-usage",
            "windows":[{"key":"cli-gemini-5h","label":"Gemini Models · 5-hour","usedPercent":used}]})
    }

    #[tokio::test]
    async fn a_plan_without_quota_is_not_hidden_by_the_vms_older_cached_reading() {
        let (_dir, root) = fixture_root();
        let at = iso(now_ms() - 120_000);
        Computers::new(&root, down())
            .shown(quota_row("ok", Some(&at), 12.0))
            .await;
        let row = Computers::new(&root, failing("inactive_subscription"))
            .shown(quota_row("cached", Some(&at), 12.0))
            .await;
        assert_eq!(row["status"], "no_quota", "{row}");
        let row = Computers::new(&root, down())
            .shown(quota_row("cached", Some(&at), 12.0))
            .await;
        assert_eq!(
            row["status"], "no_quota",
            "the VM's older cached reading does not cover the refusal: {row}"
        );
        assert_eq!(row["windows"], json!([]), "{row}");
        assert_eq!(row["message"], super::NO_QUOTA_MESSAGE, "{row}");

        let later = iso(now_ms() + 1_000);
        let row = Computers::new(&root, down())
            .shown(quota_row("ok", Some(&later), 18.0))
            .await;
        assert_eq!(row["status"], "ok", "{row}");
        let row = Computers::new(&root, down())
            .shown(quota_row("cached", Some(&later), 18.0))
            .await;
        assert_eq!(
            row["status"], "cached",
            "a reading after the plan changed: {row}"
        );
        assert_eq!(row["windows"][0]["usedPercent"], 18.0, "{row}");
    }

    #[tokio::test]
    async fn a_reading_stamped_far_in_the_future_is_not_taken_from_another_computer() {
        let (_dir, root) = fixture_root();
        let row = Computers::new(
            &root,
            signed_in(identity_key(EMAIL, SUBJECT), now_ms() + 600_000, 91.0),
        )
        .shown(quota_row("error", None, 0.0))
        .await;
        assert_ne!(row["status"], "ok", "{row}");
        assert_eq!(row["windows"], json!([]), "{row}");
        let row = Computers::new(&root, down())
            .shown(quota_row("error", None, 0.0))
            .await;
        assert_ne!(
            row["status"], "cached",
            "nothing from the future was saved: {row}"
        );

        let (_dir, root) = fixture_root();
        let row = Computers::new(
            &root,
            signed_in(identity_key(EMAIL, SUBJECT), now_ms() + 240_000, 91.0),
        )
        .shown(quota_row("error", None, 0.0))
        .await;
        assert_eq!(row["status"], "ok", "a clock a few minutes ahead: {row}");
    }

    #[tokio::test]
    async fn a_computer_whose_clock_runs_ahead_never_outranks_later_answers() {
        let (_dir, root) = fixture_root();
        let ahead = now_ms() + 120_000;
        Computers::new(&root, signed_in(identity_key(EMAIL, SUBJECT), ahead, 37.0))
            .shown(quota_row("error", None, 0.0))
            .await;
        let row = Computers::new(&root, down())
            .shown(quota_row("error", None, 0.0))
            .await;
        assert_eq!(row["status"], "cached", "{row}");
        assert_eq!(row["windows"][0]["usedPercent"], 37.0, "{row}");
        Computers::new(&root, failing("needs_sign_in"))
            .shown(quota_row("error", None, 0.0))
            .await;
        let row = Computers::new(&root, down())
            .shown(quota_row("error", None, 0.0))
            .await;
        assert_ne!(
            row["status"], "cached",
            "the refusal covers a reading stamped ahead of it: {row}"
        );

        let (_dir, root) = fixture_root();
        Computers::new(&root, signed_in(identity_key(EMAIL, SUBJECT), ahead, 37.0))
            .shown(quota_row("error", None, 0.0))
            .await;
        let at = iso(now_ms() + 1_000);
        Computers::new(&root, down())
            .shown(quota_row("ok", Some(&at), 15.0))
            .await;
        let row = Computers::new(&root, down())
            .shown(quota_row("error", None, 0.0))
            .await;
        assert_eq!(
            row["windows"][0]["usedPercent"], 15.0,
            "the VM's later reading replaces one stamped ahead: {row}"
        );
    }

    #[tokio::test]
    async fn a_reading_that_came_with_a_failure_is_shown_as_cached() {
        let (_dir, root) = fixture_root();
        let computers = Computers::new(
            &root,
            replying(|args| {
                Ok(json!({
                    "version":1,"action":"collect","candidate":args["candidate"],
                    "failureCode":"rate_limited","retryAfterSeconds":600,
                    "sample":sample_at(now_ms() - 60_000, 33.0)
                }))
            }),
        );
        let row = computers.shown(quota_row("error", None, 0.0)).await;
        assert_eq!(row["status"], "cached", "{row}");
        assert_eq!(row["cacheReason"], "rate_limited", "{row}");
        assert_eq!(row["windows"][0]["usedPercent"], 33.0, "{row}");

        let (_dir, root) = fixture_root();
        let computers = Computers::new(
            &root,
            replying(|args| {
                Ok(json!({
                    "version":1,"action":"collect","candidate":args["candidate"],
                    "failureCode":null,"sample":sample_at(now_ms(), 33.0)
                }))
            }),
        );
        let row = computers.shown(quota_row("error", None, 0.0)).await;
        assert_eq!(row["status"], "ok", "{row}");
        assert!(row["message"].is_null(), "{row}");
        assert!(row.get("cacheReason").is_none(), "{row}");
    }

    #[tokio::test]
    async fn a_reading_from_another_computer_is_checked_like_any_other() {
        let shown = |sample: Value| async move {
            let (_dir, root) = fixture_root();
            let computers = Computers::new(
                &root,
                replying(move |args| {
                    Ok(json!({
                        "version":1,"action":"collect","candidate":args["candidate"],
                        "failureCode":null,"sample":sample
                    }))
                }),
            );
            computers.shown(quota_row("error", None, 0.0)).await
        };
        let mut other = sample_at(now_ms(), 33.0);
        other["email"] = json!("someone-else@example.test");
        let row = shown(other).await;
        assert_ne!(row["status"], "ok", "another account's reading: {row}");
        assert_eq!(row["windows"], json!([]), "{row}");

        let mut odd = sample_at(now_ms(), 33.0);
        odd["windows"].as_array_mut().expect("windows").push(
            json!({"key":"cli-gemini-weekly","label":"Gemini Models · Weekly",
                "usedPercent":40.0,"resetAt":"not-a-date"}),
        );
        odd["quotaMethod"] = json!("guessed");
        let row = shown(odd).await;
        assert_eq!(row["status"], "ok", "{row}");
        assert!(row["windows"][1]["resetAt"].is_null(), "{row}");
        assert!(row.get("quotaMethod").is_none(), "{row}");

        let mut upper = sample_at(now_ms(), 33.0);
        upper["email"] = json!(EMAIL.to_uppercase());
        let row = shown(upper).await;
        assert_eq!(row["status"], "ok", "the same account in capitals: {row}");
        assert_eq!(row["quotaMethod"], "agy-usage", "{row}");
    }
}
