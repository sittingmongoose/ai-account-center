//! RED/GREEN parity & cutover tests for P1 in `aac-http`:
//! - `quota_adapter` / `quota_worker` / `native_status_userinfo`
//! - `antigravity_host::Host::from_root` runs natively with zero scripts/Python
//! - `lifecycle_antigravity` prepares `/usr/bin/bwrap` + `antigravityDriver` with zero Python
//! - `cli::antigravity` runs `signin <profile>` natively without delegating to Node/TS.
#![allow(clippy::unwrap_used)]

use aac_files::antigravity_store::{PrivateCredential, ProviderCallError, sha256_hex};
use aac_http::antigravity_worker::{
    JsonRequester, QuotaDeps, QuotaTransportError, SavedProfile, antigravity_load,
    antigravity_reported_plan, antigravity_service_label, antigravity_services,
    antigravity_summary_has_gemini, collect_snapshot, handle_worker_bytes, normalize_antigravity,
    normalize_antigravity_credits, normalize_antigravity_gemini, request_json_http,
    request_userinfo_http, retry_after_seconds, structural_pools,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Mutex;

fn sample_cred(access: &str, refresh: &str, expiry: &str) -> Vec<u8> {
    json!({
        "auth_method": "consumer",
        "token": {
            "access_token": access,
            "refresh_token": refresh,
            "token_type": "Bearer",
            "expiry": expiry,
        }
    })
    .to_string()
    .into_bytes()
}

fn spawn_one_shot_http(status: &str, headers: &str, body: Vec<u8>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\n{headers}Connection: close\r\n\r\n",
        body.len()
    );
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut req_buf = [0u8; 4096];
        let _ = stream.read(&mut req_buf);
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.write_all(&body);
    });
    format!("http://{addr}/endpoint")
}

#[test]
fn userinfo_http_enforces_no_redirect_cap_duplicate_keys_and_401() {
    let url = spawn_one_shot_http(
        "200 OK",
        "Content-Type: application/json\r\n",
        br#"{"email":"a@b.test","id":"42","verified_email":true}"#.to_vec(),
    );
    let val = request_userinfo_http(&url, "tok").unwrap();
    assert_eq!(val["email"], "a@b.test");

    let redir = spawn_one_shot_http("302 Found", "Location: http://127.0.0.1:1/x\r\n", vec![]);
    assert_eq!(
        request_userinfo_http(&redir, "tok"),
        Err(ProviderCallError::Unavailable)
    );

    let big = spawn_one_shot_http(
        "200 OK",
        "Content-Type: application/json\r\n",
        format!(r#"{{"pad":"{}"}}"#, "x".repeat(17_000)).into_bytes(),
    );
    assert_eq!(
        request_userinfo_http(&big, "tok"),
        Err(ProviderCallError::Unavailable)
    );

    let dup = spawn_one_shot_http(
        "200 OK",
        "Content-Type: application/json\r\n",
        br#"{"email":"a@b.test","email":"evil@b.test"}"#.to_vec(),
    );
    assert_eq!(
        request_userinfo_http(&dup, "tok"),
        Err(ProviderCallError::Unavailable)
    );

    let unauth = spawn_one_shot_http("401 Unauthorized", "", b"{}".to_vec());
    assert_eq!(
        request_userinfo_http(&unauth, "tok"),
        Err(ProviderCallError::NeedsSignIn)
    );
}

#[test]
fn request_json_http_handles_429_retry_after_and_invalid_grant() {
    assert_eq!(retry_after_seconds(Some("120"), 1000.0), 300);
    assert_eq!(retry_after_seconds(Some("900"), 1000.0), 900);
    assert_eq!(retry_after_seconds(Some("999999"), 1000.0), 86400);
    assert_eq!(retry_after_seconds(None, 1000.0), 600);

    let url429 = spawn_one_shot_http(
        "429 Too Many Requests",
        "Retry-After: 900\r\n",
        b"{}".to_vec(),
    );
    let err = request_json_http(&url429, &[], None, false).unwrap_err();
    assert_eq!(err.failure_code, Some("rate_limited"));
    assert_eq!(err.retry_after, Some(900));

    let url400 = spawn_one_shot_http(
        "400 Bad Request",
        "Content-Type: application/json\r\n",
        br#"{"error":"invalid_grant"}"#.to_vec(),
    );
    let err = request_json_http(&url400, &[], None, false).unwrap_err();
    assert_eq!(err.status, "needs_sign_in");
}

#[test]
fn structural_pools_separates_cli_and_app_and_vetoes_malformed_flags() {
    let groups = vec![json!({
        "displayName": "Claude Models",
        "modelIds": ["claude-opus-4-6"],
        "buckets": [
            {"bucketId": "b-weekly", "window": "weekly", "remainingFraction": 0.6, "resetTime": "2026-12-01T00:00:00Z"},
            {"bucketId": "b-5h", "window": "5h", "remainingFraction": 0.9, "resetTime": "2026-11-26T23:00:00Z"}
        ]
    })];
    let mut app_windows = normalize_antigravity(&json!({"groups": groups}));
    let app_pools = structural_pools(&groups, &mut app_windows, "app");
    assert_eq!(app_pools.len(), 1);
    assert_eq!(app_pools[0]["complete"], true);
    assert_eq!(app_pools[0]["eligibility"], "reported-quota");
    assert_eq!(
        app_pools[0]["id"],
        format!("bucket-group:{}", sha256_hex(br#"["b-5h","b-weekly"]"#))
    );

    let mut cli_windows = normalize_antigravity(&json!({"groups": groups}));
    let cli_pools = structural_pools(&groups, &mut cli_windows, "cli");
    assert_eq!(
        cli_pools[0]["id"],
        format!(
            "bucket-group:{}",
            sha256_hex(br#"["cli","b-5h","b-weekly"]"#)
        )
    );
    antigravity_service_label(&mut cli_windows, "cli");
    assert_eq!(cli_windows[0]["key"], "cli-b-weekly");
    assert!(
        cli_windows[0]["label"]
            .as_str()
            .unwrap()
            .ends_with("In T3 (Antigravity CLI)")
    );

    let bad_groups = vec![json!({
        "displayName": "Bad",
        "buckets": [{"bucketId": "b-1", "window": "5h", "remainingFraction": 0.5, "resetTime": "2026-11-26T23:00:00Z", "disabled": "false"}]
    })];
    let mut bad_windows = normalize_antigravity(&json!({"groups": bad_groups}));
    let bad_pools = structural_pools(&bad_groups, &mut bad_windows, "app");
    assert_eq!(bad_pools[0]["complete"], false);
    assert_eq!(bad_pools[0]["eligibility"], "unverified");
}

#[test]
fn gemini_derivation_argon_exclusion_and_credits_match_python() {
    let summary_with_argon = vec![
        json!({"key":"argon-5h","label":"Gemini 4 Argon · 5-hour","resetAt":"2026-11-26T23:00:00Z","windowMinutes":300}),
        json!({"key":"claude-weekly","label":"Claude · Weekly","resetAt":"2026-12-03T00:00:00Z","windowMinutes":10080}),
    ];
    assert!(!antigravity_summary_has_gemini(&summary_with_argon));

    let per_model = json!({
        "buckets": [
            {"modelId": "gemini-4-argon", "remainingFraction": 0.0, "resetTime": "2026-11-26T23:00:05Z"},
            {"modelId": "gemini-4-neon", "remainingFraction": 0.7, "resetTime": "2026-11-26T23:00:04Z"},
            {"modelId": "gemini-4-hydrogen", "remainingFraction": 0.5, "resetTime": "2026-11-26T23:00:09Z"},
            {"modelId": "gemini-3-pro", "resetTime": "2026-12-03T00:00:00Z"}
        ]
    });
    let derived = normalize_antigravity_gemini(Some(&per_model), &summary_with_argon);
    assert_eq!(derived.len(), 2);
    assert_eq!(derived[0]["key"], "gemini-5h");
    assert_eq!(derived[0]["remainingPercent"], 50.0);
    assert_eq!(derived[0]["usedPercent"], 50.0);
    assert_eq!(
        derived[0]["modelIds"],
        json!(["gemini-4-hydrogen", "gemini-4-neon"])
    );
    assert_eq!(derived[1]["key"], "gemini-weekly");
    assert_eq!(derived[1]["remainingPercent"], 0.0);
    assert_eq!(derived[1]["usedPercent"], 100.0);

    let load = json!({
        "planInfo": {"planType": "Google AI Ultra"},
        "paidTier": {"id": "g1-ultra-tier", "name": "Google AI Ultra", "availableCredits": [{"creditAmount": "25000"}]}
    });
    let (plan, reported) = antigravity_reported_plan(&load);
    assert_eq!(plan.as_deref(), Some("Google AI Ultra"));
    assert_eq!(reported.unwrap()["paidTier"]["id"], "g1-ultra-tier");
    let credits = normalize_antigravity_credits(&load);
    assert_eq!(credits.len(), 1);
    assert_eq!(credits[0]["key"], "google-ai-credits");
    assert_eq!(credits[0]["remaining"], 25000.0);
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
    let windows = normalize_antigravity(&payload);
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

struct MockReq {
    responses: Mutex<HashMap<String, Result<Value, QuotaTransportError>>>,
    calls: Mutex<Vec<String>>,
}

impl JsonRequester for MockReq {
    fn request_json(
        &self,
        url: &str,
        _headers: &[(&str, &str)],
        _body: Option<&Value>,
        _form: bool,
    ) -> Result<Value, QuotaTransportError> {
        self.calls.lock().unwrap().push(url.to_string());
        self.responses
            .lock()
            .unwrap()
            .remove(url)
            .unwrap_or_else(|| Err(QuotaTransportError::new("error", "unexpected url")))
    }
}

#[test]
fn antigravity_services_cli_429_stops_immediately_while_app_429_keeps_cli() {
    let mut map = HashMap::new();
    map.insert(
        "https://daily-cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary".into(),
        Err(QuotaTransportError::rate_limited(900)),
    );
    let req = MockReq {
        responses: Mutex::new(map),
        calls: Mutex::new(Vec::new()),
    };
    let err = antigravity_services(&req, &[], "proj-1", || 0.0, true).unwrap_err();
    assert_eq!(err.failure_code, Some("rate_limited"));
    assert_eq!(req.calls.lock().unwrap().len(), 1);

    let mut map2 = HashMap::new();
    map2.insert(
        "https://daily-cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary".into(),
        Ok(json!({
            "groups": [{
                "displayName": "Gemini Models",
                "buckets": [{"bucketId": "g-5h", "window": "5h", "remainingFraction": 0.8, "resetTime": "2026-11-26T23:00:00Z"}]
            }]
        })),
    );
    map2.insert(
        "https://cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary".into(),
        Err(QuotaTransportError::rate_limited(1200)),
    );
    let req2 = MockReq {
        responses: Mutex::new(map2),
        calls: Mutex::new(Vec::new()),
    };
    let services = antigravity_services(&req2, &[], "proj-1", || 0.0, true).unwrap();
    assert_eq!(services.len(), 2);
    assert_eq!(services[0].status, "ok");
    assert_eq!(services[1].status, "rate_limited");
    assert_eq!(services[1].retry_after, Some(1200));
    assert_eq!(services[1].windows[0]["status"], "unavailable");

    let mut map3 = HashMap::new();
    map3.insert(
        "https://cloudcode-pa.googleapis.com/v1internal:loadCodeAssist".into(),
        Err(QuotaTransportError::new("error", "temp")),
    );
    map3.insert(
        "https://daily-cloudcode-pa.googleapis.com/v1internal:loadCodeAssist".into(),
        Ok(json!({"cloudaicompanionProject": "proj-cli"})),
    );
    let req3 = MockReq {
        responses: Mutex::new(map3),
        calls: Mutex::new(Vec::new()),
    };
    let loaded = antigravity_load(&req3, &[]).unwrap();
    assert_eq!(loaded["cloudaicompanionProject"], "proj-cli");
}

struct StubDeps {
    now_ms: i64,
    email: String,
    subject: String,
}

impl QuotaDeps for StubDeps {
    fn userinfo(&self, _access: &str) -> Result<Value, QuotaTransportError> {
        Ok(json!({"email": self.email, "id": self.subject, "verified_email": true}))
    }
    fn refresh(&self, _refresh_token: &str) -> Result<Value, QuotaTransportError> {
        Ok(json!({"access_token": "refreshed-acc", "expires_in": 3600}))
    }
    fn quota(&self, _access: &str, email: &str) -> Result<Value, QuotaTransportError> {
        Ok(json!({
            "email": email,
            "plan": "Google AI Pro",
            "windows": [{
                "key": "gemini-5h",
                "label": "Gemini · 5-hour",
                "usedPercent": 20.0,
                "remainingPercent": 80.0,
                "resetAt": "2026-11-26T23:00:00Z",
                "windowMinutes": 300,
                "kind": "rate_limit",
                "status": "ignored-non-unavailable"
            }],
            "pools": [],
            "reportedPlan": {"planType": "Google AI Pro"}
        }))
    }
    fn now_ms(&self) -> i64 {
        self.now_ms
    }
}

#[test]
fn collect_snapshot_and_worker_bytes_bind_identity_and_strip_unknown_window_status() {
    let raw = sample_cred("acc-1", "ref-1", "2026-11-26T23:00:00Z");
    let cred = PrivateCredential::new(raw.clone()).unwrap();
    let rev = sha256_hex(&raw);
    let id_key = sha256_hex(br#"["antigravity","alice@example.com","10001"]"#);
    let deps = StubDeps {
        now_ms: 1_795_728_000_000,
        email: "alice@example.com".into(),
        subject: "10001".into(),
    };
    let profile = SavedProfile {
        id: "work".into(),
        email: "alice@example.com".into(),
        identity_key: id_key.clone(),
        credential_revision: rev.clone(),
        plan: None,
        credential: cred,
    };
    let snap = collect_snapshot(&profile, &deps);
    assert_eq!(snap["status"], "fresh");
    assert_eq!(snap["identityVerified"], true);
    assert_eq!(snap["identityValidation"], "verified");
    assert!(snap["windows"][0].get("status").is_none());

    let id_req = json!({"operation": "identity", "credentialBase64": STANDARD.encode(&raw)});
    let out = handle_worker_bytes(&serde_json::to_vec(&id_req).unwrap(), &deps).unwrap();
    let parsed: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(parsed["email"], "alice@example.com");
    assert_eq!(parsed["identityKey"], id_key);
    assert_eq!(parsed["credentialRevision"], rev);
}

#[test]
fn cli_antigravity_signin_runs_natively_without_node_or_ts() {
    let dir = tempfile::tempdir().unwrap();
    assert!(
        aac_http::antigravity_host::Host::from_root(dir.path()).is_some(),
        "Host::from_root must succeed natively without scripts/antigravity/"
    );
    let code = aac_http::cli::antigravity::run(&["signin".into(), "Bad Name".into()], dir.path());
    assert_eq!(code, 1);
}

#[cfg(target_os = "linux")]
mod agy_usage_cli_red_green {
    use super::*;
    use aac_http::antigravity_worker::CollectorDeps;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    fn fixture_root() -> Value {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../aac-agent/tests/fixtures/agy-usage.json");
        let raw = std::fs::read_to_string(path).unwrap();
        serde_json::from_str(&raw).unwrap()
    }

    fn write_fake_agy(home: &Path, script: &str, mode: u32) -> PathBuf {
        let bin_dir = home.join(".local").join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        std::fs::set_permissions(&bin_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let agy = bin_dir.join("agy");
        std::fs::write(&agy, script).unwrap();
        std::fs::set_permissions(&agy, std::fs::Permissions::from_mode(mode)).unwrap();
        agy
    }

    fn write_fixture_agy(home: &Path, case_name: &str, check_env: bool) -> PathBuf {
        let fixtures = fixture_root();
        let case = &fixtures[case_name];
        let exit_code = case["exitCode"].as_i64().unwrap();
        let stdout_text = match &case["stdout"] {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        let stderr_text = case["stderr"].as_str().unwrap_or("");
        let out_file = home.join(format!("fixture-{case_name}.out"));
        let err_file = home.join(format!("fixture-{case_name}.err"));
        std::fs::write(&out_file, stdout_text).unwrap();
        std::fs::write(&err_file, stderr_text).unwrap();
        let env_check = if check_env {
            format!(
                "if [ \"$#\" -ne 2 ] || [ \"$1\" != \"usage\" ] || [ \"$2\" != \"--json\" ]; then echo 'bad args' >&2; exit 99; fi\n\
                 if [ \"$HOME\" = \"{outer}\" ]; then echo 'unisolated home' >&2; exit 98; fi\n\
                 case \"$HOME\" in\n\
                   /tmp/aac-agy-usage-*) echo 'staged directly in /tmp' >&2; exit 93 ;;\n\
                 esac\n\
                 case \"${{DBUS_SESSION_BUS_ADDRESS:-}}\" in\n\
                   \"unix:path=$HOME/\"*) ;;\n\
                   *) echo 'bad dbus addr' >&2; exit 97 ;;\n\
                 esac\n\
                 bus_path=\"${{DBUS_SESSION_BUS_ADDRESS#unix:path=}}\"\n\
                 if [ -e \"$bus_path\" ]; then echo 'bus path exists' >&2; exit 97; fi\n\
                 case \"${{XDG_RUNTIME_DIR:-}}\" in\n\
                   \"$HOME/\"*) ;;\n\
                   *) echo 'bad runtime dir' >&2; exit 96 ;;\n\
                 esac\n\
                 if [ ! -d \"$XDG_RUNTIME_DIR\" ]; then echo 'missing runtime dir' >&2; exit 96; fi\n\
                 if [ -n \"${{GEMINI_API_KEY:-}}\" ]; then echo 'leaked env' >&2; exit 97; fi\n\
                 tok=\"$HOME/.gemini/antigravity-cli/antigravity-oauth-token\"\n\
                 if [ ! -f \"$tok\" ]; then echo 'missing token' >&2; exit 96; fi\n\
                 if grep -q 'fixture-real-refresh-secret' \"$tok\"; then echo 'leaked refresh' >&2; exit 95; fi\n\
                 if ! grep -q 'fixture-access-token' \"$tok\"; then echo 'missing access' >&2; exit 94; fi\n\
                 printf '%s' \"$HOME\" > \"{outer}/last-staged-home.txt\"\n",
                outer = home.display()
            )
        } else {
            String::new()
        };
        let script = format!(
            "#!/bin/sh\n{env_check}cat \"{out}\"\ncat \"{err}\" >&2\nexit {exit_code}\n",
            out = out_file.display(),
            err = err_file.display(),
        );
        write_fake_agy(home, &script, 0o700)
    }

    fn fixture_profile() -> SavedProfile {
        let raw = sample_cred(
            "fixture-access-token",
            "fixture-real-refresh-secret",
            "2099-01-01T00:00:00Z",
        );
        let rev = sha256_hex(&raw);
        let id_key = sha256_hex(br#"["antigravity","alice@example.com","10001"]"#);
        SavedProfile {
            id: "work".into(),
            email: "alice@example.com".into(),
            identity_key: id_key,
            credential_revision: rev,
            plan: None,
            credential: PrivateCredential::new(raw).unwrap(),
        }
    }

    fn userinfo_ok() -> Value {
        json!({"email": "alice@example.com", "id": "10001", "verified_email": true})
    }

    fn load_pro() -> Value {
        json!({
            "cloudaicompanionProject": "fixture-project",
            "planInfo": {"planType": "Google AI Pro"},
            "paidTier": {
                "id": "g1-pro-tier",
                "name": "Google AI Pro",
                "availableCredits": [{"creditAmount": "500"}]
            }
        })
    }

    fn load_no_quota() -> Value {
        json!({
            "cloudaicompanionProject": "fixture-project",
            "planInfo": {"planType": "Gemini Enterprise Business"},
            "currentTier": {"id": "enterprise-business", "name": "Gemini Enterprise Business"}
        })
    }

    fn http_cli_summary() -> Value {
        json!({
            "groups": [{
                "displayName": "Gemini Models",
                "buckets": [{
                    "bucketId": "gemini-weekly",
                    "window": "weekly",
                    "remainingFraction": 0.42,
                    "resetTime": "2026-12-10T00:00:00Z"
                }]
            }]
        })
    }

    fn http_app_summary() -> Value {
        json!({
            "groups": [{
                "displayName": "Gemini Models",
                "buckets": [{
                    "bucketId": "gemini-weekly",
                    "window": "weekly",
                    "remainingFraction": 0.99,
                    "resetTime": "2026-12-10T00:00:00Z"
                }]
            }]
        })
    }

    #[test]
    fn agy_usage_ok_reads_cli_windows_and_plan_facts_without_cli_http() {
        let dir = tempfile::tempdir().unwrap();
        write_fixture_agy(dir.path(), "ok", true);

        let mut map = HashMap::new();
        map.insert(
            "https://www.googleapis.com/oauth2/v2/userinfo".into(),
            Ok(userinfo_ok()),
        );
        map.insert(
            "https://cloudcode-pa.googleapis.com/v1internal:loadCodeAssist".into(),
            Ok(load_pro()),
        );
        map.insert(
            "https://cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary".into(),
            Ok(http_app_summary()),
        );
        let req = MockReq {
            responses: Mutex::new(map),
            calls: Mutex::new(Vec::new()),
        };
        let deps = CollectorDeps::new(dir.path(), req, || 1_795_728_000_000);
        let snap = collect_snapshot(&fixture_profile(), &deps);

        assert_eq!(snap["status"], "fresh");
        assert_eq!(snap["quotaMethod"], "agy-usage");
        assert_eq!(snap["plan"], "Google AI Pro");
        assert_eq!(snap["reportedPlan"]["planType"], "Google AI Pro");
        let windows = snap["windows"].as_array().unwrap();
        let by_key: HashMap<&str, &Value> = windows
            .iter()
            .filter_map(|w| w["key"].as_str().map(|k| (k, w)))
            .collect();
        assert_eq!(by_key["cli-gemini-weekly"]["remainingPercent"], 91.52);
        assert_eq!(by_key["cli-gemini-weekly"]["usedPercent"], 8.48);
        assert_eq!(by_key["cli-gemini-weekly"]["windowMinutes"], 10080.0);
        assert_eq!(
            by_key["cli-gemini-weekly"]["resetAt"],
            "2026-12-09T23:00:00Z"
        );
        assert_eq!(
            by_key["cli-gemini-weekly"]["label"],
            "Gemini Models · Weekly · In T3 (Antigravity CLI)"
        );
        assert_eq!(by_key["cli-gemini-5h"]["remainingPercent"], 70.32);
        assert_eq!(by_key["cli-3p-weekly"]["remainingPercent"], 85.0);
        assert_eq!(by_key["cli-3p-5h"]["remainingPercent"], 60.0);
        assert_eq!(by_key["gemini-weekly"]["remainingPercent"], 99.0);
        assert_eq!(by_key["google-ai-credits"]["remaining"], 500.0);
        assert!(!snap["pools"].as_array().unwrap().is_empty());
        let staged_path = std::fs::read_to_string(dir.path().join("last-staged-home.txt")).unwrap();
        assert!(!Path::new(&staged_path).exists());
        assert!(!dir.path().join(".gemini").exists());

        let mut map_no_load = HashMap::new();
        map_no_load.insert(
            "https://www.googleapis.com/oauth2/v2/userinfo".into(),
            Ok(userinfo_ok()),
        );
        let req_no_load = MockReq {
            responses: Mutex::new(map_no_load),
            calls: Mutex::new(Vec::new()),
        };
        let deps_no_load = CollectorDeps::new(dir.path(), req_no_load, || 1_795_728_000_000);
        let snap_no_load = collect_snapshot(&fixture_profile(), &deps_no_load);
        assert_eq!(snap_no_load["status"], "fresh");
        assert_eq!(snap_no_load["quotaMethod"], "agy-usage");
        assert!(snap_no_load["plan"].is_null());
        assert!(snap_no_load.get("reportedPlan").is_none());
        assert_eq!(snap_no_load["windows"].as_array().unwrap().len(), 8);

        let dir_partial = tempfile::tempdir().unwrap();
        write_fixture_agy(dir_partial.path(), "ok_missing_fields", false);
        let mut map_partial = HashMap::new();
        map_partial.insert(
            "https://www.googleapis.com/oauth2/v2/userinfo".into(),
            Ok(userinfo_ok()),
        );
        let req_partial = MockReq {
            responses: Mutex::new(map_partial),
            calls: Mutex::new(Vec::new()),
        };
        let deps_partial =
            CollectorDeps::new(dir_partial.path(), req_partial, || 1_795_728_000_000);
        let snap_partial = collect_snapshot(&fixture_profile(), &deps_partial);
        assert_eq!(snap_partial["status"], "fresh");
        assert_eq!(snap_partial["quotaMethod"], "agy-usage");
        let pw = snap_partial["windows"].as_array().unwrap();
        assert_eq!(pw[0]["key"], "cli-gemini-weekly");
        assert_eq!(pw[0]["remainingPercent"], 50.0);
        assert!(pw[0]["resetAt"].is_null());
        assert_eq!(pw[1]["key"], "cli-gemini-5h");
        assert_eq!(pw[1]["remainingPercent"], 0.0);
        assert_eq!(pw[1]["usedPercent"], 100.0);
        assert_eq!(pw[1]["resetAt"], "2026-12-03T04:00:00Z");
    }

    #[test]
    fn agy_usage_not_signed_in_falls_back_or_fails_honestly() {
        let dir = tempfile::tempdir().unwrap();
        write_fixture_agy(dir.path(), "not_signed_in", false);

        let mut map_fail = HashMap::new();
        map_fail.insert(
            "https://www.googleapis.com/oauth2/v2/userinfo".into(),
            Ok(userinfo_ok()),
        );
        map_fail.insert(
            "https://cloudcode-pa.googleapis.com/v1internal:loadCodeAssist".into(),
            Err(QuotaTransportError::new("needs_sign_in", "Sign in again.")),
        );
        let req_fail = MockReq {
            responses: Mutex::new(map_fail),
            calls: Mutex::new(Vec::new()),
        };
        let deps_fail = CollectorDeps::new(dir.path(), req_fail, || 1_795_728_000_000);
        let snap_fail = collect_snapshot(&fixture_profile(), &deps_fail);
        assert_ne!(snap_fail["status"], "fresh");
        assert!(snap_fail["windows"].as_array().unwrap().is_empty());

        let mut map_ok = HashMap::new();
        map_ok.insert(
            "https://www.googleapis.com/oauth2/v2/userinfo".into(),
            Ok(userinfo_ok()),
        );
        map_ok.insert(
            "https://cloudcode-pa.googleapis.com/v1internal:loadCodeAssist".into(),
            Ok(load_pro()),
        );
        map_ok.insert(
            "https://daily-cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary".into(),
            Ok(http_cli_summary()),
        );
        map_ok.insert(
            "https://cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary".into(),
            Ok(http_app_summary()),
        );
        let req_ok = MockReq {
            responses: Mutex::new(map_ok),
            calls: Mutex::new(Vec::new()),
        };
        let deps_ok = CollectorDeps::new(dir.path(), req_ok, || 1_795_728_000_000);
        let snap_ok = collect_snapshot(&fixture_profile(), &deps_ok);
        assert_eq!(snap_ok["status"], "fresh");
        assert_eq!(snap_ok["quotaMethod"], "http-fallback");
        assert_eq!(snap_ok["windows"][0]["remainingPercent"], 42.0);
    }

    #[test]
    fn agy_usage_unavailable_falls_back_to_http_or_fails_honestly() {
        let dir = tempfile::tempdir().unwrap();
        write_fixture_agy(dir.path(), "unavailable", false);

        let mut map_ok = HashMap::new();
        map_ok.insert(
            "https://www.googleapis.com/oauth2/v2/userinfo".into(),
            Ok(userinfo_ok()),
        );
        map_ok.insert(
            "https://cloudcode-pa.googleapis.com/v1internal:loadCodeAssist".into(),
            Ok(load_pro()),
        );
        map_ok.insert(
            "https://daily-cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary".into(),
            Ok(http_cli_summary()),
        );
        map_ok.insert(
            "https://cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary".into(),
            Ok(http_app_summary()),
        );
        let req_ok = MockReq {
            responses: Mutex::new(map_ok),
            calls: Mutex::new(Vec::new()),
        };
        let deps_ok = CollectorDeps::new(dir.path(), req_ok, || 1_795_728_000_000);
        let snap_ok = collect_snapshot(&fixture_profile(), &deps_ok);
        assert_eq!(snap_ok["status"], "fresh");
        assert_eq!(snap_ok["quotaMethod"], "http-fallback");

        let mut map_down = HashMap::new();
        map_down.insert(
            "https://www.googleapis.com/oauth2/v2/userinfo".into(),
            Ok(userinfo_ok()),
        );
        map_down.insert(
            "https://cloudcode-pa.googleapis.com/v1internal:loadCodeAssist".into(),
            Err(QuotaTransportError::new("unavailable", "down")),
        );
        map_down.insert(
            "https://daily-cloudcode-pa.googleapis.com/v1internal:loadCodeAssist".into(),
            Err(QuotaTransportError::new("unavailable", "down")),
        );
        let req_down = MockReq {
            responses: Mutex::new(map_down),
            calls: Mutex::new(Vec::new()),
        };
        let deps_down = CollectorDeps::new(dir.path(), req_down, || 1_795_728_000_000);
        let snap_down = collect_snapshot(&fixture_profile(), &deps_down);
        assert_eq!(snap_down["status"], "unavailable");
        assert!(snap_down["windows"].as_array().unwrap().is_empty());
    }

    #[test]
    fn agy_usage_no_quota_plan_returns_empty_windows_without_inventing() {
        for case_name in ["no_quota_plan_empty", "no_quota_plan_api_key"] {
            let dir = tempfile::tempdir().unwrap();
            write_fixture_agy(dir.path(), case_name, false);

            let mut map = HashMap::new();
            map.insert(
                "https://www.googleapis.com/oauth2/v2/userinfo".into(),
                Ok(userinfo_ok()),
            );
            map.insert(
                "https://cloudcode-pa.googleapis.com/v1internal:loadCodeAssist".into(),
                Ok(load_no_quota()),
            );
            let req = MockReq {
                responses: Mutex::new(map),
                calls: Mutex::new(Vec::new()),
            };
            let deps = CollectorDeps::new(dir.path(), req, || 1_795_728_000_000);
            let snap = collect_snapshot(&fixture_profile(), &deps);
            assert_eq!(snap["status"], "fresh", "{case_name}");
            assert_eq!(snap["quotaMethod"], "agy-usage", "{case_name}");
            assert_eq!(snap["plan"], "Gemini Enterprise Business", "{case_name}");
            assert!(
                snap["windows"].as_array().unwrap().is_empty(),
                "{case_name}"
            );
        }
    }

    #[test]
    fn agy_usage_old_agy_without_subcommand_falls_back_to_http() {
        let dir = tempfile::tempdir().unwrap();
        write_fixture_agy(dir.path(), "old_agy", false);

        let mut map = HashMap::new();
        map.insert(
            "https://www.googleapis.com/oauth2/v2/userinfo".into(),
            Ok(userinfo_ok()),
        );
        map.insert(
            "https://cloudcode-pa.googleapis.com/v1internal:loadCodeAssist".into(),
            Ok(load_pro()),
        );
        map.insert(
            "https://daily-cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary".into(),
            Ok(http_cli_summary()),
        );
        map.insert(
            "https://cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary".into(),
            Ok(http_app_summary()),
        );
        let req = MockReq {
            responses: Mutex::new(map),
            calls: Mutex::new(Vec::new()),
        };
        let deps = CollectorDeps::new(dir.path(), req, || 1_795_728_000_000);
        let snap = collect_snapshot(&fixture_profile(), &deps);
        assert_eq!(snap["status"], "fresh");
        assert_eq!(snap["quotaMethod"], "http-fallback");
        assert_eq!(snap["windows"][0]["key"], "cli-gemini-weekly");
        assert_eq!(snap["windows"][0]["remainingPercent"], 42.0);
    }

    #[test]
    fn agy_usage_without_gemini_bucket_falls_back_to_http_per_model_read() {
        let dir = tempfile::tempdir().unwrap();
        write_fixture_agy(dir.path(), "ok_no_gemini", true);

        let cli_summary_third_party_only = json!({
            "groups": [{
                "displayName": "Third-Party Models",
                "buckets": [{
                    "bucketId": "3p-weekly",
                    "window": "weekly",
                    "remainingFraction": 0.85,
                    "resetTime": "2026-12-09T23:00:00Z"
                }]
            }]
        });
        let cli_per_model = json!({"buckets": [
            {"modelId": "gemini-3.8-flash", "remainingFraction": 0.4, "resetTime": "2026-12-09T23:00:00Z"}
        ]});
        let mut map = HashMap::new();
        map.insert(
            "https://www.googleapis.com/oauth2/v2/userinfo".into(),
            Ok(userinfo_ok()),
        );
        map.insert(
            "https://cloudcode-pa.googleapis.com/v1internal:loadCodeAssist".into(),
            Ok(load_pro()),
        );
        map.insert(
            "https://daily-cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary".into(),
            Ok(cli_summary_third_party_only),
        );
        map.insert(
            "https://daily-cloudcode-pa.googleapis.com/v1internal:retrieveUserQuota".into(),
            Ok(cli_per_model),
        );
        map.insert(
            "https://cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary".into(),
            Ok(http_app_summary()),
        );
        let req = MockReq {
            responses: Mutex::new(map),
            calls: Mutex::new(Vec::new()),
        };
        let deps = CollectorDeps::new(dir.path(), req, || 1_795_728_000_000);
        let snap = collect_snapshot(&fixture_profile(), &deps);

        assert_eq!(snap["status"], "fresh");
        assert_eq!(snap["quotaMethod"], "http-fallback");
        let windows = snap["windows"].as_array().unwrap();
        let cli_gemini = windows
            .iter()
            .find(|w| {
                w["key"].as_str().is_some_and(|k| k.starts_with("cli-"))
                    && w["label"].as_str().is_some_and(|l| l.contains("Gemini"))
            })
            .expect("derived cli gemini window");
        assert_eq!(cli_gemini["remainingPercent"], 40.0);
        assert!(windows.iter().any(|w| w["key"] == "cli-3p-weekly"));
        let staged_path = std::fs::read_to_string(dir.path().join("last-staged-home.txt")).unwrap();
        assert!(!Path::new(&staged_path).exists());
    }

    #[test]
    fn agy_usage_malformed_json_falls_back_to_http() {
        for case_name in ["malformed_json", "wrong_command_json", "duplicate_key_json"] {
            let dir = tempfile::tempdir().unwrap();
            write_fixture_agy(dir.path(), case_name, false);

            let mut map = HashMap::new();
            map.insert(
                "https://www.googleapis.com/oauth2/v2/userinfo".into(),
                Ok(userinfo_ok()),
            );
            map.insert(
                "https://cloudcode-pa.googleapis.com/v1internal:loadCodeAssist".into(),
                Ok(load_pro()),
            );
            map.insert(
                "https://daily-cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary"
                    .into(),
                Ok(http_cli_summary()),
            );
            map.insert(
                "https://cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary".into(),
                Ok(http_app_summary()),
            );
            let req = MockReq {
                responses: Mutex::new(map),
                calls: Mutex::new(Vec::new()),
            };
            let deps = CollectorDeps::new(dir.path(), req, || 1_795_728_000_000);
            let snap = collect_snapshot(&fixture_profile(), &deps);
            assert_eq!(snap["status"], "fresh", "{case_name}");
            assert_eq!(snap["quotaMethod"], "http-fallback", "{case_name}");
            assert_eq!(snap["windows"][0]["remainingPercent"], 42.0, "{case_name}");
        }
    }

    #[test]
    fn agy_usage_oversized_output_falls_back_to_http() {
        let dir = tempfile::tempdir().unwrap();
        let big = dir.path().join("oversized.out");
        std::fs::write(&big, "x".repeat(70 * 1024)).unwrap();
        let script = format!("#!/bin/sh\ncat \"{}\"\nexit 0\n", big.display());
        write_fake_agy(dir.path(), &script, 0o700);

        let mut map = HashMap::new();
        map.insert(
            "https://www.googleapis.com/oauth2/v2/userinfo".into(),
            Ok(userinfo_ok()),
        );
        map.insert(
            "https://cloudcode-pa.googleapis.com/v1internal:loadCodeAssist".into(),
            Ok(load_pro()),
        );
        map.insert(
            "https://daily-cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary".into(),
            Ok(http_cli_summary()),
        );
        map.insert(
            "https://cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary".into(),
            Ok(http_app_summary()),
        );
        let req = MockReq {
            responses: Mutex::new(map),
            calls: Mutex::new(Vec::new()),
        };
        let deps = CollectorDeps::new(dir.path(), req, || 1_795_728_000_000);
        let snap = collect_snapshot(&fixture_profile(), &deps);
        assert_eq!(snap["status"], "fresh");
        assert_eq!(snap["quotaMethod"], "http-fallback");
        assert_eq!(snap["windows"][0]["remainingPercent"], 42.0);
    }

    #[test]
    fn agy_usage_rejects_unsafe_binary_without_executing() {
        let cases = ["symlink", "world-writable", "non-exec"];
        for kind in cases {
            let dir = tempfile::tempdir().unwrap();
            let sentinel = dir.path().join("executed.sentinel");
            let script = format!("#!/bin/sh\necho ran > \"{}\"\nexit 0\n", sentinel.display());
            match kind {
                "symlink" => {
                    let target = dir.path().join("real-agy");
                    std::fs::write(&target, &script).unwrap();
                    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o700))
                        .unwrap();
                    let bin_dir = dir.path().join(".local").join("bin");
                    std::fs::create_dir_all(&bin_dir).unwrap();
                    std::os::unix::fs::symlink(&target, bin_dir.join("agy")).unwrap();
                }
                "world-writable" => {
                    write_fake_agy(dir.path(), &script, 0o777);
                }
                "non-exec" => {
                    write_fake_agy(dir.path(), &script, 0o600);
                }
                _ => unreachable!(),
            }

            let mut map = HashMap::new();
            map.insert(
                "https://www.googleapis.com/oauth2/v2/userinfo".into(),
                Ok(userinfo_ok()),
            );
            map.insert(
                "https://cloudcode-pa.googleapis.com/v1internal:loadCodeAssist".into(),
                Ok(load_pro()),
            );
            map.insert(
                "https://daily-cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary"
                    .into(),
                Ok(http_cli_summary()),
            );
            map.insert(
                "https://cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary".into(),
                Ok(http_app_summary()),
            );
            let req = MockReq {
                responses: Mutex::new(map),
                calls: Mutex::new(Vec::new()),
            };
            let deps = CollectorDeps::new(dir.path(), req, || 1_795_728_000_000);
            let snap = collect_snapshot(&fixture_profile(), &deps);
            assert!(!sentinel.exists(), "{kind} must never be executed");
            assert_eq!(snap["status"], "fresh", "{kind}");
            assert_eq!(snap["quotaMethod"], "http-fallback", "{kind}");
        }
    }

    #[test]
    fn agy_usage_load_failure_and_missing_project_mark_app_unavailable_and_carry_retry() {
        let dir = tempfile::tempdir().unwrap();
        write_fixture_agy(dir.path(), "ok", false);
        let mut known_plan_profile = fixture_profile();
        known_plan_profile.plan = Some("Google AI Pro".into());

        let mut map_down = HashMap::new();
        map_down.insert(
            "https://www.googleapis.com/oauth2/v2/userinfo".into(),
            Ok(userinfo_ok()),
        );
        map_down.insert(
            "https://cloudcode-pa.googleapis.com/v1internal:loadCodeAssist".into(),
            Err(QuotaTransportError::new("unavailable", "down")),
        );
        map_down.insert(
            "https://daily-cloudcode-pa.googleapis.com/v1internal:loadCodeAssist".into(),
            Err(QuotaTransportError::new("unavailable", "down")),
        );
        let req_down = MockReq {
            responses: Mutex::new(map_down),
            calls: Mutex::new(Vec::new()),
        };
        let deps_down = CollectorDeps::new(dir.path(), req_down, || 1_795_728_000_000);
        let snap_down = collect_snapshot(&known_plan_profile, &deps_down);
        assert_eq!(snap_down["status"], "fresh");
        assert_eq!(snap_down["quotaMethod"], "agy-usage");
        assert_eq!(snap_down["plan"], "Google AI Pro");
        let down_windows = snap_down["windows"].as_array().unwrap();
        assert_eq!(down_windows.len(), 8);
        let down_app: Vec<&Value> = down_windows
            .iter()
            .filter(|w| {
                w["label"]
                    .as_str()
                    .is_some_and(|l| l.ends_with("In the Antigravity app"))
            })
            .collect();
        assert_eq!(down_app.len(), 4);
        for w in down_app {
            assert_eq!(w["status"], "unavailable");
            assert!(w["remainingPercent"].is_null());
        }

        let mut map_rl = HashMap::new();
        map_rl.insert(
            "https://www.googleapis.com/oauth2/v2/userinfo".into(),
            Ok(userinfo_ok()),
        );
        map_rl.insert(
            "https://cloudcode-pa.googleapis.com/v1internal:loadCodeAssist".into(),
            Err(QuotaTransportError::rate_limited(900)),
        );
        map_rl.insert(
            "https://daily-cloudcode-pa.googleapis.com/v1internal:loadCodeAssist".into(),
            Err(QuotaTransportError::new("unavailable", "fallback down")),
        );
        let req_rl = MockReq {
            responses: Mutex::new(map_rl),
            calls: Mutex::new(Vec::new()),
        };
        let deps_rl = CollectorDeps::new(dir.path(), req_rl, || 1_795_728_000_000);
        let snap_rl = collect_snapshot(&known_plan_profile, &deps_rl);
        assert_eq!(snap_rl["status"], "fresh");
        assert_eq!(snap_rl["plan"], "Google AI Pro");
        assert_eq!(snap_rl["retryAfterSeconds"], 900);
        let rl_app_count = snap_rl["windows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|w| {
                w["status"] == "unavailable"
                    && w["label"]
                        .as_str()
                        .is_some_and(|l| l.ends_with("In the Antigravity app"))
            })
            .count();
        assert_eq!(rl_app_count, 4);

        let mut map_no_project = HashMap::new();
        map_no_project.insert(
            "https://www.googleapis.com/oauth2/v2/userinfo".into(),
            Ok(userinfo_ok()),
        );
        map_no_project.insert(
            "https://cloudcode-pa.googleapis.com/v1internal:loadCodeAssist".into(),
            Ok(json!({
                "planInfo": {"planType": "Google AI Ultra"},
                "paidTier": {
                    "id": "g1-ultra-tier",
                    "name": "Google AI Ultra",
                    "availableCredits": [{"creditAmount": "250"}]
                }
            })),
        );
        let req_no_project = MockReq {
            responses: Mutex::new(map_no_project),
            calls: Mutex::new(Vec::new()),
        };
        let deps_no_project = CollectorDeps::new(dir.path(), req_no_project, || 1_795_728_000_000);
        let snap_no_project = collect_snapshot(&known_plan_profile, &deps_no_project);
        assert_eq!(snap_no_project["status"], "fresh");
        assert_eq!(snap_no_project["plan"], "Google AI Ultra");
        let np_windows = snap_no_project["windows"].as_array().unwrap();
        assert_eq!(np_windows.len(), 9);
        assert_eq!(
            np_windows
                .iter()
                .filter(|w| {
                    w["status"] == "unavailable"
                        && w["label"]
                            .as_str()
                            .is_some_and(|l| l.ends_with("In the Antigravity app"))
                })
                .count(),
            4
        );
        assert!(
            np_windows
                .iter()
                .any(|w| w["key"] == "google-ai-credits" && w["remaining"] == 250.0)
        );

        let mut map_fresh_no_tier = HashMap::new();
        map_fresh_no_tier.insert(
            "https://www.googleapis.com/oauth2/v2/userinfo".into(),
            Ok(userinfo_ok()),
        );
        map_fresh_no_tier.insert(
            "https://cloudcode-pa.googleapis.com/v1internal:loadCodeAssist".into(),
            Ok(json!({"cloudaicompanionProject": "fixture-project"})),
        );
        map_fresh_no_tier.insert(
            "https://cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary".into(),
            Ok(http_app_summary()),
        );
        let req_fresh_no_tier = MockReq {
            responses: Mutex::new(map_fresh_no_tier),
            calls: Mutex::new(Vec::new()),
        };
        let deps_fresh_no_tier =
            CollectorDeps::new(dir.path(), req_fresh_no_tier, || 1_795_728_000_000);
        let snap_fresh_no_tier = collect_snapshot(&known_plan_profile, &deps_fresh_no_tier);
        assert_eq!(snap_fresh_no_tier["status"], "fresh");
        assert!(snap_fresh_no_tier["plan"].is_null());
    }
}
