use super::{
    HASH_RE, SUBJECT_RE, SpecialEnv, StrictErr, agy_candidate, agy_identity, agy_native,
    strict_path, strict_read,
};
use crate::failover_additional::desktop::{
    Credential, ReadTracker, decode_strict_json_object, email as desktop_email, now_unix_secs,
    utc_now_iso_secs,
};
use aac_core::sha256_hex;
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeMap,
    fs,
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    time::Duration,
};

const HOMES: &str = ".t3/userdata/providers/antigravity";
const TOKEN: &str = "antigravity-acp/antigravity-oauth-token";
const PROOFS: &str = "antigravity-t3-identities.json";
const MAX_LOGINS: usize = 32;
const MAX_PROOF_BYTES: usize = 65_536;
const USERINFO: &str = "https://openidconnect.googleapis.com/v1/userinfo";
const RENEW_MS: u64 = 10_000;
const MIN_LIFETIME_MS: f64 = 60_000.0;

/// Google's answer to "which account is this access token for".
pub trait IdentityTransport: Send + Sync {
    /// The OpenID userinfo object for `access_token`, or `None` when Google gave no answer.
    fn userinfo<'a>(
        &'a self,
        access_token: &'a str,
    ) -> Pin<Box<dyn Future<Output = Option<Value>> + Send + 'a>>;
}

struct GoogleUserinfo;

impl IdentityTransport for GoogleUserinfo {
    fn userinfo<'a>(
        &'a self,
        access_token: &'a str,
    ) -> Pin<Box<dyn Future<Output = Option<Value>> + Send + 'a>> {
        Box::pin(async move {
            let client = reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(6))
                .build()
                .ok()?;
            let answer = client
                .get(USERINFO)
                .bearer_auth(access_token)
                .send()
                .await
                .ok()?;
            if !answer.status().is_success() {
                return None;
            }
            let body = answer.bytes().await.ok()?;
            if body.len() > MAX_PROOF_BYTES {
                return None;
            }
            serde_json::from_slice(&body).ok()
        })
    }
}

struct Login {
    folder: String,
    raw: Vec<u8>,
    value: Value,
}

impl Login {
    fn credential(&self) -> Option<Credential> {
        agy_native(&self.value).filter(|credential| !credential.refresh.is_empty())
    }

    fn key(&self) -> Option<String> {
        self.credential()
            .map(|credential| sha256_hex(format!("antigravity-t3:{}", credential.refresh)))
    }

    fn email(&self) -> Option<String> {
        self.value
            .get("id_token_email")
            .and_then(desktop_email)
            .map(|email| email.to_lowercase())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Proof {
    email: String,
    subject: String,
    verified_at: String,
}

fn logins(home: &Path, tracker: &mut ReadTracker) -> Vec<Login> {
    let directory = match strict_path(home, Path::new(HOMES)) {
        Ok(directory) => directory,
        Err(StrictErr::Missing) => return Vec::new(),
        Err(StrictErr::Failed) => {
            tracker.record_failure();
            return Vec::new();
        }
    };
    let Ok(entries) = fs::read_dir(&directory) else {
        tracker.record_failure();
        return Vec::new();
    };
    let mut folders = Vec::new();
    for entry in entries {
        let Ok(entry) = entry else {
            tracker.record_failure();
            return Vec::new();
        };
        if let Some(name) = entry.file_name().to_str()
            && HASH_RE.is_match(name)
        {
            folders.push(name.to_owned());
        }
    }
    folders.sort();
    if folders.len() > MAX_LOGINS {
        tracker.record_failure();
        folders.truncate(MAX_LOGINS);
    }
    let mut found = Vec::new();
    for folder in folders {
        let relative = Path::new(HOMES).join(&folder).join(TOKEN);
        match strict_read(home, &relative, 16_384) {
            Ok(raw) => match decode_strict_json_object(&raw) {
                Some(value) => found.push(Login { folder, raw, value }),
                None => tracker.record_failure(),
            },
            Err(StrictErr::Missing) => {}
            Err(StrictErr::Failed) => tracker.record_failure(),
        }
    }
    found
}

fn agy_token(value: &Value) -> Option<String> {
    let token = value.get("token")?.as_object()?;
    let field = |name: &str| token.get(name).and_then(Value::as_str);
    let text = json!({
        "auth_method": "consumer",
        "token": {
            "access_token": field("access_token")?,
            "refresh_token": field("refresh_token")?,
            "token_type": field("token_type")?,
            "expiry": field("expiry")?,
        }
    })
    .to_string();
    aac_files::antigravity_store::parse_credential(text.as_bytes()).ok()?;
    Some(text)
}

fn proofs_file() -> PathBuf {
    Path::new(".cache").join("ai-account-center").join(PROOFS)
}

fn read_proofs(home: &Path) -> Result<BTreeMap<String, Proof>, ()> {
    let raw = match strict_read(home, &proofs_file(), MAX_PROOF_BYTES) {
        Ok(raw) => raw,
        Err(StrictErr::Missing) => return Ok(BTreeMap::new()),
        Err(StrictErr::Failed) => return Err(()),
    };
    let Some(value) = decode_strict_json_object(&raw) else {
        return Ok(BTreeMap::new());
    };
    let rows = match (value.get("version"), value.get("proofs")) {
        (Some(version), Some(Value::Object(rows))) if version == 1 => rows,
        _ => return Ok(BTreeMap::new()),
    };
    Ok(rows
        .iter()
        .take(MAX_LOGINS)
        .filter(|(key, _)| HASH_RE.is_match(key))
        .filter_map(|(key, row)| {
            let email = row.get("email").and_then(desktop_email)?.to_lowercase();
            let subject = row
                .get("subject")
                .and_then(Value::as_str)
                .filter(|subject| SUBJECT_RE.is_match(subject))?
                .to_owned();
            let verified_at = row.get("verifiedAt").and_then(Value::as_str)?.to_owned();
            Some((
                key.clone(),
                Proof {
                    email,
                    subject,
                    verified_at,
                },
            ))
        })
        .collect())
}

fn write_proofs(home: &Path, proofs: &BTreeMap<String, Proof>) {
    let Ok(directory) = crate::agy_usage::private_cache_dir(home) else {
        return;
    };
    let rows: Map<String, Value> = proofs
        .iter()
        .map(|(key, proof)| {
            (
                key.clone(),
                json!({
                    "email": proof.email,
                    "subject": proof.subject,
                    "verifiedAt": proof.verified_at,
                }),
            )
        })
        .collect();
    let body = json!({"version": 1, "proofs": rows}).to_string();
    let _ = aac_files::share::write_atomically(&directory, PROOFS, &body, 0o600);
}

fn proven(answer: &Value, file_email: Option<&str>, verified_at: String) -> Option<Proof> {
    let subject = answer
        .get("sub")
        .and_then(Value::as_str)
        .filter(|subject| SUBJECT_RE.is_match(subject))?;
    let email = answer.get("email").and_then(desktop_email)?.to_lowercase();
    if answer.get("email_verified") != Some(&Value::Bool(true))
        || file_email.is_some_and(|named| named != email)
    {
        return None;
    }
    Some(Proof {
        email,
        subject: subject.to_owned(),
        verified_at,
    })
}

fn live_access(token: &[u8], now_ms: f64) -> Option<String> {
    let credential = agy_native(&decode_strict_json_object(token)?)?;
    credential
        .expires
        .is_some_and(|expires| expires > now_ms + MIN_LIFETIME_MS)
        .then_some(credential.access)
}

async fn current_access(home: &Path, login: &Login, env: &SpecialEnv<'_>) -> Option<String> {
    let now_ms = now_unix_secs(env.now_secs) * 1000.0;
    if let Some(access) = live_access(&login.raw, now_ms) {
        return Some(access);
    }
    let binary = crate::agy_usage::agy_binary(home, env.agy_binary.as_deref())?;
    let token = agy_token(&login.value)?;
    let home = home.to_path_buf();
    let renewed = tokio::task::spawn_blocking(move || {
        crate::agy_usage::refreshed_token(&binary, &home, token.as_bytes(), RENEW_MS)
    })
    .await
    .ok()??;
    live_access(&renewed, now_ms)
}

pub(super) async fn prove(home: &Path, env: &SpecialEnv<'_>) {
    let mut tracker = ReadTracker::default();
    let found = logins(home, &mut tracker);
    let Ok(mut proofs) = read_proofs(home) else {
        return;
    };
    let before = proofs.clone();
    let google = GoogleUserinfo;
    let transport: &dyn IdentityTransport = env.identity.unwrap_or(&google);
    for login in &found {
        let Some(key) = login.key() else {
            continue;
        };
        if proofs.contains_key(&key) {
            continue;
        }
        let Some(access) = current_access(home, login, env).await else {
            continue;
        };
        let Some(answer) = transport.userinfo(&access).await else {
            continue;
        };
        if let Some(proof) = proven(
            &answer,
            login.email().as_deref(),
            utc_now_iso_secs(env.now_secs),
        ) {
            proofs.insert(key, proof);
        }
    }
    if tracker.total_failures() == 0 {
        let live: Vec<String> = found.iter().filter_map(Login::key).collect();
        proofs.retain(|key, _| live.contains(key));
    }
    if proofs != before {
        write_proofs(home, &proofs);
    }
}

pub(super) fn candidates(home: &Path, tracker: &mut ReadTracker) -> Vec<Value> {
    let found = logins(home, tracker);
    if found.is_empty() {
        return Vec::new();
    }
    let Ok(proofs) = read_proofs(home) else {
        tracker.record_failure();
        return Vec::new();
    };
    let mut out = Vec::new();
    for login in found {
        let (Some(mut credential), Some(key)) = (login.credential(), login.key()) else {
            continue;
        };
        let (Some(token), Some(proof)) = (agy_token(&login.value), proofs.get(&key)) else {
            tracker.record_failure();
            continue;
        };
        if login.email().is_some_and(|named| named != proof.email) {
            tracker.record_failure();
            continue;
        }
        let Some(identity) = agy_identity(Some(&json!(proof.email)), Some(&json!(proof.subject)))
        else {
            tracker.record_failure();
            continue;
        };
        credential.email = Some(identity.0.clone());
        let mut candidate = agy_candidate(
            &format!("t3:{}", login.folder),
            vec!["t3".to_owned()],
            identity,
            sha256_hex(&login.raw),
            credential,
            None,
        );
        candidate["_agyToken"] = json!(token);
        out.push(candidate);
    }
    out
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::failover_additional::InventoryResult;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::Mutex;

    const NOW: f64 = 1_796_000_000.0;
    const LATER: &str = "2026-12-30T00:00:00.123456789Z";
    const EARLIER: &str = "2026-01-01T00:00:00Z";
    const FOLDER: &str = "7a892446acca817197bb724e938bc6dac3eed2cacf7be9203eac290f1034d119";

    struct Google {
        answers: Vec<(&'static str, Value)>,
        asked: Mutex<Vec<String>>,
    }

    impl Google {
        fn new(answers: Vec<(&'static str, Value)>) -> Self {
            Self {
                answers,
                asked: Mutex::default(),
            }
        }

        fn asked(&self) -> Vec<String> {
            self.asked.lock().unwrap_or_else(|e| e.into_inner()).clone()
        }
    }

    impl IdentityTransport for Google {
        fn userinfo<'a>(
            &'a self,
            access_token: &'a str,
        ) -> Pin<Box<dyn Future<Output = Option<Value>> + Send + 'a>> {
            self.asked
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(access_token.to_owned());
            let answer = self
                .answers
                .iter()
                .find(|(access, _)| *access == access_token)
                .map(|(_, answer)| answer.clone());
            Box::pin(async move { answer })
        }
    }

    fn person(sub: &str, email: &str, verified: bool) -> Value {
        json!({"sub": sub, "email": email, "email_verified": verified})
    }

    fn fixture_home() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("fixture home");
        let home = dir.path().canonicalize().expect("canonical home");
        fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).expect("private home");
        (dir, home)
    }

    fn sign_in(home: &Path, access: &str, refresh: &str, expiry: &str) -> PathBuf {
        let folder = home.join(HOMES).join(FOLDER).join("antigravity-acp");
        fs::create_dir_all(&folder).expect("T3 instance home");
        let file = folder.join("antigravity-oauth-token");
        let body = json!({
            "auth_method": "consumer",
            "id_token_email": "Person@Example.com",
            "token": {
                "access_token": access,
                "refresh_token": refresh,
                "token_type": "Bearer",
                "expiry": expiry,
                "expires_in": 3599
            }
        });
        fs::write(&file, body.to_string()).expect("T3 sign-in");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).expect("private sign-in");
        file
    }

    fn listed(home: &Path, env: &SpecialEnv<'_>) -> InventoryResult {
        super::super::inventory_with("antigravity", home, "ubuntu", None, env)
    }

    fn person_identity() -> Value {
        let packed = json!(["antigravity", "person@example.com", "1234"]).to_string();
        json!({"kind": "antigravity-subject", "key": sha256_hex(packed)})
    }

    fn usage_json() -> &'static str {
        r#"{"status":"SUCCESS","command":{"name":"usage","data":{"groups":[{"name":"Gemini Models","buckets":[{"id":"gemini-5h","name":"5-Hour Limit Remaining","window":"5h","remaining_fraction":0.75,"reset_time":"2026-12-03T04:00:00Z"}]}]}}}"#
    }

    fn fake_agy(directory: &Path, renewed: Option<&str>) -> PathBuf {
        fs::create_dir_all(directory).expect("fake agy directory");
        fs::set_permissions(directory, fs::Permissions::from_mode(0o755))
            .expect("fake agy directory mode");
        let renew = renewed.map_or(String::new(), |access| {
            let token = json!({
                "auth_method": "consumer",
                "id_token_email": "person@example.com",
                "token": {
                    "access_token": access,
                    "refresh_token": "refresh-a",
                    "token_type": "Bearer",
                    "expiry": LATER,
                    "expires_in": 3599
                }
            });
            format!("printf '%s' '{token}' > \"$HOME/.gemini/antigravity-cli/antigravity-oauth-token\"\n")
        });
        let script = format!("#!/bin/sh\n{renew}printf '%s' '{}'\n", usage_json());
        let binary = directory.join("agy");
        aac_test_support::write_executable(&binary, script.as_bytes(), 0o700).expect("fake agy");
        binary
    }

    #[tokio::test]
    async fn a_t3_sign_in_is_listed_only_after_google_confirms_its_account() {
        let (_dir, home) = fixture_home();
        let file = sign_in(&home, "access-a", "refresh-a", LATER);
        let original = fs::read(&file).expect("original sign-in");
        let google = Google::new(vec![(
            "access-a",
            person("1234", "person@example.com", true),
        )]);
        let env = SpecialEnv {
            now_secs: Some(NOW),
            identity: Some(&google),
            ..SpecialEnv::default()
        };

        let before = listed(&home, &env);
        assert!(before.candidates.is_empty());
        assert_eq!(before.incomplete_selectors, ["t3"]);

        prove(&home, &env).await;
        let after = listed(&home, &env);
        assert_eq!(after.candidates.len(), 1, "{:?}", after.candidates);
        let candidate = &after.candidates[0];
        assert_eq!(candidate["selectors"], json!(["t3"]));
        assert_eq!(candidate["email"], "person@example.com");
        assert_eq!(candidate["identity"], person_identity());
        assert!(after.incomplete_selectors.is_empty());
        let token = candidate["_agyToken"].as_str().expect("staged token");
        let parsed = aac_files::antigravity_store::parse_credential(token.as_bytes())
            .expect("a token agy accepts");
        assert_eq!(parsed.access_token, "access-a");
        assert_eq!(parsed.refresh_token, "refresh-a");

        prove(&home, &env).await;
        assert_eq!(google.asked(), ["access-a"], "the answer is remembered");
        assert_eq!(fs::read(&file).expect("sign-in"), original);
    }

    #[tokio::test]
    async fn a_t3_sign_in_google_does_not_confirm_stays_unread() {
        for (why, answer) in [
            ("no answer", None),
            (
                "unverified email",
                Some(person("1234", "person@example.com", false)),
            ),
            (
                "another email",
                Some(person("1234", "someone@example.com", true)),
            ),
            (
                "a malformed account id",
                Some(person("abc", "person@example.com", true)),
            ),
        ] {
            let (_dir, home) = fixture_home();
            sign_in(&home, "access-a", "refresh-a", LATER);
            let google = Google::new(answer.into_iter().map(|a| ("access-a", a)).collect());
            let env = SpecialEnv {
                now_secs: Some(NOW),
                identity: Some(&google),
                ..SpecialEnv::default()
            };
            prove(&home, &env).await;
            let inventory = listed(&home, &env);
            assert!(inventory.candidates.is_empty(), "{why}");
            assert_eq!(inventory.incomplete_selectors, ["t3"], "{why}");
        }
    }

    #[tokio::test]
    async fn a_new_t3_sign_in_is_confirmed_again_and_the_old_answer_dropped() {
        let (_dir, home) = fixture_home();
        sign_in(&home, "access-a", "refresh-a", LATER);
        let google = Google::new(vec![
            ("access-a", person("1234", "person@example.com", true)),
            ("access-b", person("5678", "person@example.com", true)),
        ]);
        let env = SpecialEnv {
            now_secs: Some(NOW),
            identity: Some(&google),
            ..SpecialEnv::default()
        };
        prove(&home, &env).await;
        sign_in(&home, "access-b", "refresh-b", LATER);
        let unconfirmed = listed(&home, &env);
        assert!(
            unconfirmed.candidates.is_empty(),
            "the old answer is not reused"
        );
        prove(&home, &env).await;
        let inventory = listed(&home, &env);
        let packed = json!(["antigravity", "person@example.com", "5678"]).to_string();
        assert_eq!(
            inventory.candidates[0]["identity"]["key"],
            sha256_hex(packed)
        );
        assert_eq!(google.asked(), ["access-a", "access-b"]);
        assert_eq!(read_proofs(&home).expect("answers").len(), 1);
    }

    #[tokio::test]
    async fn an_expired_t3_sign_in_is_renewed_on_a_staged_copy_before_google_is_asked() {
        let (_dir, home) = fixture_home();
        let file = sign_in(&home, "expired-access", "refresh-a", EARLIER);
        let original = fs::read(&file).expect("original sign-in");
        let tools = tempfile::tempdir().expect("tools");
        let google = Google::new(vec![(
            "renewed-access",
            person("1234", "person@example.com", true),
        )]);
        let env = SpecialEnv {
            now_secs: Some(NOW),
            identity: Some(&google),
            agy_binary: Some(fake_agy(&tools.path().join("bin"), Some("renewed-access"))),
            ..SpecialEnv::default()
        };
        prove(&home, &env).await;
        assert_eq!(google.asked(), ["renewed-access"]);
        assert_eq!(
            listed(&home, &env).candidates[0]["identity"],
            person_identity()
        );
        assert_eq!(
            fs::read(&file).expect("sign-in"),
            original,
            "T3's file is only read"
        );

        let (_dir, home) = fixture_home();
        sign_in(&home, "expired-access", "refresh-a", EARLIER);
        let unrenewed = SpecialEnv {
            now_secs: Some(NOW),
            identity: Some(&google),
            agy_binary: Some(fake_agy(&tools.path().join("still"), None)),
            ..SpecialEnv::default()
        };
        prove(&home, &unrenewed).await;
        assert_eq!(
            google.asked(),
            ["renewed-access"],
            "an expired token is never sent"
        );
        assert!(listed(&home, &unrenewed).candidates.is_empty());
    }
}
