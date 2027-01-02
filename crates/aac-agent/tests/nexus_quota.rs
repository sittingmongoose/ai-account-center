#![allow(clippy::unwrap_used)]

use aac_agent::failover_additional::{
    self as additional, AdditionalEnv, CollectionError, PlanHttpBody, PlanTransport,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, Mutex},
};

const VERIFY_URL: &str = "https://api.fireworks.ai/verifyApiKey";
const USERS_URL: &str = "https://api.fireworks.ai/v1/accounts/acct-alpha/users?filter=email%3D%22home%40example.test%22";
const USAGE_URL: &str =
    "https://api.fireworks.ai/v1/accounts/acct-alpha/users/usr-one/nexusPlanUsage";
const PLANS_URL: &str = "https://api.fireworks.ai/v1/accounts/acct-alpha/nexusPlans";
const KEY_ONE: &str = "fw_fixture_nexus_key_one_0001";
const KEY_TWO: &str = "fw_fixture_nexus_key_two_0002";

enum MockReply {
    Headers(Result<BTreeMap<String, String>, CollectionError>),
    Json(Result<Value, CollectionError>),
}

type Calls = Arc<Mutex<Vec<(String, Vec<(String, String)>)>>>;

struct Mock {
    calls: Calls,
    replies: Mutex<VecDeque<MockReply>>,
}

impl Mock {
    fn new(replies: Vec<MockReply>) -> Self {
        Self {
            calls: Arc::new(Mutex::new(Vec::new())),
            replies: Mutex::new(replies.into()),
        }
    }

    fn urls(&self) -> Vec<String> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .map(|c| c.0.clone())
            .collect()
    }
}

impl PlanTransport for Mock {
    fn request<'a>(
        &'a self,
        url: &'a str,
        headers: &'a [(String, String)],
        _body: Option<&'a [u8]>,
        _text: bool,
    ) -> Pin<Box<dyn Future<Output = Result<PlanHttpBody, CollectionError>> + Send + 'a>> {
        self.calls
            .lock()
            .unwrap()
            .push((url.to_owned(), headers.to_vec()));
        let next = self
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| panic!("unexpected plan JSON call to {url}"));
        Box::pin(async move {
            match next {
                MockReply::Json(res) => res.map(PlanHttpBody::Json),
                MockReply::Headers(_) => panic!("expected JSON reply for {url}"),
            }
        })
    }

    fn request_headers<'a>(
        &'a self,
        url: &'a str,
        headers: &'a [(String, String)],
    ) -> Pin<Box<dyn Future<Output = Result<BTreeMap<String, String>, CollectionError>> + Send + 'a>>
    {
        self.calls
            .lock()
            .unwrap()
            .push((url.to_owned(), headers.to_vec()));
        let next = self
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| panic!("unexpected plan headers call to {url}"));
        Box::pin(async move {
            match next {
                MockReply::Headers(res) => res,
                MockReply::Json(_) => panic!("expected headers reply for {url}"),
            }
        })
    }
}

fn write_private(root: &Path, relative: &str, bytes: &[u8]) -> PathBuf {
    let file = root.join(relative);
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut cur = parent.to_path_buf();
            while cur != root && cur.starts_with(root) {
                fs::set_permissions(&cur, fs::Permissions::from_mode(0o700)).unwrap();
                if !cur.pop() {
                    break;
                }
            }
        }
    }
    fs::write(&file, bytes).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    }
    #[cfg(windows)]
    {
        let user = std::env::var("USERNAME").expect("USERNAME");
        let text = file.to_string_lossy().into_owned();
        let plain = text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned();
        let status = std::process::Command::new("icacls")
            .arg(plain)
            .args(["/inheritance:r", "/grant:r", &format!("{user}:(F)")])
            .stdout(std::process::Stdio::null())
            .status()
            .expect("icacls");
        assert!(status.success());
    }
    file
}

fn write_omp_row(home: &Path, provider: &str, data: &str) {
    let path = home.join(".omp/agent/agent.db");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute(
        "CREATE TABLE IF NOT EXISTS auth_credentials (id INTEGER PRIMARY KEY, provider TEXT, credential_type TEXT, data TEXT, disabled_cause TEXT)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO auth_credentials (provider, credential_type, data) VALUES (?1, 'api_key', ?2)",
        rusqlite::params![provider, data],
    )
    .unwrap();
}

fn env(home: &Path) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    map.insert(
        "XDG_CONFIG_HOME".into(),
        home.join(".config").to_string_lossy().into_owned(),
    );
    map
}

struct Scope {
    _dir: tempfile::TempDir,
    home: PathBuf,
    ccs: PathBuf,
}

fn scope() -> Scope {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let ccs = home.join("scope");
    Scope {
        _dir: dir,
        home,
        ccs,
    }
}

fn stored_key(s: &Scope, key_id: &str, secret: &str) {
    write_private(
        &s.ccs,
        &format!("account-usage/keys/nexus-{key_id}.json"),
        json!({"version": 1, "provider": "nexus", "keyId": key_id, "secret": secret})
            .to_string()
            .as_bytes(),
    );
}

fn candidates(s: &Scope, env_map: &BTreeMap<String, String>) -> Vec<Value> {
    additional::inventory_with(
        "nexus",
        &s.home,
        "ubuntu",
        Some(&s.ccs),
        &AdditionalEnv {
            env_vars: Some(env_map),
            force_plaintext_keys: Some(true),
            ..Default::default()
        },
    )
    .candidates
}

async fn collect(s: &Scope, candidate: &Value, mock: &Mock) -> Value {
    let env_map = env(&s.home);
    additional::collect_with(
        candidate,
        &s.home,
        "ubuntu",
        Some(&s.ccs),
        &AdditionalEnv {
            env_vars: Some(&env_map),
            plan_transport: Some(mock),
            ..Default::default()
        },
    )
    .await
}

fn verify_headers(account_id: &str, email: &str) -> MockReply {
    let mut hdrs = BTreeMap::new();
    hdrs.insert("x-fireworks-account-id".to_owned(), account_id.to_owned());
    hdrs.insert("x-fireworks-developer-email".to_owned(), email.to_owned());
    MockReply::Headers(Ok(hdrs))
}

fn users_reply(account_id: &str, user_id: &str, email: &str) -> MockReply {
    MockReply::Json(Ok(json!({
        "users": [{
            "name": format!("accounts/{account_id}/users/{user_id}"),
            "email": email
        }]
    })))
}

fn usage_reply(rolling: Value, monthly: Value) -> MockReply {
    MockReply::Json(Ok(json!({
        "rollingWindow": rolling,
        "monthly": monthly,
        "passEndTime": "2027-02-15T00:00:00Z",
        "currentPeriodEndTime": "2027-02-16T00:00:00Z"
    })))
}

fn plans_reply(plans: Value) -> MockReply {
    MockReply::Json(Ok(json!({ "nexusPlans": plans })))
}

#[test]
fn nexus_is_an_additional_plan_provider() {
    assert!(additional::handles("nexus"));
    let row = aac_providers::provider("nexus").unwrap();
    assert!(row.dashboard && row.card && row.key_store && row.quota);
    assert_eq!(row.label, "Nexus");
    assert_eq!(row.long_label, "Nexus (Fireworks)");
}

#[tokio::test]
async fn four_step_flow_caches_identity_and_skips_verify_and_users_on_second_poll() {
    let s = scope();
    stored_key(&s, "11111111", KEY_ONE);
    let env_map = env(&s.home);
    let first = candidates(&s, &env_map);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0]["identity"]["kind"], "nexus-credential");

    let mock1 = Mock::new(vec![
        verify_headers("acct-alpha", "home@example.test"),
        users_reply("acct-alpha", "usr-one", "home@example.test"),
        usage_reply(
            json!({"usedPercent": 12.5, "endTime": "2027-01-02T22:00:00Z"}),
            json!({"usedPercent": 3.25, "endTime": "2027-02-02T17:00:00Z"}),
        ),
        plans_reply(json!([
            {"state": "CANCELED", "tier": "STARTER", "level": "LEVEL_1"},
            {"state": "ACTIVE", "tier": "PRO", "level": "PLUS"}
        ])),
    ]);
    let out1 = collect(&s, &first[0], &mock1).await;
    assert_eq!(out1["failureCode"], Value::Null, "{out1}");
    assert_eq!(mock1.urls(), [VERIFY_URL, USERS_URL, USAGE_URL, PLANS_URL]);
    let sample1 = &out1["sample"];
    assert_eq!(sample1["provider"], "nexus");
    assert_eq!(sample1["email"], "home@example.test");
    assert_eq!(sample1["plan"], "pro");
    let windows = sample1["windows"].as_array().unwrap();
    assert_eq!(windows.len(), 2);
    assert_eq!(windows[0]["key"], "5h");
    assert_eq!(windows[0]["usedPercent"], 12.5);
    assert_eq!(windows[0]["remainingPercent"], 87.5);
    assert_eq!(windows[0]["resetAt"], "2027-01-02T22:00:00Z");
    assert_eq!(windows[0]["windowMinutes"], 300.0);
    assert_eq!(windows[1]["key"], "monthly");
    assert_eq!(windows[1]["usedPercent"], 3.25);
    assert_eq!(windows[1]["resetAt"], "2027-02-02T17:00:00Z");

    let second = candidates(&s, &env_map);
    assert_eq!(second.len(), 1);
    assert_eq!(second[0]["identity"]["kind"], "nexus-account");
    assert_eq!(second[0]["email"], "home@example.test");
    assert_eq!(second[0]["locator"], first[0]["locator"]);
    assert_eq!(second[0]["revision"], first[0]["revision"]);

    let mock2 = Mock::new(vec![
        usage_reply(
            json!({"usedPercent": 20.0, "endTime": "2027-01-02T22:00:00Z"}),
            json!({"usedPercent": 4.0, "endTime": "2027-02-02T17:00:00Z"}),
        ),
        plans_reply(json!([{"state": "CANCELING", "level": "MAX"}])),
    ]);
    let out2 = collect(&s, &second[0], &mock2).await;
    assert_eq!(out2["failureCode"], Value::Null, "{out2}");
    assert_eq!(mock2.urls(), [USAGE_URL, PLANS_URL]);
    assert_eq!(out2["sample"]["plan"], "max");
}

#[tokio::test]
async fn cached_identity_re_verifies_on_401_403_and_404_and_reports_refused_key() {
    let s = scope();
    stored_key(&s, "11111111", KEY_ONE);
    let env_map = env(&s.home);
    let initial = candidates(&s, &env_map);
    let seed = Mock::new(vec![
        verify_headers("acct-alpha", "home@example.test"),
        users_reply("acct-alpha", "usr-one", "home@example.test"),
        usage_reply(
            json!({"usedPercent": 5.0, "endTime": "2027-01-02T22:00:00Z"}),
            json!({"usedPercent": 1.0, "endTime": "2027-02-02T17:00:00Z"}),
        ),
        plans_reply(json!([])),
    ]);
    assert_eq!(
        collect(&s, &initial[0], &seed).await["failureCode"],
        Value::Null
    );

    let warm = candidates(&s, &env_map);
    assert_eq!(warm[0]["identity"]["kind"], "nexus-account");

    let not_found_then_ok = Mock::new(vec![
        MockReply::Json(Err(CollectionError {
            credential_rejected: false,
            credential_expired: false,
            status: "error",
            message: "The usage service could not complete the request.",
            failure_code: Some("not_found"),
            retry_after: None,
        })),
        verify_headers("acct-alpha", "home@example.test"),
        users_reply("acct-alpha", "usr-two", "home@example.test"),
        usage_reply(
            json!({"usedPercent": 6.0, "endTime": "2027-01-02T22:00:00Z"}),
            json!({"usedPercent": 2.0, "endTime": "2027-02-02T17:00:00Z"}),
        ),
        plans_reply(json!([])),
    ]);
    let recovered = collect(&s, &warm[0], &not_found_then_ok).await;
    assert_eq!(recovered["failureCode"], Value::Null, "{recovered}");
    assert_eq!(
        not_found_then_ok.urls(),
        [
            USAGE_URL,
            VERIFY_URL,
            USERS_URL,
            "https://api.fireworks.ai/v1/accounts/acct-alpha/users/usr-two/nexusPlanUsage",
            PLANS_URL,
        ]
    );

    let revoked = Mock::new(vec![
        MockReply::Json(Err(CollectionError {
            credential_rejected: true,
            credential_expired: false,
            status: "needs_sign_in",
            message: "The saved credential was rejected by the usage service.",
            failure_code: None,
            retry_after: None,
        })),
        MockReply::Headers(Err(CollectionError {
            credential_rejected: true,
            credential_expired: false,
            status: "needs_sign_in",
            message: "The saved credential was rejected by the usage service.",
            failure_code: None,
            retry_after: None,
        })),
    ]);
    let refused = collect(&s, &warm[0], &revoked).await;
    assert_eq!(refused["failureCode"], "needs_sign_in", "{refused}");
    assert_eq!(refused["refusedCredential"], "settings_key", "{refused}");
    let text = refused.to_string();
    assert!(!text.contains(KEY_ONE));
    assert!(!text.contains("acct-alpha"));
    assert!(!text.contains("home@example.test"));
    let after_revoke = candidates(&s, &env_map);
    assert_eq!(after_revoke[0]["identity"]["kind"], "nexus-credential");
}

#[tokio::test]
async fn rolling_null_omits_5h_and_monthly_stands_alone_and_invalid_percents_are_never_clamped() {
    let s = scope();
    stored_key(&s, "11111111", KEY_ONE);
    let env_map = env(&s.home);
    let found = candidates(&s, &env_map);

    let mock_null_rolling = Mock::new(vec![
        verify_headers("acct-alpha", "home@example.test"),
        users_reply("acct-alpha", "usr-one", "home@example.test"),
        usage_reply(
            Value::Null,
            json!({"usedPercent": 42.0, "endTime": "2027-02-02T17:00:00Z"}),
        ),
        plans_reply(json!([{"state": "ACTIVE", "tier": "PRO"}])),
    ]);
    let out = collect(&s, &found[0], &mock_null_rolling).await;
    let windows = out["sample"]["windows"].as_array().unwrap();
    assert_eq!(windows.len(), 1, "{windows:?}");
    assert_eq!(windows[0]["key"], "monthly");
    assert_eq!(windows[0]["usedPercent"], 42.0);
    assert_eq!(windows[0]["resetAt"], "2027-02-02T17:00:00Z");

    let mock_bad_monthly = Mock::new(vec![
        usage_reply(
            json!({"usedPercent": 100.0, "endTime": "2027-01-02T22:00:00Z"}),
            json!({"usedPercent": 105.0, "endTime": "2027-02-02T17:00:00Z"}),
        ),
        plans_reply(json!([])),
    ]);
    let out_high = collect(&s, &found[0], &mock_bad_monthly).await;
    let w_high = out_high["sample"]["windows"].as_array().unwrap();
    assert_eq!(
        w_high.len(),
        1,
        "over-100 monthly must be omitted, never clamped"
    );
    assert_eq!(w_high[0]["key"], "5h");
    assert_eq!(w_high[0]["usedPercent"], 100.0);

    let mock_both_bad = Mock::new(vec![usage_reply(
        json!({"usedPercent": -0.5, "endTime": "2027-01-02T22:00:00Z"}),
        json!({"usedPercent": "12.5", "endTime": "2027-02-02T17:00:00Z"}),
    )]);
    let out_bad = collect(&s, &found[0], &mock_both_bad).await;
    assert_eq!(out_bad["failureCode"], "provider_error", "{out_bad}");
    assert!(out_bad["sample"].is_null());
}

#[tokio::test]
async fn rate_limit_and_server_error_preserve_identity_cache_and_report_codes() {
    let s = scope();
    stored_key(&s, "11111111", KEY_ONE);
    let env_map = env(&s.home);
    let initial = candidates(&s, &env_map);
    let seed = Mock::new(vec![
        verify_headers("acct-alpha", "home@example.test"),
        users_reply("acct-alpha", "usr-one", "home@example.test"),
        usage_reply(
            json!({"usedPercent": 1.0, "endTime": "2027-01-02T22:00:00Z"}),
            json!({"usedPercent": 1.0, "endTime": "2027-02-02T17:00:00Z"}),
        ),
        plans_reply(json!([])),
    ]);
    assert_eq!(
        collect(&s, &initial[0], &seed).await["failureCode"],
        Value::Null
    );

    let warm = candidates(&s, &env_map);
    let rate_limited = Mock::new(vec![MockReply::Json(Err(CollectionError {
        credential_rejected: false,
        credential_expired: false,
        status: "error",
        message: "The usage service asked to slow down; try again later.",
        failure_code: Some("rate_limited"),
        retry_after: Some(90.0),
    }))]);
    let rl_out = collect(&s, &warm[0], &rate_limited).await;
    assert_eq!(rl_out["failureCode"], "rate_limited");
    assert_eq!(rl_out["retryAfterSeconds"], 90.0);
    assert_eq!(
        candidates(&s, &env_map)[0]["identity"]["kind"],
        "nexus-account"
    );

    let server_err = Mock::new(vec![MockReply::Json(Err(CollectionError {
        credential_rejected: false,
        credential_expired: false,
        status: "error",
        message: "The usage service could not complete the request.",
        failure_code: None,
        retry_after: None,
    }))]);
    let err_out = collect(&s, &warm[0], &server_err).await;
    assert_eq!(err_out["failureCode"], "provider_error");
    assert_eq!(
        candidates(&s, &env_map)[0]["identity"]["kind"],
        "nexus-account"
    );
}

#[tokio::test]
async fn keys_come_from_aac_store_and_omp_only_and_same_account_shares_identity() {
    let s = scope();
    stored_key(&s, "11111111", KEY_ONE);
    write_omp_row(&s.home, "nexus", &json!({"key": KEY_TWO}).to_string());
    write_private(
        &s.home,
        ".local/share/opencode/auth.json",
        json!({"nexus": {"type": "api", "key": "fw_opencode_ignored_9999"}})
            .to_string()
            .as_bytes(),
    );
    let mut env_map = env(&s.home);
    env_map.insert("FIREWORKS_API_KEY".into(), "fw_env_ignored_8888".into());
    env_map.insert("NEXUS_API_KEY".into(), "fw_env_ignored_7777".into());

    let found = candidates(&s, &env_map);
    assert_eq!(found.len(), 2, "only OMP and AAC key store: {found:?}");
    for item in &found {
        let mock = Mock::new(vec![
            verify_headers("accounts/acct-alpha", "home@example.test"),
            users_reply("acct-alpha", "usr-one", "home@example.test"),
            usage_reply(
                json!({"usedPercent": 2.0, "endTime": "2027-01-02T22:00:00Z"}),
                json!({"usedPercent": 1.0, "endTime": "2027-02-02T17:00:00Z"}),
            ),
            plans_reply(json!([])),
        ]);
        assert_eq!(collect(&s, item, &mock).await["failureCode"], Value::Null);
    }

    let verified = candidates(&s, &env_map);
    assert_eq!(verified.len(), 2);
    assert_eq!(verified[0]["identity"]["kind"], "nexus-account");
    assert_eq!(verified[0]["identity"], verified[1]["identity"]);
    assert_ne!(verified[0]["locator"], verified[1]["locator"]);
}

#[test]
fn fireworks_403_marks_credential_rejected_in_quota_refusal() {
    let refusal = aac_agent::quota::refusal("https://api.fireworks.ai/verifyApiKey", 403, b"")
        .expect("403 refusal");
    assert!(refusal.credential_rejected);
    assert_eq!(refusal.status, "needs_sign_in");
}
