use super::codex_instances::Computers;
use super::reading::{self, Grade};
use super::{FallbackComputer, Producer, identity_key, rows, valid_candidate};
use crate::antigravity_runtime::{RegistryRead, read_registry};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

const KIND: &str = "antigravity-subject";
const CACHED_MESSAGE: &str =
    "Live Antigravity usage is temporarily unavailable; showing the last saved sample.";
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
}

enum Search<'a> {
    Reading(Found<'a>),
    NoQuota(&'a FallbackComputer),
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
                self.antigravity_row(row, accounts, computers, fallbacks, now)
                    .await
            })
            .buffered(2)
            .collect()
            .await
    }

    fn antigravity_held(&self, row: &Value, account: &Account, key: &str, now: i64) -> bool {
        crate::antigravity_quota::rate_limited(row)
            || self.held(key, now)
            || crate::antigravity_quota::Cooldowns::default().read(
                &self.root,
                &account.quota_key,
                now,
            ) > now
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
            let inventory = self.fallback_inventory(computer, "antigravity").await;
            let Some(login) = login(inventory, account) else {
                continue;
            };
            let (sample, failure) = self
                .read_primary_reply("ubuntu", Some(&computer.id), "antigravity", login, now)
                .await;
            if failure.as_deref() == Some("inactive_subscription") {
                return Some(Search::NoQuota(computer));
            }
            let grade = reading::grade(sample.as_ref(), failure.as_deref());
            if grade == Grade::Refused {
                self.forget_observation(key.to_owned(), &account.identity, now, |host| {
                    host["id"] == computer.id.as_str()
                })
                .await;
            }
            let limited = failure.as_deref() == Some("rate_limited");
            let found = Found {
                computer,
                sample: sample.filter(|_| grade >= Grade::Stale),
                grade,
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
                self.keep_observation(key, record).await;
                return row;
            }
            Grade::Refused => {
                let whole_account = row["status"] == "no_quota";
                self.forget_observation(key, &account.identity, now, |host| {
                    whole_account || host.is_null()
                })
                .await;
                return row;
            }
            _ => {}
        }
        let search = match fallbacks {
            Some(fallbacks) if !self.antigravity_held(&row, account, &key, now) => {
                self.antigravity_search(account, &key, fallbacks, now).await
            }
            _ => None,
        };
        let mut recovered = None;
        match search {
            Some(Search::NoQuota(computer)) => {
                self.forget_observation(key, &account.identity, now, |_| true)
                    .await;
                let mut answer = copied(&row, &Value::Null, &READ);
                answer["status"] = json!("no_quota");
                answer["windows"] = json!([]);
                answer["message"] = Value::Null;
                from_computer(&mut answer, (&computer.id, &computer.label));
                return answer;
            }
            Some(Search::Reading(found)) => {
                if let Some(sample) = &found.sample {
                    let mut shown = copied(&row, sample, &READ);
                    shown["status"] = sample["status"].clone();
                    shown["message"] = if found.grade == Grade::Fresh {
                        Value::Null
                    } else {
                        json!(CACHED_MESSAGE)
                    };
                    from_computer(&mut shown, (&found.computer.id, &found.computer.label));
                    if found.grade == Grade::Fresh {
                        let record = reading::saved_record(
                            &key,
                            &account.identity,
                            &reading_of(&shown),
                            json!({"email": account.email}),
                            Some((&found.computer.id, &found.computer.label)),
                        );
                        self.keep_observation(key.clone(), record).await;
                    }
                    recovered = Some(shown);
                }
            }
            None => {}
        }
        let saved = reading::saved(
            self.saved_observation(&key).await,
            &key,
            &account.identity,
            now,
        )
        .and_then(|saved| cached_row(&row, &saved, computers));
        newest(recovered.into_iter().chain(saved).chain([row.clone()])).unwrap_or(row)
    }
}

#[cfg(test)]
mod tests {
    use crate::account_usage::producer::Producer;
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
}
