use super::reading::{self, Grade};
use super::{Producer, identity_key, rows};
use crate::account_usage::contract::parse_identity;
use crate::account_usage::coordinator::UsageFailoverTarget;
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

pub(super) struct Account {
    email: String,
    identity: Value,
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
                    },
                )
            })
            .collect(),
        RegistryRead::Absent | RegistryRead::Unreadable => BTreeMap::new(),
    }
}

fn target(root: &Path, row_id: &str, account: &Account) -> UsageFailoverTarget {
    UsageFailoverTarget {
        account_id: row_id.to_owned(),
        provider: "antigravity".into(),
        ccs_dir: root.to_path_buf(),
        binding: String::from_utf8(aac_views::js_json::write(&json!([
            "antigravity",
            row_id,
            account.identity
        ])))
        .unwrap_or_default(),
        primary_sources: Vec::new(),
        claude_desktop_cadence: false,
        expected_email: Some(account.email.clone()),
        expected_identity: parse_identity(&account.identity),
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

fn cached_row(template: &Value, saved: &Value) -> Value {
    let mut row = template.clone();
    if let Some(fields) = row.as_object_mut() {
        for field in KEPT {
            match saved.get(field).filter(|value| !value.is_null()) {
                Some(value) => fields.insert(field.to_owned(), value.clone()),
                None => fields.remove(field),
            };
        }
    }
    row["status"] = json!("cached");
    row["cacheReason"] = json!("read_failed");
    row["message"] = json!(CACHED_MESSAGE);
    row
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
        let accounts = &accounts;
        stream::iter(shown.iter().cloned())
            .map(|row| async move { self.antigravity_row(row, accounts, now).await })
            .buffered(2)
            .collect()
            .await
    }

    async fn antigravity_row(
        &self,
        row: Value,
        accounts: &BTreeMap<String, Account>,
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
                row
            }
            Grade::Refused => {
                self.forget_observation(key, &account.identity, now, Value::is_null)
                    .await;
                row
            }
            _ => {
                let recovered = if crate::antigravity_quota::rate_limited(&row) {
                    None
                } else {
                    let id = row["id"].as_str().unwrap_or_default().to_owned();
                    Some(
                        self.failover
                            .recover(&target(&self.root, &id, account), &row)
                            .await,
                    )
                };
                let saved = reading::saved(
                    self.saved_observation(&key).await,
                    &key,
                    &account.identity,
                    now,
                )
                .map(|saved| cached_row(&row, &saved.reading));
                newest(recovered.into_iter().chain(saved).chain([row.clone()])).unwrap_or(row)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::account_usage::coordinator::{FailoverCoordinator, FailoverDeps, UsageHost};
    use crate::account_usage::producer::{CompanionInputs, Producer};
    use serde_json::{Value, json};
    use std::future::Future;
    use std::path::{Path, PathBuf};
    use std::pin::Pin;
    use std::sync::atomic::{AtomicBool, Ordering};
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
                json!([{"key":"gemini-pro","label":"Gemini Pro","usedPercent":used}])
            } else {
                json!([])
            },
            "capabilities": {
                "codexProfile": null, "claudeProfileId": null, "claudePlatforms": [],
                "antigravityProfileId": PROFILE, "antigravityHostIds": ["ubuntu"]
            }
        })
    }

    struct T3Computer {
        identity: String,
        now: i64,
        up: AtomicBool,
        calls: Mutex<Vec<String>>,
    }

    impl T3Computer {
        fn new(identity: String, now: i64) -> Arc<Self> {
            Arc::new(Self {
                identity,
                now,
                up: AtomicBool::new(true),
                calls: Mutex::default(),
            })
        }

        fn calls(&self) -> Vec<String> {
            self.calls.lock().expect("test fixture").clone()
        }
    }

    impl FailoverDeps for T3Computer {
        fn transport<'a>(
            &'a self,
            host: &'a UsageHost,
            request: &'a Value,
        ) -> Pin<Box<dyn Future<Output = Result<Value, ()>> + Send + 'a>> {
            Box::pin(async move {
                if request["provider"] != "antigravity" {
                    return Ok(json!({"version":1,"action":"inventory","candidates":[]}));
                }
                let action = request["action"].as_str().unwrap_or_default();
                self.calls
                    .lock()
                    .expect("test fixture")
                    .push(format!("{}:{action}", host.host));
                if !self.up.load(Ordering::Relaxed) {
                    return Err(());
                }
                if action == "inventory" {
                    return Ok(json!({"version":1,"action":"inventory","candidates":[{
                        "locator":"1".repeat(64),"selectors":["t3"],"revision":"2".repeat(64),
                        "identity":{"kind":"antigravity-subject","key":self.identity},
                        "email":EMAIL
                    }]}));
                }
                let at = iso(self.now);
                Ok(json!({
                    "version":1,"action":"collect","candidate":request["candidate"],
                    "failureCode":null,
                    "sample":{"status":"ok","email":EMAIL,"sampledAt":at,"fetchedAt":at,
                        "windows":[{"key":"gemini-pro","label":"Gemini Pro","usedPercent":37}]}
                }))
            })
        }

        fn hosts<'a>(&'a self) -> Pin<Box<dyn Future<Output = Vec<UsageHost>> + Send + 'a>> {
            Box::pin(async {
                vec![UsageHost {
                    host: "1070ti".into(),
                    platform: "ubuntu".into(),
                    ssh_host: Some("1070ti".into()),
                }]
            })
        }

        fn now(&self) -> f64 {
            self.now as f64
        }
    }

    fn producer(root: &Path, computer: &Arc<T3Computer>) -> Producer {
        let owners = super::super::tests::collection_owners();
        let mut producer = Producer::new(root.to_path_buf(), owners.clone()).with_home(None);
        producer.failover = Arc::new(FailoverCoordinator::new(computer.clone(), owners));
        producer
    }

    async fn shown(producer: &Producer, row: Value) -> Value {
        let samples = producer
            .collect(CompanionInputs {
                antigravity: Some(vec![row]),
                ..CompanionInputs::default()
            })
            .await
            .expect("test fixture");
        let id = format!("antigravity:profile:{PROFILE}");
        samples[0].dashboard["accounts"]
            .as_array()
            .and_then(|accounts| accounts.iter().find(|account| account["id"] == id))
            .cloned()
            .unwrap_or_else(|| panic!("row {id} missing"))
    }

    #[tokio::test]
    async fn an_antigravity_account_is_read_through_its_t3_sign_in_while_the_vm_is_down() {
        let (_dir, root) = fixture_root();
        let computer = T3Computer::new(identity_key(EMAIL, SUBJECT), now_ms());
        let row = shown(&producer(&root, &computer), quota_row("error", None, 0.0)).await;
        assert_eq!(row["status"], "ok", "{row}");
        assert_eq!(row["windows"][0]["usedPercent"], 37.0, "{row}");
        assert_eq!(
            row["source"], "Verified quota on 1070ti (fallback)",
            "{row}"
        );
        assert_eq!(computer.calls(), ["1070ti:inventory", "1070ti:collect"]);
    }

    #[tokio::test]
    async fn a_fresh_vm_reading_never_asks_another_computer() {
        let (_dir, root) = fixture_root();
        let computer = T3Computer::new(identity_key(EMAIL, SUBJECT), now_ms());
        let at = iso(now_ms());
        let row = shown(
            &producer(&root, &computer),
            quota_row("ok", Some(&at), 12.0),
        )
        .await;
        assert_eq!(row["status"], "ok", "{row}");
        assert_eq!(row["windows"][0]["usedPercent"], 12.0, "{row}");
        assert_eq!(row["source"], "Antigravity saved login on Ubuntu");
        assert!(computer.calls().is_empty(), "{:?}", computer.calls());
    }

    #[tokio::test]
    async fn a_definite_answer_from_the_vm_is_never_replaced() {
        for status in ["needs_sign_in", "no_quota"] {
            let (_dir, root) = fixture_root();
            let computer = T3Computer::new(identity_key(EMAIL, SUBJECT), now_ms());
            let row = shown(&producer(&root, &computer), quota_row(status, None, 0.0)).await;
            assert_eq!(row["status"], status, "{row}");
            assert!(
                computer.calls().is_empty(),
                "{status}: {:?}",
                computer.calls()
            );
        }
    }

    #[tokio::test]
    async fn a_t3_sign_in_for_another_google_account_is_never_read() {
        let (_dir, root) = fixture_root();
        let computer = T3Computer::new(identity_key(EMAIL, "999983"), now_ms());
        let row = shown(&producer(&root, &computer), quota_row("error", None, 0.0)).await;
        assert_ne!(row["status"], "ok", "{row}");
        assert_eq!(row["windows"], json!([]), "{row}");
        assert_eq!(computer.calls(), ["1070ti:inventory"]);
    }

    #[tokio::test]
    async fn a_rate_limited_account_never_asks_another_computer() {
        let (_dir, root) = fixture_root();
        let now = now_ms();
        let computer = T3Computer::new(identity_key(EMAIL, SUBJECT), now);
        crate::antigravity_quota::Cooldowns::default().hold(
            &root,
            &identity_key(EMAIL, SUBJECT),
            now + 600_000,
            now,
        );
        let row = shown(&producer(&root, &computer), quota_row("error", None, 0.0)).await;
        assert_ne!(row["status"], "ok", "{row}");
        assert!(computer.calls().is_empty(), "{:?}", computer.calls());
    }

    #[tokio::test]
    async fn the_last_good_reading_survives_a_dashboard_restart() {
        let (_dir, root) = fixture_root();
        let computer = T3Computer::new(identity_key(EMAIL, SUBJECT), now_ms());
        let at = iso(now_ms());
        let first = shown(
            &producer(&root, &computer),
            quota_row("ok", Some(&at), 12.0),
        )
        .await;
        assert_eq!(first["status"], "ok", "{first}");
        computer.up.store(false, Ordering::Relaxed);
        let row = shown(&producer(&root, &computer), quota_row("error", None, 0.0)).await;
        assert_eq!(row["status"], "cached", "{row}");
        assert_eq!(row["windows"][0]["usedPercent"], 12.0, "{row}");
        assert_eq!(row["sampledAt"], json!(at), "{row}");
        assert_eq!(
            row["message"],
            "Live Antigravity usage is temporarily unavailable; showing the last saved sample."
        );
        assert_eq!(computer.calls(), ["1070ti:inventory"]);
    }

    #[tokio::test]
    async fn a_row_for_another_account_is_never_read_elsewhere_or_saved() {
        let (_dir, root) = fixture_root();
        let computer = T3Computer::new(identity_key(EMAIL, SUBJECT), now_ms());
        let at = iso(now_ms());
        let mut other = quota_row("ok", Some(&at), 12.0);
        other["email"] = json!("beta@example.test");
        shown(&producer(&root, &computer), other.clone()).await;
        other["status"] = json!("error");
        other["windows"] = json!([]);
        let row = shown(&producer(&root, &computer), other).await;
        assert_eq!(row["status"], "error", "{row}");
        assert!(computer.calls().is_empty(), "{:?}", computer.calls());

        let mut cased = quota_row("error", None, 0.0);
        cased["email"] = json!(EMAIL.to_uppercase());
        let row = shown(&producer(&root, &computer), cased).await;
        assert_eq!(row["status"], "ok", "{row}");
        assert_eq!(computer.calls(), ["1070ti:inventory", "1070ti:collect"]);
    }

    #[tokio::test]
    async fn a_refusal_from_the_vm_forgets_the_saved_reading() {
        let (_dir, root) = fixture_root();
        let computer = T3Computer::new(identity_key(EMAIL, SUBJECT), now_ms());
        computer.up.store(false, Ordering::Relaxed);
        let at = iso(now_ms() - 60_000);
        shown(
            &producer(&root, &computer),
            quota_row("ok", Some(&at), 12.0),
        )
        .await;
        for status in ["needs_sign_in", "no_quota"] {
            let row = shown(&producer(&root, &computer), quota_row(status, None, 0.0)).await;
            assert_eq!(row["status"], status, "{row}");
            let row = shown(&producer(&root, &computer), quota_row("error", None, 0.0)).await;
            assert_ne!(row["status"], "cached", "{status}: {row}");
            assert_eq!(row["windows"], json!([]), "{status}: {row}");
        }
        let later = iso(now_ms());
        shown(
            &producer(&root, &computer),
            quota_row("ok", Some(&later), 18.0),
        )
        .await;
        let row = shown(&producer(&root, &computer), quota_row("error", None, 0.0)).await;
        assert_eq!(
            row["status"], "cached",
            "a reading after the refusal is kept: {row}"
        );
        assert_eq!(row["windows"][0]["usedPercent"], 18.0, "{row}");
    }

    #[tokio::test]
    async fn a_row_that_says_rate_limited_never_asks_another_computer() {
        let at = iso(now_ms() - 60_000);
        let mut cached = quota_row("cached", Some(&at), 12.0);
        cached["cacheReason"] = json!("rate_limited");
        cached["message"] = json!("Showing the last saved Antigravity usage reading.");
        let mut uncached = quota_row("error", None, 0.0);
        uncached["message"] =
            json!("Antigravity rate limited this account; AAC waits before reading it again.");
        for (why, row) in [
            ("a held saved reading", cached),
            ("a hold with no reading", uncached),
        ] {
            let (_dir, root) = fixture_root();
            let computer = T3Computer::new(identity_key(EMAIL, SUBJECT), now_ms());
            let row = shown(&producer(&root, &computer), row).await;
            assert_ne!(row["status"], "ok", "{why}: {row}");
            assert!(computer.calls().is_empty(), "{why}: {:?}", computer.calls());
        }
        let (_dir, root) = fixture_root();
        let computer = T3Computer::new(identity_key(EMAIL, SUBJECT), now_ms());
        let mut failed = quota_row("cached", Some(&at), 12.0);
        failed["cacheReason"] = json!("read_failed");
        let row = shown(&producer(&root, &computer), failed).await;
        assert_eq!(row["status"], "ok", "a failed read is not a hold: {row}");
    }
}
