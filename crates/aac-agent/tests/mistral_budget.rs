//! Mistral Vibe plan usage: the key's two monthly budgets from `GET /v1/billing/budget`, the plan
//! name from `GET /v1/billing/subscription`, read with an AAC-stored key or the key omp's
//! Mistral Vibe sign-in saved. Fixtures carry the response shape the mistral-omp worker recorded
//! on 2026-11-28 (REPORT-mistral-omp.md) with every value replaced; no real key or reading.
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

const BUDGET_URL: &str = "https://api.mistral.ai/v1/billing/budget";
const SUBSCRIPTION_URL: &str = "https://api.mistral.ai/v1/billing/subscription";
const FIXTURE_KEY: &str = "mistral-fixture-key-not-real";

type Calls = Arc<Mutex<Vec<(String, Vec<(String, String)>)>>>;

struct Mock {
    calls: Calls,
    replies: Mutex<VecDeque<Result<Value, CollectionError>>>,
}

impl Mock {
    fn new(replies: Vec<Result<Value, CollectionError>>) -> Self {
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
            .unwrap_or_else(|| panic!("unexpected plan HTTP call to {url}"));
        Box::pin(async move { next.map(PlanHttpBody::Json) })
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

/// The recorded shape: two budgets plus top-level copies of the API budget. Values are made up.
fn budget() -> Value {
    json!({
        "usage_percentage": 12.5,
        "initial_budget": 30.0,
        "currency": "USD",
        "reset_at": "2026-12-01T00:00:00Z",
        "api_budget": {"usage_percentage": 12.5, "initial_budget": 30.0, "currency": "USD",
            "reset_at": "2026-12-01T00:00:00Z", "payg_enabled": false},
        "vibe_budget": {"usage_percentage": 6.25, "initial_budget": 300.0, "currency": "USD",
            "reset_at": "2026-12-01T00:00:00Z", "payg_enabled": false}
    })
}

fn subscription() -> Value {
    json!({"plan_name": "INDIVIDUAL", "payg_enabled": false, "vibe_payg_enabled": false, "enterprise": false})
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

fn stored_key(s: &Scope) {
    write_private(
        &s.ccs,
        "account-usage/keys/mistral-11111111.json",
        json!({"version": 1, "provider": "mistral", "keyId": "11111111", "secret": FIXTURE_KEY})
            .to_string()
            .as_bytes(),
    );
}

fn candidates(s: &Scope, env_map: &BTreeMap<String, String>) -> Vec<Value> {
    additional::inventory_with(
        "mistral",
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

#[test]
fn mistral_is_an_additional_plan_provider() {
    assert!(additional::handles("mistral"));
    let row = aac_providers::provider("mistral").unwrap();
    assert!(row.dashboard && row.card && row.key_store && row.quota);
    assert_eq!(row.label, "Mistral Vibe");
}

#[tokio::test]
async fn both_budgets_are_monthly_windows_with_amounts_and_the_plan_name() {
    let s = scope();
    stored_key(&s);
    let found = candidates(&s, &env(&s.home));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["selectors"], json!(["aac-key:11111111"]));
    let mock = Mock::new(vec![Ok(budget()), Ok(subscription())]);
    let out = collect(&s, &found[0], &mock).await;
    assert_eq!(out["failureCode"], Value::Null, "{out}");
    assert_eq!(mock.urls(), [BUDGET_URL, SUBSCRIPTION_URL]);
    for (_, headers) in mock.calls.lock().unwrap().iter() {
        assert!(
            headers
                .iter()
                .any(|(k, v)| k == "Authorization" && v == &format!("Bearer {FIXTURE_KEY}"))
        );
    }
    let sample = &out["sample"];
    assert_eq!(sample["status"], "ok");
    assert_eq!(sample["provider"], "mistral");
    assert_eq!(sample["plan"], "Individual");
    let windows = sample["windows"].as_array().unwrap();
    assert_eq!(windows.len(), 2, "no hourly or weekly window is invented");
    // Main pool: $300 monthly Vibe budget (`rate_limit`, headline meter + burn/pace).
    let vibe = &windows[0];
    assert_eq!(vibe["key"], "vibe-monthly");
    assert_eq!(vibe["label"], "Vibe monthly");
    assert_eq!(vibe["usedPercent"], 6.25);
    assert_eq!(vibe["remainingPercent"], 93.75);
    assert_eq!(vibe["resetAt"], "2026-12-01T00:00:00Z");
    assert_eq!(vibe["windowMinutes"], Value::Null);
    assert_eq!(vibe["used"], 18.75);
    assert_eq!(vibe["limit"], 300.0);
    assert_eq!(vibe["unit"], "USD");
    assert_eq!(vibe["kind"], "rate_limit");
    // Side line: $30 monthly API budget (`spend`, smaller side line on Home).
    let api = &windows[1];
    assert_eq!(api["key"], "api-monthly");
    assert_eq!(api["label"], "API monthly");
    assert_eq!(api["usedPercent"], 12.5);
    assert_eq!(api["remainingPercent"], 87.5);
    assert_eq!(api["resetAt"], "2026-12-01T00:00:00Z");
    assert_eq!(api["windowMinutes"], Value::Null);
    assert_eq!(api["used"], 3.75);
    assert_eq!(api["limit"], 30.0);
    assert_eq!(api["unit"], "USD");
    assert_eq!(api["kind"], "spend");
    // The key never reaches the sample.
    assert!(!out.to_string().contains(FIXTURE_KEY));
}

#[tokio::test]
async fn a_failed_subscription_read_leaves_only_the_plan_name_out() {
    let s = scope();
    stored_key(&s);
    let found = candidates(&s, &env(&s.home));
    let mock = Mock::new(vec![
        Ok(budget()),
        Err(CollectionError {
            status: "error",
            message: "fixture",
            failure_code: None,
            retry_after: None,
        }),
    ]);
    let out = collect(&s, &found[0], &mock).await;
    assert_eq!(out["sample"]["status"], "ok", "{out}");
    assert_eq!(out["sample"]["plan"], Value::Null);
    assert_eq!(out["sample"]["windows"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn an_unreported_budget_is_left_out_and_amounts_need_a_currency() {
    let s = scope();
    stored_key(&s);
    let found = candidates(&s, &env(&s.home));
    let mock = Mock::new(vec![
        Ok(
            json!({"api_budget": {"usage_percentage": "40", "initial_budget": 30.0,
            "currency": null, "reset_at": "2026-12-01T00:00:00Z"}}),
        ),
        Ok(subscription()),
    ]);
    let out = collect(&s, &found[0], &mock).await;
    let windows = out["sample"]["windows"].as_array().unwrap();
    assert_eq!(windows.len(), 1, "{out}");
    assert_eq!(windows[0]["key"], "api-monthly");
    assert_eq!(windows[0]["kind"], "spend");
    assert_eq!(windows[0]["usedPercent"], 40.0);
    assert_eq!(windows[0]["used"], Value::Null);
    assert_eq!(windows[0]["limit"], Value::Null);
    assert_eq!(windows[0]["unit"], Value::Null);
}

#[tokio::test]
async fn no_budget_is_a_failure_never_zero_usage() {
    let s = scope();
    stored_key(&s);
    let found = candidates(&s, &env(&s.home));
    let mock = Mock::new(vec![Ok(json!({"vibe_budget": {"initial_budget": 300.0}}))]);
    let out = collect(&s, &found[0], &mock).await;
    assert!(out["sample"].is_null(), "{out}");
    assert_eq!(out["failureCode"], "provider_error");
    assert_eq!(
        mock.urls(),
        [BUDGET_URL],
        "no plan read after a failed budget"
    );
}

#[tokio::test]
async fn a_rejected_key_needs_sign_in() {
    let s = scope();
    stored_key(&s);
    let found = candidates(&s, &env(&s.home));
    let mock = Mock::new(vec![Err(CollectionError {
        status: "needs_sign_in",
        message: "fixture",
        failure_code: None,
        retry_after: None,
    })]);
    let out = collect(&s, &found[0], &mock).await;
    assert_eq!(out["failureCode"], "needs_sign_in", "{out}");
}

#[tokio::test]
async fn omp_vibe_sign_in_key_is_discovered_but_an_environment_key_is_not() {
    let s = scope();
    // A pay-as-you-go console key usually sits in MISTRAL_API_KEY: never read it.
    let mut env_map = env(&s.home);
    env_map.insert(
        "MISTRAL_API_KEY".into(),
        "mistral-env-fixture-not-real".into(),
    );
    assert!(candidates(&s, &env_map).is_empty());
    write_omp_row(
        &s.home,
        "mistral",
        &json!({"key": FIXTURE_KEY, "source": "login"}).to_string(),
    );
    let found = candidates(&s, &env_map);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["selectors"], json!(["discover"]));
    let mock = Mock::new(vec![Ok(budget()), Ok(subscription())]);
    let out = collect(&s, &found[0], &mock).await;
    assert_eq!(out["sample"]["windows"][0]["key"], "vibe-monthly", "{out}");
    assert_eq!(out["sample"]["windows"][0]["usedPercent"], 6.25, "{out}");
    assert_eq!(out["sample"]["windows"][1]["key"], "api-monthly", "{out}");
    assert_eq!(out["sample"]["windows"][1]["usedPercent"], 12.5, "{out}");
}
