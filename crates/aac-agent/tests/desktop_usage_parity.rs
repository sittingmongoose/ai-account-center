//! Offline parity suite for `desktop_helpers.py`, `desktop_usage.py`, and `cursor_usage.py`.
//!
//! Covers all 58 `tests/spec/parser-vectors.json` vectors for `desktop_helpers`/`cursor_usage`,
//! all behavioral scenarios from `desktop_usage_test.py`, `cursor_usage_test.py`, and
//! `cursor_failure_contract_fixture.py`, plus local TCP HTTP safety tests.
#![allow(clippy::unwrap_used)]

use aac_agent::desktop_usage::{
    self as du, CURSOR_CURRENT_USAGE_URL, CURSOR_MEMBERSHIP_URL, CURSOR_PLAN_INFO_URL,
    CURSOR_PROFILE_URL, CURSOR_SUMMARY_URL, Credential, DesktopEnv, DesktopTransport,
    ReqwestDesktopTransport, UsageError,
};
use aac_agent::failover_additional::{
    self as additional, AdditionalEnv, CollectionError, PlanHttpBody, PlanTransport, PortalError,
    PortalTransport,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rusqlite::Connection;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    path::Path,
    pin::Pin,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const NOW_ISO: &str = "2026-10-14T12:00:00Z";
const NOW_SECS: f64 = 1_791_979_200.0;
const RESET_MS: i64 = 1_792_022_400_000;
const RESET_ISO: &str = "2026-10-15T00:00:00Z";

fn fake_jwt(claims: Value) -> String {
    let payload = URL_SAFE_NO_PAD.encode(claims.to_string().as_bytes());
    format!("fake.{payload}.signature")
}

fn sha256_file(path: &Path) -> String {
    let mut h = Sha256::new();
    h.update(fs::read(path).expect("read file for sha256"));
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn test_env_map(home: &Path) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    map.insert(
        "XDG_CONFIG_HOME".into(),
        home.join(".config").to_string_lossy().into_owned(),
    );
    map
}

struct QueueDesktopTransport {
    replies: Mutex<VecDeque<Result<Value, UsageError>>>,
}

impl QueueDesktopTransport {
    fn new(replies: Vec<Result<Value, UsageError>>) -> Self {
        Self {
            replies: Mutex::new(replies.into()),
        }
    }
}

impl DesktopTransport for QueueDesktopTransport {
    fn request_json<'a>(
        &'a self,
        url: &'a str,
        _headers: &'a [(String, String)],
        _body: Option<&'a Value>,
        _form: bool,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<Value, UsageError>> + Send + 'a>> {
        let next = self
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| panic!("unexpected DesktopTransport call to {url}"));
        Box::pin(async move { next })
    }
}

type PlanCall = (String, Vec<(String, String)>, Option<Vec<u8>>);

struct QueuePlanTransport {
    replies: Mutex<VecDeque<Result<PlanHttpBody, CollectionError>>>,
    calls: Mutex<Vec<PlanCall>>,
}

impl QueuePlanTransport {
    fn json_replies(replies: Vec<Result<Value, CollectionError>>) -> Self {
        Self {
            replies: Mutex::new(
                replies
                    .into_iter()
                    .map(|r| r.map(PlanHttpBody::Json))
                    .collect(),
            ),
            calls: Mutex::new(Vec::new()),
        }
    }

    fn call_urls(&self) -> Vec<String> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .map(|(u, _, _)| u.clone())
            .collect()
    }

    fn calls(&self) -> Vec<PlanCall> {
        self.calls.lock().unwrap().clone()
    }
}

impl PlanTransport for QueuePlanTransport {
    fn request<'a>(
        &'a self,
        url: &'a str,
        headers: &'a [(String, String)],
        body: Option<&'a [u8]>,
        _text: bool,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<PlanHttpBody, CollectionError>> + Send + 'a>>
    {
        self.calls.lock().unwrap().push((
            url.to_owned(),
            headers.to_vec(),
            body.map(|b| b.to_vec()),
        ));
        let next = self
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| panic!("unexpected PlanTransport call to {url}"));
        Box::pin(async move { next })
    }
}

struct MockPortal {
    email: String,
    team_id: String,
    quota: Value,
    calls: AtomicUsize,
}

impl MockPortal {
    fn new(email: &str, team_id: &str, quota: Value) -> Self {
        Self {
            email: email.to_owned(),
            team_id: team_id.to_owned(),
            quota,
            calls: AtomicUsize::new(0),
        }
    }
}

impl PortalTransport for MockPortal {
    fn get<'a>(
        &'a self,
        route: &'a str,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<Value, PortalError>> + Send + 'a>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let resp = if route == "/api/auth/me" {
            Ok(json!({ "email": self.email, "userId": "u-1" }))
        } else if route == "/api/portal/teams" {
            Ok(json!({ "teams": [{ "team_id": self.team_id, "team_name": "Fixture" }] }))
        } else {
            Ok(json!({ "subscription_quota": self.quota }))
        };
        Box::pin(async move { resp })
    }
}

fn cursor_cred(plan: Option<&str>) -> Credential {
    let token = fake_jwt(json!({"sub": "auth0|fixture", "email": "one@example.test"}));
    Credential {
        access: token,
        source: "Fixture".into(),
        refresh: String::new(),
        expires: None,
        email: Some("one@example.test".into()),
        project: None,
        plan: plan.map(str::to_owned),
        google_client: None,
    }
}

fn cursor_plan_info(overrides: Value) -> Value {
    let mut info = json!({
        "includedUsagePeriod": "INCLUDED_USAGE_PERIOD_WEEKLY",
        "includedUsageResetsAt": RESET_MS.to_string(),
        "billingCycleEnd": "1794697200000",
        "planName": "Premium"
    });
    if let (Some(dst), Some(src)) = (info.as_object_mut(), overrides.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    json!({ "isMerged": true, "planInfo": info })
}

fn cursor_current(value: Value) -> Value {
    json!({
        "enabled": true,
        "billingCycleEnd": "1794697200000",
        "planUsage": {
            "totalPercentUsed": value,
            "autoPercentUsed": 91,
            "apiPercentUsed": 98,
            "includedSpend": 100,
            "totalSpend": 100,
            "limit": 10000
        },
        "private": "not-for-export"
    })
}

fn cursor_summary() -> Value {
    json!({
        "billingCycleEnd": "2026-11-14T00:00:00Z",
        "individualUsage": {
            "plan": {"used": 1234, "limit": 10000, "autoPercentUsed": 7, "apiPercentUsed": 35},
            "onDemand": {"used": 250, "limit": 2000, "remaining": 1750}
        }
    })
}

#[cfg(windows)]
fn private_acl(path: &Path) {
    let user = std::env::var("USERNAME").expect("USERNAME");
    let text = path.to_string_lossy();
    let plain = text.strip_prefix(r"\\?\").unwrap_or(&text);
    let status = std::process::Command::new("icacls")
        .arg(plain)
        .args(["/inheritance:r", "/grant:r", &format!("{user}:(F)")])
        .stdout(std::process::Stdio::null())
        .status()
        .expect("icacls");
    assert!(status.success(), "icacls {}", path.display());
}

#[test]
fn parser_vectors_json_all_desktop_helpers_and_cursor_cases() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let raw = fs::read_to_string(root.join("tests/spec/parser-vectors.json"))
        .expect("read parser-vectors.json");
    let doc: Value = serde_json::from_str(&raw).expect("parse parser-vectors.json");
    let now = doc["nowUnixSeconds"].as_f64().expect("nowUnixSeconds");
    let cases = doc["cases"].as_array().expect("cases");
    let mut checked = 0usize;
    for case in cases {
        let module = case["module"].as_str().unwrap_or("");
        let func = case["function"].as_str().unwrap_or("");
        let input = &case["input"];
        let expected = &case["python"];
        match (module, func) {
            ("desktop_helpers", "number") => {
                let actual = du::number(input).map(|n| json!(n)).unwrap_or(Value::Null);
                if let (Some(a), Some(e)) = (actual.as_f64(), expected.as_f64()) {
                    assert!((a - e).abs() < 1e-12, "number({input}): got {a}, want {e}");
                } else {
                    assert_eq!(actual, *expected, "number({input})");
                }
                checked += 1;
            }
            ("desktop_helpers", "reset_at") => {
                let actual = du::reset_at(input)
                    .map(Value::String)
                    .unwrap_or(Value::Null);
                assert_eq!(actual, *expected, "reset_at({input})");
                checked += 1;
            }
            ("desktop_helpers", "retry_after_seconds") => {
                let actual = json!(du::retry_after_seconds(input, Some(now)));
                assert_eq!(actual, *expected, "retry_after_seconds({input})");
                checked += 1;
            }
            ("cursor_usage", "_milliseconds_reset") => {
                let actual = du::cursor_milliseconds_reset(input)
                    .map(Value::String)
                    .unwrap_or(Value::Null);
                assert_eq!(actual, *expected, "_milliseconds_reset({input})");
                checked += 1;
            }
            _ => {}
        }
    }
    assert_eq!(
        checked, 58,
        "expected all 58 desktop_helpers + cursor_usage vectors"
    );
}

#[test]
fn desktop_helpers_safe_text_reset_at_retry_after_and_invalid_grant_parity() {
    assert_eq!(du::safe_text(&json!("Bearer\u{00a0}secret"), 160), None);
    assert_eq!(du::safe_text(&json!("bearer\tsecret"), 160), None);
    assert_eq!(
        du::safe_text(&json!("\x1fhello"), 160).as_deref(),
        Some("hello")
    );
    assert_eq!(du::safe_text(&json!("hel\x1flo"), 160), None);
    assert_eq!(du::reset_at(&json!(" 2026-10-01T00:00:00Z ")), None);
    assert_eq!(du::reset_at(&json!("2026-10-01T00:00:00z")), None);
    assert_eq!(
        du::reset_at(&json!("2026-10-01T00:00:00-04:00")).as_deref(),
        Some("2026-10-01T04:00:00Z")
    );
    assert_eq!(
        du::retry_after_seconds(&json!("Thu, 01 Jan 1970 00:46:40 GMT"), Some(1000.25)),
        1800
    );
    assert_eq!(du::retry_after_seconds(&json!("0"), Some(1000.25)), 300);
    assert_eq!(
        du::retry_after_seconds(&json!("999999999999"), Some(1000.25)),
        86_400
    );
    assert_eq!(du::retry_after_seconds(&Value::Null, Some(1000.25)), 600);
    assert_eq!(du::retry_after_seconds(&json!("-1"), Some(1000.25)), 600);
    assert_eq!(
        du::retry_after_seconds(&json!("x".repeat(129)), Some(1000.25)),
        600
    );

    assert!(du::is_invalid_grant(
        br#"{"error":"invalid_grant","error_description":"revoked"}"#
    ));
    for bad in [
        br#"{"error":"invalid_request"}"#.as_slice(),
        b"not json",
        b"",
        br#"["invalid_grant"]"#,
        br#"{"error":["invalid_grant"]}"#,
        b"{\"error\":\"invalid_grant \xff\"}",
    ] {
        assert!(!du::is_invalid_grant(bad), "should reject {bad:?}");
    }

    let muse_null_dur = du::normalize_muse(&json!({
        "subs_usage": {
            "weekly": {"used_percent": 5, "window_duration_mins": null}
        }
    }));
    assert_eq!(muse_null_dur.len(), 1);
    assert!(muse_null_dur[0]["windowMinutes"].is_null());
}

#[test]
fn normalize_antigravity_reads_omitted_fraction_with_reset_time_as_zero() {
    let payload = json!({
        "groups": [{
            "displayName": "Gemini Models",
            "buckets": [
                {
                    "bucketId": "gemini-5h",
                    "window": "5h",
                    "resetTime": "2026-12-03T04:00:00Z"
                },
                {
                    "bucketId": "amount-only",
                    "window": "weekly",
                    "remainingAmount": 25,
                    "resetTime": "2026-12-09T23:00:00Z"
                },
                {
                    "bucketId": "out-of-range",
                    "window": "5h",
                    "remainingFraction": 1.5,
                    "resetTime": "2026-12-03T04:00:00Z"
                },
                {
                    "bucketId": "unlimited-bucket",
                    "window": "weekly",
                    "unlimited": true,
                    "resetTime": "2026-12-09T23:00:00Z"
                },
                {
                    "bucketId": "empty-bucket",
                    "window": "5h"
                }
            ]
        }]
    });
    let windows = du::normalize_antigravity(&payload);
    assert_eq!(windows.len(), 4);
    assert_eq!(windows[0]["key"], "gemini-5h");
    assert_eq!(windows[0]["remainingPercent"], 0.0);
    assert_eq!(windows[0]["usedPercent"], 100.0);
    assert_eq!(windows[0]["resetAt"], "2026-12-03T04:00:00Z");

    assert_eq!(windows[1]["key"], "amount-only");
    assert!(windows[1]["remainingPercent"].is_null());
    assert_eq!(windows[1]["remaining"], 25.0);

    assert_eq!(windows[2]["key"], "out-of-range");
    assert!(windows[2]["remainingPercent"].is_null());

    assert_eq!(windows[3]["key"], "unlimited-bucket");
    assert!(windows[3]["remainingPercent"].is_null());
    assert_eq!(windows[3]["unlimited"], true);
}

#[test]
fn standalone_credential_discovery_reads_without_mutation() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let env_map = test_env_map(home);

    let omp_path = home.join(".omp/agent/agent.db");
    fs::create_dir_all(omp_path.parent().unwrap()).unwrap();
    let conn = Connection::open(&omp_path).unwrap();
    conn.execute(
        "CREATE TABLE auth_credentials(provider TEXT,credential_type TEXT,data TEXT,disabled_cause TEXT)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO auth_credentials VALUES(?,?,?,?)",
        rusqlite::params![
            "muse-code",
            "oauth",
            json!({"access": json!({"oauthAccessToken": "dca:fixture-login", "apiKey": "sk-never-export"}).to_string()}).to_string(),
            Option::<String>::None
        ],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO auth_credentials VALUES(?,?,?,?)",
        rusqlite::params![
            "muse-code",
            "oauth",
            json!({"access": "dca:disabled"}).to_string(),
            Some("disabled")
        ],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO auth_credentials VALUES(?,?,?,?)",
        rusqlite::params![
            "muse-code",
            "api_key",
            json!({"access": "sk-key"}).to_string(),
            Option::<String>::None
        ],
    )
    .unwrap();
    drop(conn);
    let before = sha256_file(&omp_path);
    let cred = du::muse_credentials(home, Some(&env_map)).expect("omp muse cred");
    assert_eq!(cred.access, "dca:fixture-login");
    assert_eq!(cred.source, "OMP");
    assert_eq!(sha256_file(&omp_path), before);
    assert!(!format!("{cred:?}").contains("fixture-login"));

    let muse_auth = home.join(".config/muse/auth.json");
    fs::create_dir_all(muse_auth.parent().unwrap()).unwrap();
    fs::write(
        &muse_auth,
        json!({"providers": {"meta": {"access_token": "dca:native-login", "user_email": "example@example.com"}}}).to_string(),
    )
    .unwrap();
    let mut rel_env = BTreeMap::new();
    rel_env.insert("XDG_CONFIG_HOME".into(), "relative-ignored".into());
    let native_muse = du::muse_credentials(home, Some(&rel_env)).expect("native muse");
    assert_eq!(native_muse.access, "dca:native-login");
    assert_eq!(native_muse.source, "Muse CLI");
    assert_eq!(native_muse.email.as_deref(), Some("example@example.com"));

    let vscdb = home.join("Library/Application Support/Cursor/User/globalStorage/state.vscdb");
    fs::create_dir_all(vscdb.parent().unwrap()).unwrap();
    let cconn = Connection::open(&vscdb).unwrap();
    cconn
        .execute(
            "CREATE TABLE ItemTable(key TEXT PRIMARY KEY,value TEXT)",
            [],
        )
        .unwrap();
    let token = fake_jwt(json!({"sub": "user_123", "exp": 2_000_000_000}));
    cconn
        .execute(
            "INSERT INTO ItemTable VALUES(?,?)",
            rusqlite::params!["cursorAuth/accessToken", &token],
        )
        .unwrap();
    cconn
        .execute(
            "INSERT INTO ItemTable VALUES(?,?)",
            rusqlite::params!["cursorAuth/refreshToken", "cursor-refresh-secret"],
        )
        .unwrap();
    cconn
        .execute(
            "INSERT INTO ItemTable VALUES(?,?)",
            rusqlite::params!["cursorAuth/cachedEmail", "example@example.com"],
        )
        .unwrap();
    cconn
        .execute(
            "INSERT INTO ItemTable VALUES(?,?)",
            rusqlite::params!["cursorAuth/stripeMembershipType", "premium"],
        )
        .unwrap();
    drop(cconn);
    let ccred = du::cursor_credentials(home, "mac", Some(&env_map)).expect("cursor cred");
    assert_eq!(ccred.access, token);
    assert_eq!(ccred.refresh, "cursor-refresh-secret");
    assert_eq!(ccred.expires, Some(2_000_000_000_000.0));
    assert_eq!(ccred.email.as_deref(), Some("example@example.com"));
    assert_eq!(ccred.plan.as_deref(), Some("premium"));

    let agy_path = home.join(".gemini/antigravity-cli/antigravity-oauth-token");
    fs::create_dir_all(agy_path.parent().unwrap()).unwrap();
    fs::write(
        &agy_path,
        json!({
            "auth_method": "consumer",
            "id_token": fake_jwt(json!({"email": "agy@example.com", "sub": "12345"})),
            "token": {
                "access_token": "agy-access",
                "refresh_token": "agy-refresh",
                "expiry": "2026-10-15T00:00:00Z"
            }
        })
        .to_string(),
    )
    .unwrap();
    let acred = du::antigravity_credentials(home).expect("antigravity cred");
    assert_eq!(acred.access, "agy-access");
    assert_eq!(acred.refresh, "agy-refresh");
    assert_eq!(acred.email.as_deref(), Some("agy@example.com"));
    assert_eq!(acred.expires, Some(RESET_MS as f64));
    assert_eq!(acred.google_client.as_deref(), Some("consumer"));
}

#[tokio::test]
#[cfg_attr(
    windows,
    ignore = "the Muse console capsule store is Unix-only, as in muse_console.py"
)]
async fn standalone_muse_collect_contract_and_portal_capsule_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let env_map = test_env_map(home);

    let empty = du::collect_with(
        "muse",
        "ubuntu",
        home,
        &DesktopEnv {
            env_vars: Some(&env_map),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(empty["status"], "unavailable");
    assert_eq!(empty["windows"], json!([]));
    let keys: Vec<_> = empty.as_object().unwrap().keys().cloned().collect();
    for required in [
        "id",
        "provider",
        "providerLabel",
        "label",
        "email",
        "plan",
        "platform",
        "source",
        "status",
        "message",
        "fetchedAt",
        "sampledAt",
        "isActive",
        "windows",
        "capabilities",
    ] {
        assert!(keys.iter().any(|k| k == required), "missing key {required}");
    }
    assert_eq!(keys.len(), 15);

    let muse_cred = Credential {
        access: "dca:private-fixture".into(),
        source: "Muse CLI".into(),
        refresh: String::new(),
        expires: None,
        email: None,
        project: None,
        plan: None,
        google_client: None,
    };
    let transport = QueueDesktopTransport::new(vec![Ok(json!({
        "user_email": "example@example.com",
        "subs_tier_name": "High Usage",
        "is_subs_active": true,
        "api_key": "sk-never-export"
    }))]);
    let omitted = du::collect_with(
        "muse",
        "ubuntu",
        home,
        &DesktopEnv {
            now_secs: Some(NOW_SECS),
            env_vars: Some(&env_map),
            desktop_transport: Some(&transport),
            credential: Some(muse_cred.clone()),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(omitted["status"], "unavailable");
    assert_eq!(omitted["email"], "example@example.com");
    assert_eq!(omitted["plan"], "High Usage");
    assert!(omitted["message"].as_str().unwrap().contains("omitted"));
    assert_eq!(omitted["windows"], json!([]));
    assert!(!omitted.to_string().contains("never-export"));
    assert!(!omitted.to_string().contains("private-fixture"));

    let ok_transport = QueueDesktopTransport::new(vec![Ok(json!({
        "api_key": "sk-never-export",
        "user_email": "example@example.com",
        "subs_tier_name": "High Usage",
        "subs_usage": {"weekly": {"used_percent": 6, "resets_at": 1790812800}}
    }))]);
    let ok = du::collect_with(
        "muse",
        "ubuntu",
        home,
        &DesktopEnv {
            now_secs: Some(NOW_SECS),
            env_vars: Some(&env_map),
            desktop_transport: Some(&ok_transport),
            credential: Some(muse_cred.clone()),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(ok["status"], "ok");
    assert_eq!(ok["email"], "example@example.com");
    assert_eq!(ok["windows"][0]["usedPercent"], 6.0);
    assert!(!ok.to_string().contains("never-export"));

    let capsule_dir = home.join(".ccs/account-usage");
    fs::create_dir_all(&capsule_dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&capsule_dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let capsule_path = capsule_dir.join("muse-console-session.json");
    fs::write(
        &capsule_path,
        json!({
            "schemaVersion": 1,
            "provider": "muse",
            "origin": "https://dev.meta.ai",
            "email": "example@example.com",
            "plan": "High Usage",
            "teamId": "42",
            "cookies": [
                {"name": "llama_dev_sess", "value": "sess-val", "domain": ".dev.meta.ai", "path": "/", "secure": true, "hostOnly": false, "expirationDate": NOW_SECS + 3600.0},
                {"name": "llm_sess", "value": "llm-val", "domain": ".dev.meta.ai", "path": "/", "secure": true, "hostOnly": false, "expirationDate": NOW_SECS + 3600.0}
            ]
        })
        .to_string(),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&capsule_path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    #[cfg(windows)]
    private_acl(&capsule_path);
    let portal = MockPortal::new(
        "example@example.com",
        "42",
        json!({
            "tier": "High Usage",
            "window_weighted_used": "250",
            "window_weighted_limit": "1000",
            "window_duration_secs": 18000,
            "window_resets_at": "1792022400",
            "weekly_weighted_used": "500",
            "weekly_weighted_limit": "5000",
            "weekly_resets_at": "1792540800"
        }),
    );
    let verify_transport = QueueDesktopTransport::new(vec![Ok(json!({
        "user_email": "example@example.com",
        "subs_tier_name": "High Usage",
        "is_subs_active": true
    }))]);
    let mut muse_with_email = muse_cred;
    muse_with_email.email = Some("example@example.com".into());
    let web = du::collect_with(
        "muse",
        "ubuntu",
        home,
        &DesktopEnv {
            now_secs: Some(NOW_SECS),
            env_vars: Some(&env_map),
            desktop_transport: Some(&verify_transport),
            portal_transport: Some(&portal),
            credential: Some(muse_with_email),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(web["status"], "ok");
    assert!(
        web["source"]
            .as_str()
            .unwrap()
            .ends_with(" + authenticated Meta web quota")
    );
    assert_eq!(web["windows"][0]["usedPercent"], 25.0);
}

#[tokio::test]
async fn cursor_native_and_failover_parity_all_plans_edge_cases_and_identity_conflict() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();

    let cookie = du::cursor_cookie(&cursor_cred(None)).unwrap();
    assert!(cookie.starts_with("WorkosCursorSessionToken=fixture%3A%3A"));
    let bad_cookie = du::cursor_cookie(&Credential {
        access: "not-a-jwt".into(),
        source: "Fixture".into(),
        refresh: String::new(),
        expires: None,
        email: None,
        project: None,
        plan: None,
        google_client: None,
    })
    .unwrap_err();
    assert_eq!(bad_cookie.status, "needs_sign_in");

    let legacy = du::cursor_normalize_legacy(&json!({
        "billingCycleEnd": 0,
        "endOfMonth": "2026-10-01T00:00:00Z",
        "individualUsage": {"plan": {"used": 667, "limit": 2000}}
    }));
    assert_eq!(legacy[0]["resetAt"], "2026-10-01T00:00:00Z");
    let float_period = du::cursor_normalize_shared(
        &cursor_current(json!(12.3456)),
        &cursor_plan_info(json!({"includedUsagePeriod": 2.0})),
        "premium",
    );
    assert_eq!(float_period[0]["key"], "grok-shared-weekly");
    assert_eq!(float_period[0]["resetAt"], RESET_ISO);

    let replies = || {
        vec![
            Ok(json!({"membershipType": "premium"})),
            Ok(cursor_current(json!(0))),
            Ok(cursor_plan_info(json!({}))),
            Ok(json!({})),
            Ok(json!({})),
        ]
    };
    let native_client = QueuePlanTransport::json_replies(replies());
    let native = du::collect_with(
        "cursor",
        "ubuntu",
        home,
        &DesktopEnv {
            now_secs: Some(NOW_SECS),
            plan_transport: Some(&native_client),
            credential: Some(cursor_cred(Some("ultra"))),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(native["status"], "ok");
    assert_eq!(native["observedPlan"], "premium");
    assert_eq!(native["observedPlanAt"], NOW_ISO);

    let fo_client = QueuePlanTransport::json_replies(replies());
    let fo_candidate = json!({
        "_provider": "cursor",
        "_credential": {
            "access": cursor_cred(Some("ultra")).access,
            "source": "Fixture",
            "refresh": "",
            "expires": null,
            "email": "one@example.test",
            "project": null,
            "plan": "ultra",
            "google_client": null
        },
        "email": "one@example.test",
        "plan": "ultra"
    });
    let failover = additional::collect_with(
        &fo_candidate,
        home,
        "ubuntu",
        None,
        &AdditionalEnv {
            now_secs: Some(NOW_SECS),
            plan_transport: Some(&fo_client),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(native["windows"], failover["sample"]["windows"]);
    assert_eq!(native["windows"][0]["usedPercent"], 0.0);

    let fail_client = QueuePlanTransport::json_replies(vec![
        Ok(json!({"membershipType": "premium"})),
        Err(CollectionError {
            credential_rejected: false,
            credential_expired: false,
            status: "error",
            message: "Provider unavailable",
            failure_code: None,
            retry_after: None,
        }),
    ]);
    let failed_native = du::collect_with(
        "cursor",
        "ubuntu",
        home,
        &DesktopEnv {
            now_secs: Some(NOW_SECS),
            plan_transport: Some(&fail_client),
            credential: Some(cursor_cred(Some("ultra"))),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(failed_native["status"], "unavailable");
    assert_eq!(failed_native["windows"], json!([]));
    assert_eq!(failed_native["observedPlan"], "premium");
    assert_eq!(failed_native["observedPlanAt"], NOW_ISO);

    let mismatch_client = QueuePlanTransport::json_replies(vec![
        Ok(json!({"membershipType": "premium"})),
        Ok(cursor_current(json!(12.3456))),
        Ok(cursor_plan_info(json!({}))),
        Ok(cursor_summary()),
        Ok(json!({"email": "other@example.test"})),
    ]);
    let mismatch_native = du::collect_with(
        "cursor",
        "ubuntu",
        home,
        &DesktopEnv {
            now_secs: Some(NOW_SECS),
            plan_transport: Some(&mismatch_client),
            credential: Some(cursor_cred(Some("ultra"))),
            ..Default::default()
        },
    )
    .await;
    assert!(mismatch_native["plan"].is_null());
    assert_eq!(mismatch_native["windows"], json!([]));
    assert!(mismatch_native.get("observedPlan").is_none());
    assert_eq!(mismatch_native["failureCode"], "account_mismatch");

    let hdr_client = QueuePlanTransport::json_replies(vec![
        Ok(json!({"membershipType": "plus"})),
        Ok(cursor_current(json!(12.3456))),
        Ok(cursor_plan_info(json!({}))),
        Ok(cursor_summary()),
        Ok(json!({})),
    ]);
    let plus = du::collect_with(
        "cursor",
        "ubuntu",
        home,
        &DesktopEnv {
            now_secs: Some(NOW_SECS),
            plan_transport: Some(&hdr_client),
            credential: Some(cursor_cred(Some("ultra"))),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(plus["windows"][0]["label"], "Grok");
    assert_eq!(
        hdr_client.call_urls(),
        vec![
            CURSOR_MEMBERSHIP_URL,
            CURSOR_CURRENT_USAGE_URL,
            CURSOR_PLAN_INFO_URL,
            CURSOR_SUMMARY_URL,
            CURSOR_PROFILE_URL,
        ]
    );
    let calls = hdr_client.calls();
    assert_eq!(calls[1].2.as_deref(), Some(b"{}".as_slice()));
    assert!(
        calls[1]
            .1
            .iter()
            .any(|(k, v)| k == "Connect-Protocol-Version" && v == "1")
    );
    assert!(
        !calls[1]
            .1
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("cookie"))
    );
    assert!(
        calls[0]
            .1
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("cookie"))
    );
    assert!(
        !calls[0]
            .1
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("authorization"))
    );
}

async fn spawn_one_shot_http(response: Vec<u8>) -> (String, tokio::task::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 4096];
        let n = socket.read(&mut buf).await.unwrap_or(0);
        let req = String::from_utf8_lossy(&buf[..n]).into_owned();
        let _ = socket.write_all(&response).await;
        let _ = socket.shutdown().await;
        req
    });
    (format!("http://{addr}/test"), handle)
}

#[tokio::test]
async fn reqwest_desktop_transport_enforces_no_redirect_cap_429_401_and_400_invalid_grant() {
    let transport = ReqwestDesktopTransport::new(Some(1000.25)).unwrap();

    let (url, req_task) = spawn_one_shot_http(
        b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 13\r\n\r\n{\"groups\":[]}".to_vec(),
    )
    .await;
    let resp = transport
        .request_json(
            &url,
            &[("User-Agent".into(), "aac-test-agent/1.0".into())],
            Some(&json!({})),
            false,
        )
        .await
        .unwrap();
    assert_eq!(resp, json!({"groups": []}));
    let raw_req = req_task.await.unwrap();
    assert!(raw_req.to_lowercase().contains(&format!(
        "user-agent: {}",
        "aac-test-agent/1.0".to_lowercase()
    )));

    let (url302, _t) = spawn_one_shot_http(
        b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/other\r\nContent-Length: 0\r\n\r\n"
            .to_vec(),
    )
    .await;
    let err302 = transport
        .request_json(&url302, &[], None, false)
        .await
        .unwrap_err();
    assert_eq!(err302.status, "error");
    assert_eq!(
        err302.message,
        "The usage service returned an unexpected redirect."
    );

    let (url429, _t) = spawn_one_shot_http(
        b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: Thu, 01 Jan 1970 00:46:40 GMT\r\nContent-Length: 19\r\n\r\nsk-private-response"
            .to_vec(),
    )
    .await;
    let err429 = transport
        .request_json(&url429, &[], None, false)
        .await
        .unwrap_err();
    assert_eq!(err429.status, "error");
    assert_eq!(err429.failure_code, Some("rate_limited"));
    assert_eq!(err429.retry_after, Some(1800));
    assert!(!err429.message.contains("sk-private"));

    let (url401, _t) = spawn_one_shot_http(
        b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 14\r\n\r\nprivate-secret".to_vec(),
    )
    .await;
    let err401 = transport
        .request_json(&url401, &[], None, false)
        .await
        .unwrap_err();
    assert_eq!(err401.status, "needs_sign_in");
    assert!(!err401.message.contains("private-secret"));

    let (url400_ig, _t) = spawn_one_shot_http(
        b"HTTP/1.1 400 Bad Request\r\nContent-Length: 62\r\n\r\n{\"error\":\"invalid_grant\",\"error_description\":\"ya29.FAKE-body\"}"
            .to_vec(),
    )
    .await;
    let err400_ig = transport
        .request_json(&url400_ig, &[], None, false)
        .await
        .unwrap_err();
    assert_eq!(err400_ig.status, "needs_sign_in");
    assert_eq!(
        err400_ig.message,
        "The saved account's sign-in has expired or was revoked."
    );
    assert!(!err400_ig.message.contains("ya29"));

    let (url500_ig, _t) = spawn_one_shot_http(
        b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 25\r\n\r\n{\"error\":\"invalid_grant\"}"
            .to_vec(),
    )
    .await;
    let err500_ig = transport
        .request_json(&url500_ig, &[], None, false)
        .await
        .unwrap_err();
    assert_eq!(err500_ig.status, "error");

    let big_body = format!("{{\"a\":\"{}\"}}", "x".repeat(66_000));
    let raw_big = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}",
        big_body.len(),
        big_body
    )
    .into_bytes();
    let (url_big, _t) = spawn_one_shot_http(raw_big).await;
    let err_big = transport
        .request_json(&url_big, &[], None, false)
        .await
        .unwrap_err();
    assert_eq!(err_big.status, "error");
    assert_eq!(
        err_big.message,
        "The usage service response exceeded its size limit."
    );
}

#[test]
fn standalone_credentials_omp_and_auth_json_fallbacks_and_handles_table() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let env_map = test_env_map(home);

    let auth_path = home.join(".config/Cursor/auth.json");
    fs::create_dir_all(auth_path.parent().unwrap()).unwrap();
    let tok =
        fake_jwt(json!({"sub": "auth0|u", "email": "authjson@example.test", "exp": 1_800_000_000}));
    fs::write(
        &auth_path,
        json!({"accessToken": tok, "refreshToken": "ref-1"}).to_string(),
    )
    .unwrap();
    let c = du::cursor_credentials(home, "ubuntu", Some(&env_map)).expect("auth.json cursor");
    assert_eq!(c.source, "Cursor desktop");
    assert_eq!(c.refresh, "ref-1");
    assert_eq!(c.email.as_deref(), Some("authjson@example.test"));
    fs::remove_file(&auth_path).unwrap();

    let omp_path = home.join(".omp/agent/agent.db");
    fs::create_dir_all(omp_path.parent().unwrap()).unwrap();
    let conn = Connection::open(&omp_path).unwrap();
    conn.execute(
        "CREATE TABLE auth_credentials(provider TEXT,credential_type TEXT,data TEXT,disabled_cause TEXT)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO auth_credentials VALUES(?,?,?,?)",
        rusqlite::params![
            "cursor",
            "oauth",
            json!({"access": tok, "refresh": "omp-cur-ref", "email": "omp-cur@example.test"})
                .to_string(),
            Option::<String>::None
        ],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO auth_credentials VALUES(?,?,?,?)",
        rusqlite::params![
            "google-antigravity",
            "oauth",
            json!({"access": "omp-agy-tok", "refresh": "omp-agy-ref", "projectId": "proj-1", "email": "omp-agy@example.test"}).to_string(),
            Option::<String>::None
        ],
    )
    .unwrap();
    drop(conn);

    let omp_cur = du::cursor_credentials(home, "ubuntu", Some(&env_map)).expect("omp cursor");
    assert_eq!(omp_cur.source, "OMP");
    assert_eq!(omp_cur.refresh, "omp-cur-ref");

    let omp_agy = du::antigravity_credentials(home).expect("omp agy");
    assert_eq!(omp_agy.source, "OMP");
    assert_eq!(omp_agy.project.as_deref(), Some("proj-1"));
    assert_eq!(omp_agy.google_client.as_deref(), Some("antigravity"));

    assert!(du::handles("antigravity"));
    assert!(du::handles("muse"));
    assert!(du::handles("cursor"));
    assert!(!du::handles("codex"));
    assert!(!du::handles("retired-provider"));
    assert!(!du::handles("zz-synthetic"));
}

#[test]
fn desktop_cursor_credentials_take_a_matching_grok_build_session_only() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let env_map = BTreeMap::new();
    let issuer = "https://issuer.example.invalid";
    let expired = fake_jwt(json!({"sub": "auth0|user_1", "iss": issuer, "exp": 1_000_000_000}));
    let vscdb = home.join("Library/Application Support/Cursor/User/globalStorage/state.vscdb");
    fs::create_dir_all(vscdb.parent().unwrap()).unwrap();
    let conn = Connection::open(&vscdb).unwrap();
    conn.execute(
        "CREATE TABLE ItemTable(key TEXT PRIMARY KEY,value TEXT)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO ItemTable VALUES(?,?)",
        rusqlite::params!["cursorAuth/accessToken", &expired],
    )
    .unwrap();
    drop(conn);
    let grok = |claims: Value| {
        fs::create_dir_all(home.join(".grok")).unwrap();
        fs::write(
            home.join(".grok/auth.json"),
            json!({"cursor::session": {"key": fake_jwt(claims), "refresh_token": "synthetic"}})
                .to_string(),
        )
        .unwrap();
    };
    grok(json!({"sub": "auth0|user_1", "iss": issuer, "exp": 4_000_000_000u64}));
    let renewed = du::cursor_credentials(home, "mac", Some(&env_map)).expect("cursor cred");
    assert_ne!(renewed.access, expired);
    assert_eq!(renewed.expires, Some(4_000_000_000_000.0));
    assert_eq!(renewed.source, "Grok Build");
    for claims in [
        json!({"sub": "auth0|user_2", "iss": issuer, "exp": 4_000_000_000u64}),
        json!({"sub": "auth0|user_1", "exp": 4_000_000_000u64}),
        json!({"sub": "auth0|user_1", "iss": 7, "exp": 4_000_000_000u64}),
    ] {
        grok(claims.clone());
        let kept = du::cursor_credentials(home, "mac", Some(&env_map)).expect("cursor cred");
        assert_eq!(kept.access, expired, "{claims}");
        assert_eq!(kept.source, "Cursor desktop");
    }
    fs::write(home.join(".grok/auth.json"), "not json").unwrap();
    assert_eq!(
        du::cursor_credentials(home, "mac", Some(&env_map))
            .unwrap()
            .access,
        expired
    );
}

#[test]
fn desktop_cursor_credentials_take_a_matching_grok_build_session_for_an_omp_only_account() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let env_map = BTreeMap::new();
    let issuer = "https://issuer.example.invalid";
    let expired = fake_jwt(json!({"sub": "auth0|user_1", "iss": issuer, "exp": 1_000_000_000}));
    let omp_path = home.join(".omp/agent/agent.db");
    fs::create_dir_all(omp_path.parent().unwrap()).unwrap();
    let conn = Connection::open(&omp_path).unwrap();
    conn.execute(
        "CREATE TABLE auth_credentials(provider TEXT,credential_type TEXT,data TEXT,disabled_cause TEXT)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO auth_credentials VALUES(?,?,?,?)",
        rusqlite::params![
            "cursor",
            "oauth",
            json!({"access": &expired, "refresh": "omp-cur-ref", "expires": 1_000_000_000_000u64, "email": "omp-cur@example.test"})
                .to_string(),
            Option::<String>::None
        ],
    )
    .unwrap();
    drop(conn);
    let alone = du::cursor_credentials(home, "ubuntu", Some(&env_map)).expect("omp cursor");
    assert_eq!(alone.source, "OMP");
    assert_eq!(alone.access, expired);

    let grok = |claims: Value| {
        fs::create_dir_all(home.join(".grok")).unwrap();
        fs::write(
            home.join(".grok/auth.json"),
            json!({"cursor::session": {"key": fake_jwt(claims), "refresh_token": "synthetic"}})
                .to_string(),
        )
        .unwrap();
    };
    grok(json!({"sub": "auth0|user_1", "iss": issuer, "exp": 4_000_000_000u64}));
    let renewed = du::cursor_credentials(home, "ubuntu", Some(&env_map)).expect("cursor cred");
    assert_ne!(renewed.access, expired);
    assert_eq!(renewed.source, "Grok Build");
    assert_eq!(renewed.expires, Some(4_000_000_000_000.0));
    assert_eq!(renewed.email, alone.email, "the same account");
    for claims in [
        json!({"sub": "auth0|user_2", "iss": issuer, "exp": 4_000_000_000u64}),
        json!({"sub": "auth0|user_1", "exp": 4_000_000_000u64}),
        json!({"sub": "auth0|user_1", "iss": issuer, "exp": 1_000_000_001u64}),
    ] {
        grok(claims.clone());
        let kept = du::cursor_credentials(home, "ubuntu", Some(&env_map)).expect("cursor cred");
        assert_eq!(kept.access, expired, "{claims}");
        assert_eq!(kept.source, "OMP", "{claims}");
        assert_eq!(kept.expires, alone.expires, "{claims}");
    }
    fs::write(home.join(".grok/auth.json"), "not json").unwrap();
    assert_eq!(
        du::cursor_credentials(home, "ubuntu", Some(&env_map))
            .unwrap()
            .access,
        expired
    );
}
