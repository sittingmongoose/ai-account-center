use super::codex_instances::Computers;
use super::reading::{self, Grade};
use super::{FallbackComputer, Producer, identity_key, rows, valid_candidate};
use crate::account_usage::banked;
use crate::antigravity_runtime::listed;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const KIND: &str = banked::IDENTITY_KIND;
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
    pub(super) email: String,
    pub(super) identity: Value,
    pub(super) quota_key: String,
}

/// The accounts the saved copies hold, as the page takes them: `companions.antigravity` and
/// the Antigravity profile registry are one list, so a row is built from the same names here.
pub(super) fn accounts(root: &Path) -> BTreeMap<String, Account> {
    known_accounts(root).unwrap_or_default()
}

/// The same accounts, or `None` when their list cannot be read and none is known.
pub(super) fn known_accounts(root: &Path) -> Option<BTreeMap<String, Account>> {
    let accounts = listed(root)
        .known()?
        .profiles
        .into_iter()
        .map(|profile| {
            (
                profile.id,
                Account {
                    email: profile.email,
                    identity: json!({"kind": KIND, "key": profile.identity_key}),
                    quota_key: profile.identity_key,
                },
            )
        })
        .collect();
    Some(accounts)
}

pub(super) fn identities(accounts: &BTreeMap<String, Account>) -> BTreeSet<&str> {
    accounts
        .values()
        .map(|account| account.quota_key.as_str())
        .collect()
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

fn with_banked(mut row: Value, slot: Option<&Value>, now: i64) -> Value {
    banked::put(&mut row, slot, now);
    row
}

fn account_of<'a>(row: &Value, accounts: &'a BTreeMap<String, Account>) -> Option<&'a Account> {
    row["capabilities"]["antigravityProfileId"]
        .as_str()
        .and_then(|id| accounts.get(id))
        .filter(|account| {
            row["email"]
                .as_str()
                .is_some_and(|email| email.eq_ignore_ascii_case(&account.email))
        })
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

fn logins<'a>(inventory: &'a Option<Value>, account: &Account) -> Vec<&'a Value> {
    let candidates = inventory
        .as_ref()
        .and_then(|inventory| inventory["candidates"].as_array())
        .map_or(&[][..], Vec::as_slice);
    let identity = account.identity["key"].as_str().unwrap_or_default();
    aac_agent::failover_special::antigravity_logins_of(candidates, identity)
        .into_iter()
        .filter(|row| {
            valid_candidate(row, "antigravity")
                && row["email"]
                    .as_str()
                    .is_some_and(|email| email.eq_ignore_ascii_case(&account.email))
        })
        .collect()
}

struct Found<'a> {
    computer: &'a FallbackComputer,
    sample: Option<Value>,
    grade: Grade,
    limited: bool,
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
        let (rows, read) = self.antigravity_round(shown, now).await;
        if !read.is_empty() {
            let producer = self.clone();
            tokio::spawn(async move { producer.banked_pass(read, now).await });
        }
        rows
    }

    /// One round's rows, and the accounts whose own login was read fresh in this very round.
    async fn antigravity_round(&self, shown: &[Value], now: i64) -> (Vec<Value>, Vec<String>) {
        use futures_util::{StreamExt, stream};
        if shown.is_empty() {
            return (Vec::new(), Vec::new());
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
        let round: Vec<(Value, Option<String>)> = stream::iter(shown.iter().cloned())
            .map(|row| async move {
                let read = self.freshly_read(&row, accounts).await;
                let row = self
                    .antigravity_row(row, accounts, computers, fallbacks, now)
                    .await;
                (row, read)
            })
            .buffered(2)
            .collect()
            .await;
        let (rows, read): (Vec<Value>, Vec<Option<String>>) = round.into_iter().unzip();
        (rows, read.into_iter().flatten().collect())
    }

    /// The account of a row its own login just brought: a good reading, newer than every one this
    /// account's record has seen. A repeated, borrowed or saved reading names nobody.
    async fn freshly_read(
        &self,
        row: &Value,
        accounts: &BTreeMap<String, Account>,
    ) -> Option<String> {
        let account = account_of(row, accounts)?;
        if reading::grade(Some(row), None) != Grade::Fresh {
            return None;
        }
        let sampled = reading::moment(&row["sampledAt"])?;
        let key = identity_key(&self.root, banked::PROVIDER, &account.identity);
        let seen =
            super::observations::sampled_through(self.saved_observation(&key).await.as_ref());
        seen.is_none_or(|seen| seen < sampled)
            .then(|| account.quota_key.clone())
    }

    /// Ask for the lists that are due, one account after the other, each kept as it comes.
    async fn banked_pass(&self, read: Vec<String>, now: i64) {
        for quota_key in read {
            let identity = json!({"kind": KIND, "key": quota_key});
            let key = identity_key(&self.root, banked::PROVIDER, &identity);
            let mut slot = banked::carried(self.saved_observation(&key).await.as_ref());
            if let Some(read) = self.page_list(&quota_key).await
                && banked::newer(&read, slot.as_ref())
            {
                self.keep_banked(&quota_key, read, now).await;
                slot = banked::carried(self.saved_observation(&key).await.as_ref());
            }
            if !banked::due_at(slot.as_ref(), now) {
                continue;
            }
            let (root, asked) = (self.root.clone(), quota_key.clone());
            let answer = tokio::task::spawn_blocking(move || {
                crate::antigravity_host::Host::shared(&root)?.banked(&asked)
            })
            .await
            .ok()
            .flatten();
            if let Some(answer) = answer {
                self.keep_banked(&quota_key, banked::Read::of(&answer), now)
                    .await;
            }
        }
    }

    /// The list the resets page read of this account since the last round.
    async fn page_list(&self, quota_key: &str) -> Option<banked::Read> {
        let (root, asked) = (self.root.clone(), quota_key.to_owned());
        let answer = tokio::task::spawn_blocking(move || {
            crate::antigravity_host::Host::shared(&root)?.list_for_the_row(&asked)
        })
        .await
        .ok()??;
        Some(banked::Read::of(&answer))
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

    async fn antigravity_search<'a>(
        &self,
        account: &Account,
        key: &str,
        computers: &'a [FallbackComputer],
        now: i64,
    ) -> Option<Search<'a>> {
        let mut best = None;
        'computers: for computer in computers {
            let inventory = self.fallback_inventory(computer, "antigravity").await;
            for login in logins(&inventory, account) {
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
                    limited,
                };
                if grade == Grade::Fresh {
                    return Some(Search::Reading(found));
                }
                best = Some(better(best, found));
                if limited {
                    break 'computers;
                }
                if grade != Grade::Refused {
                    break;
                }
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
        let Some(account) = account_of(&row, accounts) else {
            return row;
        };
        let key = identity_key(&self.root, banked::PROVIDER, &account.identity);
        let row = self
            .antigravity_usage_row(row, account, computers, fallbacks, now, &key)
            .await;
        let slot = banked::carried(self.saved_observation(&key).await.as_ref());
        with_banked(row, slot.as_ref(), now)
    }

    async fn antigravity_usage_row(
        &self,
        row: Value,
        account: &Account,
        computers: &Computers,
        fallbacks: Option<&[FallbackComputer]>,
        now: i64,
        key: &str,
    ) -> Value {
        match reading::grade(Some(&row), None) {
            Grade::Fresh => {
                let record = reading::saved_record(
                    key,
                    &account.identity,
                    &reading_of(&row),
                    json!({"email": account.email}),
                    None,
                );
                self.keep_observation(key.to_owned(), record).await;
                return row;
            }
            Grade::Refused if row["status"] == "no_quota" => {
                let seen = reading::moment(&row["sampledAt"]);
                self.refuse_account(key.to_owned(), &account.identity, now, seen)
                    .await;
                return row;
            }
            Grade::Refused => {
                self.forget_observation(key.to_owned(), &account.identity, now, Value::is_null)
                    .await;
                return row;
            }
            _ => {}
        }
        let search = match fallbacks {
            Some(fallbacks) if !self.antigravity_held(&row, account, key, now).await => {
                self.antigravity_search(account, key, fallbacks, now).await
            }
            _ => None,
        };
        let mut recovered = None;
        match search {
            Some(Search::NoQuota(computer)) => {
                let seen = reading::moment(&row["sampledAt"]);
                self.refuse_account(key.to_owned(), &account.identity, now, seen)
                    .await;
                return no_quota_row(&row, Some(computer));
            }
            Some(Search::Reading(found)) => {
                recovered = fallback_row(&row, &found);
                if let Some(shown) = recovered.as_ref().filter(|_| found.grade == Grade::Fresh) {
                    let record = reading::saved_record(
                        key,
                        &account.identity,
                        &reading_of(shown),
                        json!({"email": account.email}),
                        Some((&found.computer.id, &found.computer.label)),
                    );
                    self.keep_observation(key.to_owned(), record).await;
                }
            }
            None => {}
        }
        let stored = self.saved_observation(key).await;
        let no_quota = reading::no_quota_through(stored.as_ref());
        let saved = reading::saved(stored, key, &account.identity, now)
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
pub(super) mod tests {
    #[cfg(target_os = "linux")]
    use crate::account_usage::banked;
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
        saved_login(PROFILE, EMAIL, SUBJECT)
    }

    pub(crate) fn saved_login(
        profile: &str,
        email: &str,
        subject: &str,
    ) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("test fixture");
        let root = std::fs::canonicalize(dir.path()).expect("test fixture");
        private(&root, 0o700);
        let profiles = root.join("antigravity-profiles");
        std::fs::create_dir(&profiles).expect("test fixture");
        private(&profiles, 0o700);
        let identity = json!({
            "email": email, "subject": subject,
            "verifiedAt": "2026-12-01T00:00:00.000Z", "source": "provider-userinfo"
        });
        let credential = b"shared fixture credential";
        let fingerprint = aac_core::sha256_hex(credential);
        let file = profiles.join("registry-000000000001.json");
        std::fs::write(
            &file,
            json!({
                "version": 1, "revision": 1, "active": null, "transaction": null,
                "profiles": [{
                    "id": profile, "email": email,
                    "identityKey": identity_key(email, subject),
                    "credential": {
                        "fingerprint": fingerprint, "format": "antigravity-oauth",
                        "identity": identity, "savedAt": "2026-12-01T00:00:00.000Z"
                    }
                }]
            })
            .to_string(),
        )
        .expect("test fixture");
        private(&file, 0o600);
        let instances = root.join("antigravity-instances");
        let account = instances.join(profile);
        let platform = account.join("ubuntu");
        std::fs::create_dir_all(&platform).expect("test fixture");
        private(&instances, 0o700);
        private(&account, 0o700);
        private(&platform, 0o700);
        let credential_file = platform.join(format!("credential-{fingerprint}.bin"));
        std::fs::write(&credential_file, credential).expect("test fixture");
        private(&credential_file, 0o600);
        (dir, root)
    }

    #[test]
    fn a_damaged_list_still_names_the_accounts_whose_saved_numbers_are_shown() {
        let (_dir, root) = fixture_root();
        let named = super::accounts(&root);
        assert_eq!(named.keys().collect::<Vec<_>>(), [PROFILE]);
        let damaged = root.join("antigravity-profiles/registry-000000000002.json");
        std::fs::write(&damaged, b"half a file").expect("test fixture");
        private(&damaged, 0o600);
        let kept = super::accounts(&root);
        assert_eq!(kept.keys().collect::<Vec<_>>(), [PROFILE]);
        assert_eq!(kept[PROFILE].quota_key, named[PROFILE].quota_key);
    }

    #[cfg(target_os = "linux")]
    pub(in crate::account_usage::producer) async fn row_with_other_computers_down(
        root: &Path,
        row: Value,
        now: i64,
    ) -> Value {
        Computers::new(root, down())
            .producer
            .antigravity_rows(&[row], now)
            .await[0]
            .clone()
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

    fn t3_login_and_another(t3_answers: &'static str) -> Reply {
        let identity = identity_key(EMAIL, SUBJECT);
        Arc::new(move |host, verb, args| match (host, verb) {
            ("1070ti", "failover-inventory") => {
                let login = |locator: &str, selector: &str| {
                    json!({"locator":locator.repeat(64),"selectors":[selector],
                        "revision":"2".repeat(64),"email":EMAIL,
                        "identity":{"kind":"antigravity-subject","key":identity}})
                };
                Ok(json!({"version":1,"action":"inventory",
                    "candidates":[login("1", "discover"), login("3", "t3")]}))
            }
            ("1070ti", "failover-collect") => {
                let t3 = args["candidate"]["locator"] == "3".repeat(64);
                let at = iso(now_ms());
                Ok(json!({
                    "version":1,"action":"collect","candidate":args["candidate"],
                    "failureCode":if t3 { json!(t3_answers) } else { Value::Null },
                    "sample":if t3 { Value::Null } else {
                        json!({"status":"ok","email":EMAIL,"sampledAt":at,"fetchedAt":at,
                            "quotaMethod":"agy-usage","windows":[{"key":"cli-gemini-5h",
                            "label":"Gemini Models · 5-hour","usedPercent":41.0}]})
                    }
                }))
            }
            (_, "failover-inventory") => {
                Ok(json!({"version":1,"action":"inventory","candidates":[]}))
            }
            _ => panic!("unexpected call {host} {verb}"),
        })
    }

    #[tokio::test]
    async fn a_signed_out_t3_login_is_passed_over_for_a_living_login_of_the_account() {
        let (_dir, root) = fixture_root();
        let computers = Computers::new(&root, t3_login_and_another("needs_sign_in"));
        let row = computers.shown(quota_row("error", None, 0.0)).await;
        assert_eq!(row["status"], "ok", "{row}");
        assert_eq!(row["windows"][0]["usedPercent"], 41.0, "{row}");
        let mut calls = SEARCH.to_vec();
        calls.push("1070ti:collect");
        assert_eq!(computers.calls(), calls);
    }

    #[tokio::test]
    async fn a_t3_login_that_only_failed_to_answer_is_not_passed_over() {
        let (_dir, root) = fixture_root();
        let computers = Computers::new(&root, t3_login_and_another("provider_error"));
        let row = computers.shown(quota_row("error", None, 0.0)).await;
        assert_ne!(row["status"], "ok", "{row}");
        assert_eq!(computers.calls(), SEARCH);
    }

    #[cfg(target_os = "linux")]
    fn usage_json_of(shown: &Value, now: i64) -> Value {
        let writes = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&writes);
        let deps = aac_snapshot::Deps {
            settings: Arc::new(|| {
                Some(aac_snapshot::SnapshotSettings {
                    directory: "/share/aac-usage".into(),
                    locations: Vec::new(),
                })
            }),
            write: Arc::new(move |_directory, name, body| {
                sink.lock()
                    .expect("writes")
                    .push((name.to_owned(), body.to_owned()));
                Ok(())
            }),
            is_directory: Arc::new(|_| Ok(true)),
            refresh_seconds: Arc::new(|| 60.0),
            sync_client: Arc::new(|_| Ok(())),
            sign_in: Arc::new(|| Ok(Vec::new())),
            sign_in_renewal: Arc::new(|| None),
            login_attention: Arc::new(|_| None),
            rollup_write: Arc::new(|_, _, _| Ok(())),
            now_ms: Arc::new(move || now),
            hostname: Arc::new(|| "fixture".into()),
            log: Arc::new(|_, _| {}),
        };
        let publisher = aac_snapshot::SnapshotPublisher::new(deps);
        let event = aac_snapshot::SampleEvent {
            accounts: vec![shown.clone()],
            history: None,
            sampled_at: now,
            long_burn: None,
        };
        assert!(publisher.publish(&event), "the pass wrote nothing");
        let writes = writes.lock().expect("writes");
        let body = writes
            .iter()
            .find(|(name, _)| name == aac_snapshot::SNAPSHOT_JSON)
            .map(|(_, body)| body.clone())
            .expect("usage.json");
        serde_json::from_str(&body).expect("usage.json text")
    }

    #[cfg(target_os = "linux")]
    struct Listing {
        _dir: tempfile::TempDir,
        root: PathBuf,
        computers: Computers,
        agent: crate::antigravity_host::tests::ListingAgent,
    }

    #[cfg(target_os = "linux")]
    impl Listing {
        fn new(read_at: i64) -> Self {
            Self::with(read_at, "nobody", down())
        }

        fn with(read_at: i64, silent: &str, others: Reply) -> Self {
            let (dir, root) = fixture_root();
            let home = root.join("home");
            std::fs::create_dir_all(&home).expect("fixture home");
            let agent = crate::antigravity_host::tests::ListingAgent::new(silent);
            agent.answers(&json!({
                "status": "ok", "readAtMs": read_at,
                "resets": [{"resetId": "one", "remaining": 2, "claimable": true,
                            "buckets": ["gemini-weekly"],
                            "expiresAtMs": read_at + 86_400_000}]
            }));
            crate::antigravity_host::fixture_shared_with(&root, &home, &agent.computer);
            let computers = Computers::new(&root, others);
            Self {
                _dir: dir,
                root,
                computers,
                agent,
            }
        }

        fn asked(&self) -> usize {
            self.agent.asked()
        }

        fn restart(&mut self) {
            self.computers = Computers::new(&self.root, down());
        }

        async fn round(&self, row: Value, now: i64) -> Value {
            let producer = &self.computers.producer;
            let (rows, read) = producer.antigravity_round(&[row], now).await;
            producer.banked_pass(read, now).await;
            rows[0].clone()
        }

        async fn kept(&self, quota_key: &str) -> Option<Value> {
            let key = super::identity_key(
                &self.root,
                banked::PROVIDER,
                &json!({"kind": banked::IDENTITY_KIND, "key": quota_key}),
            );
            Computers::new(&self.root, down())
                .producer
                .saved_observation(&key)
                .await
        }
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn an_agents_own_answer_travels_to_the_served_row_and_to_usage_json_and_holds_the_hour() {
        let read_at = now_ms();
        let mut listing = Listing::new(read_at);
        let row = listing
            .round(quota_row("ok", Some(&iso(read_at)), 12.0), read_at)
            .await;
        assert_eq!(
            row["windows"].as_array().expect("windows").len(),
            1,
            "the usage row stays what main serves: {row}"
        );
        assert_eq!(listing.asked(), 1, "the agent was not asked exactly once");

        let shown = listing
            .round(
                quota_row("ok", Some(&iso(read_at + 60_000)), 14.0),
                read_at + 60_000,
            )
            .await;
        let keys: Vec<&str> = shown["windows"]
            .as_array()
            .expect("windows")
            .iter()
            .filter_map(|window| window["key"].as_str())
            .collect();
        assert_eq!(keys, ["gemini-5h", "banked_resets"], "{shown}");
        assert_eq!(shown["windows"][1]["remaining"], 2);
        assert_eq!(
            shown["windows"][1]["sampledAt"],
            iso(read_at),
            "the row carries the list's own time"
        );
        let published = usage_json_of(&shown, read_at + 60_000);
        let served = published["accounts"]
            .as_array()
            .and_then(|accounts| accounts.first())
            .expect("the account in usage.json");
        let rows: Vec<&Value> = served["windows"]
            .as_array()
            .expect("windows in usage.json")
            .iter()
            .filter(|window| window["key"] == "banked_resets")
            .collect();
        assert_eq!(rows.len(), 1, "usage.json lost the list: {published}");
        assert_eq!(rows[0]["kind"], "balance", "{published}");
        assert_eq!(rows[0]["remaining"], 2, "{published}");
        assert_eq!(rows[0]["unit"], "resets", "{published}");
        assert_eq!(rows[0]["label"], "Banked reset", "{published}");
        assert!(
            rows[0]["expiresAt"].as_str().is_some(),
            "usage.json lost the entry's own expiry: {published}"
        );

        for round in 2..60 {
            let now = read_at + i64::from(round) * 60_000;
            listing
                .round(quota_row("ok", Some(&iso(now)), 14.0), now)
                .await;
        }
        listing.restart();
        let now = read_at + 3_600_000 - 1;
        let shown = listing
            .round(quota_row("ok", Some(&iso(now)), 14.0), now)
            .await;
        assert_eq!(
            shown["windows"][1]["key"], "banked_resets",
            "a restarted dashboard lost the list: {shown}"
        );
        assert_eq!(
            listing.asked(),
            1,
            "a restarted dashboard asked again inside the hour"
        );

        listing
            .agent
            .answers(&json!({"status": "unavailable", "reason": "timeout"}));
        for minute in 0..3 {
            let now = read_at + 3_600_000 + minute * 60_000;
            let failed = listing
                .round(quota_row("ok", Some(&iso(now)), 14.0), now)
                .await;
            assert_eq!(
                failed["windows"][1]["key"], "banked_resets",
                "a failed read wiped the list: {failed}"
            );
            assert_eq!(
                failed["windows"][1]["sampledAt"],
                iso(read_at),
                "a failed read moved the list's time"
            );
        }
        assert_eq!(listing.asked(), 2, "a failed try did not wait its hour");
    }

    #[cfg(target_os = "linux")]
    fn banked_rows(row: &Value) -> usize {
        row["windows"].as_array().map_or(0, |windows| {
            windows
                .iter()
                .filter(|window| window["key"] == "banked_resets")
                .count()
        })
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn the_list_the_page_read_reaches_the_row_without_a_read_of_its_own() {
        let first = now_ms() - 120_000;
        let listing = Listing::new(first);
        listing
            .round(quota_row("ok", Some(&iso(first)), 12.0), first)
            .await;
        assert_eq!(listing.asked(), 1);
        let host = crate::antigravity_host::Host::shared(&listing.root).expect("host");
        let login = host.login(PROFILE).expect("login");
        let read = |at: i64, left: u64| {
            json!({"status": "ok", "readAtMs": at, "windows": [],
                   "resets": [{"resetId": "one", "remaining": left, "claimable": true, "buckets": []}]})
        };
        let mut left = Vec::new();
        for (minute, at, count) in [(1, first + 30_000, 1), (2, first - 30_000, 9)] {
            host.keep_list(&login, read(at, count), at);
            let now = first + minute * 60_000;
            for later in [0, 1] {
                let shown = listing
                    .round(quota_row("ok", Some(&iso(now + later)), 12.0), now + later)
                    .await;
                left.push(shown["windows"][1]["remaining"].clone());
            }
        }
        assert_eq!(
            left,
            [2, 1, 1, 1],
            "a newer list is taken, an older one is not"
        );
        assert_eq!(listing.asked(), 1);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn r1agb_2a_an_account_whose_usage_was_refused_is_not_asked_for_its_list() {
        let now = now_ms();
        let listing = Listing::new(now);
        listing
            .round(quota_row("needs_sign_in", None, 0.0), now)
            .await;
        assert_eq!(listing.asked(), 0);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn r1agb_2b_an_account_whose_usage_was_read_is_asked_for_its_list() {
        let now = now_ms();
        let listing = Listing::new(now);
        listing
            .round(quota_row("ok", Some(&iso(now)), 12.0), now)
            .await;
        assert_eq!(listing.asked(), 1);
    }

    #[cfg(target_os = "linux")]
    async fn asks_after(between: &str) -> (usize, usize) {
        let now = now_ms();
        let listing = Listing::new(now);
        listing
            .round(quota_row("ok", Some(&iso(now)), 12.0), now)
            .await;
        let before = listing.asked();
        assert_eq!(before, 1);
        for minute in 1..=4 {
            listing
                .round(quota_row(between, None, 0.0), now + minute * 60_000)
                .await;
        }
        let shown = listing
            .round(
                quota_row("ok", Some(&iso(now + 300_000)), 12.0),
                now + 300_000,
            )
            .await;
        println!(
            "DATA {between}: {} asks in five minutes, list shown {}",
            listing.asked(),
            banked_rows(&shown)
        );
        (listing.asked(), banked_rows(&shown))
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn r1agb_3a_refused_usage_rounds_keep_the_hour_and_the_list() {
        assert_eq!(asks_after("needs_sign_in").await, (1, 1));
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn r1agb_3c_no_quota_rounds_keep_the_hour_and_the_list() {
        assert_eq!(asks_after("no_quota").await, (1, 1));
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn r1agb_3b_failed_usage_rounds_keep_the_hour_and_the_list() {
        assert_eq!(asks_after("error").await, (1, 1));
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn r1agb_3d_one_refused_round_between_two_good_ones_keeps_the_list() {
        let now = now_ms();
        let listing = Listing::new(now);
        listing
            .round(quota_row("ok", Some(&iso(now)), 12.0), now)
            .await;
        let key = super::identity_key(
            &listing.root,
            banked::PROVIDER,
            &json!({"kind": banked::IDENTITY_KIND, "key": identity_key(EMAIL, SUBJECT)}),
        );
        let refused = quota_row("needs_sign_in", None, 0.0);
        let accounts = super::accounts(&listing.root);
        listing
            .computers
            .producer
            .antigravity_row(
                refused,
                &accounts,
                &super::Computers::new(None),
                None,
                now + 60_000,
            )
            .await;
        let kept = listing.computers.producer.saved_observation(&key).await;
        assert!(banked::carried(kept.as_ref()).is_some(), "{kept:?}");
    }

    #[cfg(target_os = "linux")]
    async fn list_time_in_usage_json(later: i64) -> (Value, Value, String, String) {
        let now = now_ms();
        let mut row = quota_row("ok", Some(&iso(now + later)), 12.0);
        banked::put(
            &mut row,
            Some(&json!({"readAtMs": now, "resets": [{"resetId": "one", "remaining": 2}]})),
            now + later,
        );
        let published = usage_json_of(&row, now + later);
        let windows = &published["accounts"][0]["windows"];
        let time = |key: &str| {
            windows
                .as_array()
                .expect("windows")
                .iter()
                .find(|window| window["key"] == key)
                .map(|window| window["sampledAt"].clone())
                .expect("window")
        };
        (
            time("banked_resets"),
            time("gemini-5h"),
            iso(now),
            iso(now + later),
        )
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn r1agb_5a_usage_json_gives_the_list_its_own_time() {
        let (list, _, read, _) = list_time_in_usage_json(3 * 86_400_000).await;
        assert_eq!(list, read);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn r1agb_5b_usage_json_gives_the_meter_the_usage_time() {
        let (_, meter, _, sampled) = list_time_in_usage_json(3 * 86_400_000).await;
        assert_eq!(meter, sampled);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn only_a_login_read_in_this_very_round_is_asked_for_its_list() {
        let now = now_ms();
        let listing = Listing::new(now);
        let first = quota_row("ok", Some(&iso(now)), 12.0);
        listing.round(first.clone(), now).await;
        assert_eq!(listing.asked(), 1);
        let later = now + 2 * 3_600_000;
        listing.round(first, later).await;
        assert_eq!(
            listing.asked(),
            1,
            "a repeated reading was taken for a new one"
        );
        listing
            .round(quota_row("ok", Some(&iso(later)), 12.0), later)
            .await;
        assert_eq!(
            listing.asked(),
            2,
            "a new reading after the hour asks again"
        );

        let borrowed = Listing::with(
            now,
            "nobody",
            signed_in(identity_key(EMAIL, SUBJECT), now, 37.0),
        );
        let row = borrowed.round(quota_row("error", None, 0.0), now).await;
        assert_eq!(row["status"], "ok", "{row}");
        assert_eq!(
            borrowed.asked(),
            0,
            "another computer's reading stood in for this login"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_refused_round_drops_the_reading_and_keeps_only_the_list() {
        let now = now_ms();
        for status in ["needs_sign_in", "no_quota"] {
            let listing = Listing::new(now);
            listing
                .round(quota_row("ok", Some(&iso(now)), 12.0), now)
                .await;
            listing
                .round(quota_row(status, None, 0.0), now + 60_000)
                .await;
            let kept = listing
                .kept(&identity_key(EMAIL, SUBJECT))
                .await
                .expect("the record");
            assert!(kept["saved"]["reading"].is_null(), "{status}: {kept}");
            assert_eq!(kept["saved"]["banked"]["readAtMs"], now, "{status}: {kept}");
        }
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_removed_account_loses_its_list_and_a_held_one_keeps_it() {
        let now = now_ms();
        let listing = Listing::new(now);
        listing
            .round(quota_row("ok", Some(&iso(now)), 12.0), now)
            .await;
        let quota_key = identity_key(EMAIL, SUBJECT);
        let producer = &listing.computers.producer;
        let held = super::known_accounts(&listing.root).expect("the list");
        producer
            .forget_removed_lists(&super::identities(&held))
            .await;
        assert!(banked::carried(listing.kept(&quota_key).await.as_ref()).is_some());

        producer
            .forget_removed_lists(&std::collections::BTreeSet::new())
            .await;
        let kept = listing.kept(&quota_key).await.expect("the record");
        assert_eq!(banked::carried(Some(&kept)), None, "{kept}");
        assert!(kept["saved"]["reading"].is_object(), "{kept}");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_list_is_kept_while_the_next_account_still_has_not_answered() {
        let now = now_ms();
        let listing = Listing::with(now, "beta", down());
        let registry = listing
            .root
            .join("antigravity-profiles/registry-000000000001.json");
        let mut list: Value =
            serde_json::from_slice(&std::fs::read(&registry).expect("registry")).expect("json");
        let mut beta = list["profiles"][0].clone();
        beta["id"] = json!("beta");
        beta["email"] = json!("beta@example.test");
        beta["identityKey"] = json!(identity_key("beta@example.test", "7"));
        beta["credential"]["identity"]["email"] = json!("beta@example.test");
        beta["credential"]["identity"]["subject"] = json!("7");
        list["revision"] = json!(2);
        list["profiles"]
            .as_array_mut()
            .expect("profiles")
            .push(beta);
        let second = registry.with_file_name("registry-000000000002.json");
        std::fs::write(&second, list.to_string()).expect("registry");
        private(&second, 0o600);
        let instances = listing.root.join("antigravity-instances");
        let login = instances.join("beta/ubuntu");
        std::fs::create_dir_all(&login).expect("login folder");
        private(&instances.join("beta"), 0o700);
        private(&login, 0o700);
        for entry in std::fs::read_dir(instances.join("alpha/ubuntu")).expect("alpha") {
            let entry = entry.expect("credential");
            let copy = login.join(entry.file_name());
            std::fs::copy(entry.path(), &copy).expect("credential");
            private(&copy, 0o600);
        }
        let alpha = identity_key(EMAIL, SUBJECT);
        let producer = listing.computers.producer.clone();
        let both = vec![alpha.clone(), identity_key("beta@example.test", "7")];
        let pass = tokio::spawn(async move { producer.banked_pass(both, now).await });
        while listing.asked() < 2 {
            assert!(!pass.is_finished(), "the second account was never asked");
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(!pass.is_finished(), "the second account answered at once");
        assert!(
            banked::carried(listing.kept(&alpha).await.as_ref()).is_some(),
            "the first list waits for the second account"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_list_that_never_answers_does_not_hold_up_the_usage() {
        let listing = Listing::with(now_ms(), PROFILE, down());
        let started = std::time::Instant::now();
        let row = listing
            .computers
            .shown(quota_row("ok", Some(&iso(now_ms())), 12.0))
            .await;
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "a list that never answered held the usage for {:?}",
            started.elapsed()
        );
        assert_eq!(
            row["windows"].as_array().expect("windows").len(),
            1,
            "{row}"
        );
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
    async fn a_row_that_says_sign_in_again_is_not_read_from_the_computer_a_second_time() {
        let (_dir, root) = fixture_root();
        let computers = Computers::new(
            &root,
            signed_in(identity_key(EMAIL, SUBJECT), now_ms(), 37.0),
        );
        let first = computers.shown(quota_row("needs_sign_in", None, 0.0)).await;
        let second = computers.shown(first.clone()).await;
        assert_eq!(second["status"], "needs_sign_in", "{second}");
        assert!(
            computers.calls().is_empty(),
            "the second reading starts agy nowhere: {second}"
        );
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
