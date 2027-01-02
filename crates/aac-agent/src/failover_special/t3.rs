use super::{
    AGY_NATIVE, HASH_RE, SUBJECT_RE, SpecialEnv, StrictErr, agy_candidate, agy_identity,
    agy_native, strict_path, strict_read,
};
use crate::failover_additional::desktop::{
    Credential, ReadTracker, decode_strict_json_object, email as desktop_email, jwt_claims,
    now_unix_secs, utc_now_iso_secs,
};
use aac_core::sha256_hex;
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeMap,
    fs,
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    time::{Duration, Instant},
};

const HOMES: &str = ".t3/userdata/providers/antigravity";
pub(crate) const NATIVE_PLACE: &str = "native";
const TOKEN: &str = "antigravity-acp/antigravity-oauth-token";
const PROOFS: &str = "antigravity-t3-identities.json";
const PROOFS_LOCK: &str = "antigravity-t3-identities.lock";
const REFUSALS: &str = "antigravity-t3-refusals.json";
const ASK_AGAIN_MS: f64 = 600_000.0;
const MAX_LOGINS: usize = 32;
const MAX_FOLDERS: usize = 1024;
const MAX_PROOF_BYTES: usize = 65_536;
const USERINFO: &str = "https://openidconnect.googleapis.com/v1/userinfo";
const PROVE_BUDGET: Duration = Duration::from_secs(9);
const RENEW_MS: u64 = 8_000;
const CHECKS_AT_ONCE: usize = 4;

/// Google's answer to "which account is this access token for".
pub trait IdentityTransport: Send + Sync {
    /// The OpenID userinfo object for `access_token`, or `None` when Google gave no answer.
    fn userinfo<'a>(
        &'a self,
        access_token: &'a str,
    ) -> Pin<Box<dyn Future<Output = Option<Value>> + Send + 'a>>;
}

pub(crate) struct GoogleUserinfo;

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
    place: String,
    raw: Vec<u8>,
    value: Value,
}

fn key_for(place: &str, grant: &str) -> String {
    sha256_hex(format!("antigravity-t3:{place}:{grant}"))
}

fn access_digest(access: &str) -> String {
    sha256_hex(format!("antigravity-t3-access:{access}"))
}

impl Login {
    fn credential(&self) -> Option<Credential> {
        agy_native(&self.value).filter(|credential| !credential.refresh.is_empty())
    }

    fn t3_folder(&self) -> Option<&str> {
        (self.place != NATIVE_PLACE).then_some(self.place.as_str())
    }

    fn key(&self) -> Option<String> {
        self.credential()
            .map(|credential| key_for(&self.place, &credential.refresh))
    }

    fn email(&self) -> Option<String> {
        let named = self.value.get("id_token_email").and_then(desktop_email);
        let claims = self
            .value
            .get("id_token")
            .or_else(|| self.value.get("idToken"))
            .and_then(Value::as_str)
            .map(jwt_claims)
            .and_then(|claims| claims.get("email").and_then(desktop_email));
        named.or(claims).map(|email| email.to_lowercase())
    }

    fn live_access(&self, now_ms: f64) -> Option<String> {
        unexpired_access(&self.raw, now_ms)
    }

    fn proof<'a>(&self, proofs: &'a BTreeMap<String, Proof>, now_ms: f64) -> Option<&'a Proof> {
        let proof = proofs.get(&self.key()?)?;
        let bound = match self.live_access(now_ms) {
            Some(access) => proof.access == access_digest(&access),
            None => true,
        };
        (bound && self.email()? == proof.email).then_some(proof)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Proof {
    email: String,
    subject: String,
    access: String,
    verified_at: String,
}

fn logins(home: &Path, tracker: &mut ReadTracker) -> Vec<Login> {
    logins_noting_agys_login(home, tracker, false)
}

fn logins_noting_agys_login(
    home: &Path,
    tracker: &mut ReadTracker,
    note_agys_login: bool,
) -> Vec<Login> {
    let mut found = Vec::new();
    let mut folders = match strict_path(home, Path::new(HOMES)) {
        Ok(directory) => match fs::read_dir(&directory) {
            Ok(entries) => {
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
                folders
            }
            Err(_) => {
                tracker.record_failure();
                return Vec::new();
            }
        },
        Err(StrictErr::Missing) => Vec::new(),
        Err(StrictErr::Failed) => {
            tracker.record_failure();
            return Vec::new();
        }
    };
    folders.sort();
    if folders.len() > MAX_FOLDERS {
        tracker.record_failure();
        folders.truncate(MAX_FOLDERS);
    }
    for folder in folders {
        let relative = Path::new(HOMES).join(&folder).join(TOKEN);
        match strict_read(home, &relative, 16_384) {
            Ok(_) if found.len() == MAX_LOGINS => {
                tracker.record_failure();
                break;
            }
            Ok(raw) => match decode_strict_json_object(&raw) {
                Some(value) => found.push(Login {
                    place: folder,
                    raw,
                    value,
                }),
                None => tracker.record_failure(),
            },
            Err(StrictErr::Missing) => {}
            Err(StrictErr::Failed) => tracker.record_failure(),
        }
    }
    if found.len() < MAX_LOGINS {
        match strict_read(home, Path::new(AGY_NATIVE), 16_384) {
            Ok(raw) => match decode_strict_json_object(&raw) {
                Some(value) => found.push(Login {
                    place: NATIVE_PLACE.to_owned(),
                    raw,
                    value,
                }),
                None if note_agys_login => tracker.record_failure(),
                None => {}
            },
            Err(StrictErr::Missing) => {}
            Err(StrictErr::Failed) if note_agys_login => tracker.record_failure(),
            Err(StrictErr::Failed) => {}
        }
    }
    found
}

pub(crate) fn native_confirmed(home: &Path, now_ms: f64) -> Option<(String, String, String)> {
    let raw = strict_read(home, Path::new(AGY_NATIVE), 16_384).ok()?;
    let login = Login {
        place: NATIVE_PLACE.to_owned(),
        value: decode_strict_json_object(&raw)?,
        raw,
    };
    let proofs = read_proofs(home).ok()?;
    let proof = login.proof(&proofs, now_ms)?;
    Some((
        proof.email.clone(),
        proof.subject.clone(),
        proof.verified_at.clone(),
    ))
}

pub(crate) enum NativeLogin {
    Absent,
    NotALogin,
    Unreadable,
    Unconfirmed,
    Confirmed(Box<ConfirmedNative>),
}

pub(crate) struct ConfirmedNative {
    pub raw: Vec<u8>,
    pub credential: Credential,
    pub email: String,
    pub subject: String,
}

pub(crate) fn native_login(home: &Path, env: &SpecialEnv<'_>) -> NativeLogin {
    let raw = match strict_read(home, Path::new(AGY_NATIVE), 16_384) {
        Ok(raw) => raw,
        Err(StrictErr::Missing) => return NativeLogin::Absent,
        Err(StrictErr::Failed) => return NativeLogin::Unreadable,
    };
    let Some(value) = decode_strict_json_object(&raw) else {
        return NativeLogin::Unreadable;
    };
    let Some(credential) = agy_native(&value).filter(|credential| !credential.refresh.is_empty())
    else {
        return NativeLogin::NotALogin;
    };
    let login = Login {
        place: NATIVE_PLACE.to_owned(),
        value,
        raw: raw.clone(),
    };
    let now_ms = now_unix_secs(env.now_secs) * 1000.0;
    let proof = read_proofs(home)
        .ok()
        .and_then(|proofs| login.proof(&proofs, now_ms).cloned());
    match proof {
        Some(proof) => NativeLogin::Confirmed(Box::new(ConfirmedNative {
            raw,
            credential,
            email: proof.email,
            subject: proof.subject,
        })),
        None => NativeLogin::Unconfirmed,
    }
}

pub(crate) fn agy_token(value: &Value) -> Option<String> {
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
        (Some(version), Some(Value::Object(rows))) if version == 2 => rows,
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
            let access = row
                .get("access")
                .and_then(Value::as_str)
                .filter(|access| HASH_RE.is_match(access))?
                .to_owned();
            let verified_at = row.get("verifiedAt").and_then(Value::as_str)?.to_owned();
            Some((
                key.clone(),
                Proof {
                    email,
                    subject,
                    access,
                    verified_at,
                },
            ))
        })
        .collect())
}

#[derive(Clone, Debug, PartialEq)]
struct Refusal {
    digest: String,
    at_ms: f64,
}

fn refusals_file() -> PathBuf {
    Path::new(".cache").join("ai-account-center").join(REFUSALS)
}

fn read_refusals(home: &Path) -> Result<BTreeMap<String, Refusal>, ()> {
    let raw = match strict_read(home, &refusals_file(), MAX_PROOF_BYTES) {
        Ok(raw) => raw,
        Err(StrictErr::Missing) => return Ok(BTreeMap::new()),
        Err(StrictErr::Failed) => return Err(()),
    };
    let Some(value) = decode_strict_json_object(&raw) else {
        return Ok(BTreeMap::new());
    };
    let rows = match (value.get("version"), value.get("refused")) {
        (Some(version), Some(Value::Object(rows))) if version == 1 => rows,
        _ => return Ok(BTreeMap::new()),
    };
    Ok(rows
        .iter()
        .take(MAX_LOGINS)
        .filter(|(key, _)| HASH_RE.is_match(key))
        .filter_map(|(key, row)| {
            let digest = row
                .get("digest")
                .and_then(Value::as_str)
                .filter(|digest| HASH_RE.is_match(digest))?
                .to_owned();
            let at_ms = row
                .get("atMs")
                .and_then(Value::as_f64)
                .filter(|at| at.is_finite())?;
            Some((key.clone(), Refusal { digest, at_ms }))
        })
        .collect())
}

fn write_refusals(directory: &Path, refusals: &BTreeMap<String, Refusal>) {
    let rows: Map<String, Value> = refusals
        .iter()
        .map(|(key, refusal)| {
            (
                key.clone(),
                json!({"digest": refusal.digest, "atMs": refusal.at_ms}),
            )
        })
        .collect();
    let body = json!({"version": 1, "refused": rows}).to_string();
    let _ = aac_files::share::write_atomically(directory, REFUSALS, &body, 0o600);
}

fn refused_recently(refusals: &BTreeMap<String, Refusal>, login: &Login, now_ms: f64) -> bool {
    let Some(key) = login.key() else {
        return false;
    };
    let Some(refusal) = refusals.get(&key) else {
        return false;
    };
    refusal.digest == sha256_hex(&login.raw)
        && (0.0..ASK_AGAIN_MS).contains(&(now_ms - refusal.at_ms))
}

fn write_proofs(directory: &Path, proofs: &BTreeMap<String, Proof>) {
    let rows: Map<String, Value> = proofs
        .iter()
        .map(|(key, proof)| {
            (
                key.clone(),
                json!({
                    "email": proof.email,
                    "subject": proof.subject,
                    "access": proof.access,
                    "verifiedAt": proof.verified_at,
                }),
            )
        })
        .collect();
    let body = json!({"version": 2, "proofs": rows}).to_string();
    let _ = aac_files::share::write_atomically(directory, PROOFS, &body, 0o600);
}

fn merge_answers(
    home: &Path,
    ccs: &Path,
    verified: Vec<(String, Proof)>,
    refused: Vec<(String, String)>,
    at_ms: f64,
) {
    let Ok(directory) = crate::agy_usage::private_cache_dir(home) else {
        return;
    };
    let Ok(lock) = aac_files::kernel::open_lock(&directory.join(PROOFS_LOCK)) else {
        return;
    };
    if fs2::FileExt::lock_exclusive(&lock).is_err() {
        return;
    }
    let Ok(mut proofs) = read_proofs(home) else {
        return;
    };
    let mut refusals = read_refusals(home).unwrap_or_default();
    let before = (proofs.clone(), refusals.clone());
    let answered: Vec<String> = verified.iter().map(|(key, _)| key.clone()).collect();
    proofs.extend(verified);
    refusals.extend(
        refused
            .into_iter()
            .map(|(key, digest)| (key, Refusal { digest, at_ms })),
    );
    let (kept, whole) = kept_keys(home, ccs);
    if whole {
        proofs.retain(|key, _| kept.contains(key));
        refusals.retain(|key, _| kept.contains(key) && !answered.contains(key));
    } else {
        refusals.retain(|key, _| !answered.contains(key));
    }
    if proofs != before.0 {
        write_proofs(&directory, &proofs);
    }
    if refusals != before.1 {
        write_refusals(&directory, &refusals);
    }
}

fn proven(answer: &Value, file_email: &str, access: &str, verified_at: String) -> Option<Proof> {
    let subject = answer
        .get("sub")
        .and_then(Value::as_str)
        .filter(|subject| SUBJECT_RE.is_match(subject))?;
    let email = answer.get("email").and_then(desktop_email)?.to_lowercase();
    if answer.get("email_verified") != Some(&Value::Bool(true)) || file_email != email {
        return None;
    }
    Some(Proof {
        email,
        subject: subject.to_owned(),
        access: access_digest(access),
        verified_at,
    })
}

fn unexpired_access(token: &[u8], now_ms: f64) -> Option<String> {
    let credential = agy_native(&decode_strict_json_object(token)?)?;
    credential
        .expires
        .is_some_and(|expires| expires > now_ms)
        .then_some(credential.access)
}

enum Access {
    Live(String),
    SignedOut,
    NotAsked,
}

async fn current_access(
    home: &Path,
    login: &Login,
    env: &SpecialEnv<'_>,
    now_ms: f64,
    deadline: tokio::time::Instant,
) -> Access {
    if let Some(access) = login.live_access(now_ms) {
        return Access::Live(access);
    }
    let Some(token) = agy_token(&login.value) else {
        return Access::NotAsked;
    };
    let Some(binary) = crate::agy_usage::agy_binary(home, env.agy_binary.as_deref()) else {
        return Access::NotAsked;
    };
    let home = home.to_path_buf();
    let left = deadline.saturating_duration_since(tokio::time::Instant::now());
    let renew_ms = u64::try_from(left.as_millis())
        .unwrap_or(RENEW_MS)
        .min(RENEW_MS);
    if renew_ms == 0 {
        return Access::NotAsked;
    }
    let clock = env.renewal_clock.clone();
    let (outcome, renewed) = tokio::task::spawn_blocking(move || {
        let now = || clock.as_ref().map_or_else(Instant::now, |clock| clock());
        crate::agy_usage::refreshed_token(&binary, &home, token.as_bytes(), renew_ms, now)
    })
    .await
    .unwrap_or((crate::agy_usage::AgyUsageOutcome::Unavailable, None));
    if outcome == crate::agy_usage::AgyUsageOutcome::NotSignedIn {
        return Access::SignedOut;
    }
    match renewed.and_then(|renewed| unexpired_access(&renewed, now_ms)) {
        Some(access) => Access::Live(access),
        None => Access::NotAsked,
    }
}

enum Verdict {
    Proved(String, Proof),
    Refused(String),
    SignedOut(String),
    Unanswered,
}

async fn check(
    home: &Path,
    env: &SpecialEnv<'_>,
    transport: &dyn IdentityTransport,
    login: &Login,
    now_ms: f64,
    deadline: tokio::time::Instant,
) -> Verdict {
    let Some((key, email)) = login.key().zip(login.email()) else {
        return Verdict::Unanswered;
    };
    let access = match current_access(home, login, env, now_ms, deadline).await {
        Access::Live(access) => access,
        Access::SignedOut => return Verdict::SignedOut(key),
        Access::NotAsked => return Verdict::Unanswered,
    };
    let Some(answer) = transport.userinfo(&access).await else {
        return Verdict::Unanswered;
    };
    match proven(&answer, &email, &access, utc_now_iso_secs(env.now_secs)) {
        Some(proof) => Verdict::Proved(key, proof),
        None => Verdict::Refused(key),
    }
}

pub(super) async fn prove(home: &Path, ccs: &Path, env: &SpecialEnv<'_>) {
    prove_within(home, ccs, env, PROVE_BUDGET).await;
}

fn kept_keys(home: &Path, ccs: &Path) -> (Vec<String>, bool) {
    let mut tracker = ReadTracker::default();
    let mut keys: Vec<String> = logins_noting_agys_login(home, &mut tracker, true)
        .iter()
        .filter_map(Login::key)
        .collect();
    let (staged, unreadable) = aac_files::profile_staging::staged_credentials(
        ccs,
        aac_files::profile_staging::SignInTool::Antigravity,
    );
    let mut whole = !unreadable;
    for raw in staged {
        match decode_strict_json_object(&raw) {
            Some(value) => {
                let staged = Login {
                    place: NATIVE_PLACE.to_owned(),
                    raw,
                    value,
                };
                if let Some(key) = staged.key() {
                    keys.push(key);
                }
            }
            None => whole = false,
        }
    }
    (keys, whole && tracker.total_failures() == 0)
}

async fn prove_within(home: &Path, ccs: &Path, env: &SpecialEnv<'_>, budget: Duration) {
    use futures_util::StreamExt;
    let now_ms = now_unix_secs(env.now_secs) * 1000.0;
    let mut tracker = ReadTracker::default();
    let found = logins(home, &mut tracker);
    let Ok(proofs) = read_proofs(home) else {
        return;
    };
    let refusals = read_refusals(home).unwrap_or_default();
    let google = GoogleUserinfo;
    let transport: &dyn IdentityTransport = env.identity.unwrap_or(&google);
    let pending: Vec<&Login> = found
        .iter()
        .filter(|login| login.email().is_some() && login.proof(&proofs, now_ms).is_none())
        .filter(|login| !refused_recently(&refusals, login, now_ms))
        .collect();
    let deadline = tokio::time::Instant::now() + budget;
    let mut checks = futures_util::stream::iter(pending.iter().copied())
        .map(|login| check(home, env, transport, login, now_ms, deadline))
        .buffer_unordered(CHECKS_AT_ONCE);
    let mut verified = Vec::new();
    let mut remembered: Vec<String> = Vec::new();
    while let Ok(Some(verdict)) = tokio::time::timeout_at(deadline, checks.next()).await {
        match verdict {
            Verdict::Proved(key, proof) => verified.push((key, proof)),
            Verdict::Refused(key) | Verdict::SignedOut(key) => remembered.push(key),
            Verdict::Unanswered => {}
        }
    }
    drop(checks);
    let refused: Vec<(String, String)> = pending
        .iter()
        .filter_map(|login| login.key().map(|key| (key, sha256_hex(&login.raw))))
        .filter(|(key, _)| {
            remembered.contains(key) && !verified.iter().any(|(answered, _)| answered == key)
        })
        .collect();
    let (kept, whole) = kept_keys(home, ccs);
    let stale = whole && proofs.keys().any(|key| !kept.contains(key));
    if !verified.is_empty() || !refused.is_empty() || stale {
        let home = home.to_path_buf();
        let ccs = ccs.to_path_buf();
        let _ = tokio::task::spawn_blocking(move || {
            merge_answers(&home, &ccs, verified, refused, now_ms)
        })
        .await;
    }
}

pub(crate) struct Account {
    pub(crate) email: String,
    pub(crate) subject: String,
    pub(crate) identity: String,
    pub(crate) verified_at: String,
    grant: String,
    proof: Proof,
}

impl Account {
    /// Keeps the answer this sign-in took for one place its login was written to: T3's folder by
    /// its name, agy's own login as [`NATIVE_PLACE`].
    pub(crate) fn remember(&self, home: &Path, ccs: &Path, place: &str) {
        let at_ms = now_unix_secs(None) * 1000.0;
        let verified = vec![(key_for(place, &self.grant), self.proof.clone())];
        merge_answers(home, ccs, verified, Vec::new(), at_ms);
    }
}

pub(crate) async fn account_of(home: &Path, env: &SpecialEnv<'_>, raw: &[u8]) -> Option<Account> {
    let login = Login {
        place: NATIVE_PLACE.to_owned(),
        raw: raw.to_vec(),
        value: decode_strict_json_object(raw)?,
    };
    let now_ms = now_unix_secs(env.now_secs) * 1000.0;
    let proofs = read_proofs(home).unwrap_or_default();
    let grant = login.credential()?.refresh.clone();
    let proof = match login.proof(&proofs, now_ms) {
        Some(proof) => proof.clone(),
        None => {
            let google = GoogleUserinfo;
            let transport: &dyn IdentityTransport = env.identity.unwrap_or(&google);
            let deadline = tokio::time::Instant::now() + PROVE_BUDGET;
            let verdict = tokio::time::timeout_at(
                deadline,
                check(home, env, transport, &login, now_ms, deadline),
            )
            .await
            .ok()?;
            match verdict {
                Verdict::Proved(_, proof) => proof,
                _ => return None,
            }
        }
    };
    let (email, identity) = agy_identity(Some(&json!(proof.email)), Some(&json!(proof.subject)))?;
    Some(Account {
        email,
        subject: proof.subject.clone(),
        identity,
        verified_at: proof.verified_at.clone(),
        grant,
        proof,
    })
}

fn locator(folder: &str) -> String {
    sha256_hex(format!("antigravity:t3:{folder}"))
}

pub(crate) fn login_folder(home: &Path, folder: &str) -> PathBuf {
    home.join(HOMES).join(folder).join("antigravity-acp")
}

pub(crate) fn unconfirmed_folder_of(home: &Path, email: &str, identity: &str) -> Option<String> {
    let proofs = read_proofs(home).ok()?;
    logins(home, &mut ReadTracker::default())
        .into_iter()
        .filter(|login| {
            login.t3_folder().is_some()
                && login.credential().is_some()
                && login.email().as_deref() == Some(email)
        })
        .filter_map(|login| {
            let confirmed_as = login
                .key()
                .and_then(|key| proofs.get(&key))
                .and_then(|proof| {
                    agy_identity(Some(&json!(proof.email)), Some(&json!(proof.subject)))
                });
            let folder = login.t3_folder()?.to_owned();
            match confirmed_as {
                Some((_, key)) if key != identity => None,
                confirmed => Some(((confirmed.is_none(), locator(&folder)), folder)),
            }
        })
        .min()
        .map(|(_, folder)| folder)
}

pub(super) fn candidates(
    home: &Path,
    env: &SpecialEnv<'_>,
    tracker: &mut ReadTracker,
) -> Vec<Value> {
    let found = logins(home, tracker);
    if found.is_empty() {
        return Vec::new();
    }
    let Ok(proofs) = read_proofs(home) else {
        tracker.record_failure();
        return Vec::new();
    };
    let now_ms = now_unix_secs(env.now_secs) * 1000.0;
    let refusals = read_refusals(home).unwrap_or_default();
    let mut out = Vec::new();
    for login in found {
        let Some(folder) = login.t3_folder().map(str::to_owned) else {
            continue;
        };
        let Some(mut credential) = login.credential() else {
            continue;
        };
        let Some(proof) = login.proof(&proofs, now_ms) else {
            if !refused_recently(&refusals, &login, now_ms) {
                tracker.note_unconfirmed("t3");
            }
            continue;
        };
        let (Some(token), Some(identity)) = (
            agy_token(&login.value),
            agy_identity(Some(&json!(proof.email)), Some(&json!(proof.subject))),
        ) else {
            tracker.record_failure();
            continue;
        };
        credential.email = Some(identity.0.clone());
        let mut candidate = agy_candidate(
            &format!("t3:{folder}"),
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
    use aac_test_support::DrivenClock;
    use std::collections::HashMap;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::{Arc, Mutex};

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
        sign_in_at(
            home,
            FOLDER,
            Some("Person@Example.com"),
            access,
            refresh,
            expiry,
        )
    }

    fn sign_in_at(
        home: &Path,
        folder: &str,
        email: Option<&str>,
        access: &str,
        refresh: &str,
        expiry: &str,
    ) -> PathBuf {
        let folder = home.join(HOMES).join(folder).join("antigravity-acp");
        fs::create_dir_all(&folder).expect("T3 instance home");
        let file = folder.join("antigravity-oauth-token");
        let mut body = json!({
            "auth_method": "consumer",
            "token": {
                "access_token": access,
                "refresh_token": refresh,
                "token_type": "Bearer",
                "expiry": expiry,
                "expires_in": 3599
            }
        });
        if let Some(email) = email {
            body["id_token_email"] = json!(email);
        }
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
        let calls = directory.join("calls");
        let script = format!(
            "#!/bin/sh\necho \"$*\" >> '{}'\n{renew}printf '%s' '{}'\n",
            calls.display(),
            usage_json()
        );
        let binary = directory.join("agy");
        aac_test_support::write_executable(&binary, script.as_bytes(), 0o700).expect("fake agy");
        binary
    }

    #[tokio::test]
    async fn a_new_t3_sign_in_in_its_last_minute_is_confirmed_with_its_own_token() {
        let tools = tempfile::tempdir().expect("tools");
        let agy = fake_agy(&tools.path().join("agy"), Some("access-renewed"));
        let google = Google::new(vec![
            ("access-soon", person("1234", "person@example.com", true)),
            ("access-renewed", person("1234", "person@example.com", true)),
        ]);
        let env = SpecialEnv {
            now_secs: Some(NOW),
            identity: Some(&google),
            agy_binary: Some(agy),
            ..SpecialEnv::default()
        };
        let soon = chrono::DateTime::from_timestamp(NOW as i64 + 30, 0)
            .expect("fixture time")
            .to_rfc3339();
        let (_dir, home) = fixture_home();
        sign_in(&home, "access-soon", "refresh-a", &soon);
        prove_here(&home, &env).await;
        assert_eq!(
            listed(&home, &env).candidates.len(),
            1,
            "the token in the file is the one confirmed"
        );
        prove_here(&home, &env).await;
        assert_eq!(google.asked(), ["access-soon"], "confirmed once");

        let (_dir, home) = fixture_home();
        sign_in(&home, "access-expired", "refresh-a", EARLIER);
        prove_here(&home, &env).await;
        assert_eq!(
            listed(&home, &env).candidates.len(),
            1,
            "an expired token is still renewed before Google is asked"
        );
        assert_eq!(google.asked(), ["access-soon", "access-renewed"]);
    }

    fn agys_own_login(home: &Path, access: &str, refresh: &str, expiry: &str) -> PathBuf {
        let folder = home.join(".gemini").join("antigravity-cli");
        fs::create_dir_all(&folder).expect("agy home");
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
        fs::write(&file, body.to_string()).expect("agy sign-in");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).expect("private sign-in");
        file
    }

    fn of_the_selectors<'a>(found: &'a InventoryResult, selector: &str) -> Vec<&'a Value> {
        found
            .candidates
            .iter()
            .filter(|candidate| {
                candidate["selectors"]
                    .as_array()
                    .is_some_and(|selectors| selectors.iter().any(|each| each == selector))
            })
            .collect()
    }

    fn agy_that_ends_with(directory: &Path, words: &str) -> PathBuf {
        fs::create_dir_all(directory).expect("fake agy directory");
        fs::set_permissions(directory, fs::Permissions::from_mode(0o755))
            .expect("fake agy directory mode");
        let calls = directory.join("calls");
        let script = format!(
            "#!/bin/sh\necho \"$*\" >> '{}'\nprintf '%s\\n' '{words}' >&2\nexit 1\n",
            calls.display()
        );
        let binary = directory.join("agy");
        aac_test_support::write_executable(&binary, script.as_bytes(), 0o700).expect("fake agy");
        binary
    }

    async fn prove_here(home: &Path, env: &SpecialEnv<'_>) {
        let ccs = home.join(".ccs");
        prove(home, &ccs, env).await;
    }

    async fn read_once(home: &Path, env: &SpecialEnv<'_>) {
        read_once_at(home, &home.join(".ccs"), env).await;
    }

    async fn read_once_at(home: &Path, ccs: &Path, env: &SpecialEnv<'_>) {
        crate::failover_special::prepare("antigravity", home, ccs, env).await;
        let _ = listed(home, env);
    }

    fn agy_starts(directory: &Path) -> usize {
        fs::read_to_string(directory.join("calls")).map_or(0, |calls| calls.lines().count())
    }

    fn proof_key(place: &str, refresh: &str) -> String {
        sha256_hex(format!("antigravity-t3:{place}:{refresh}"))
    }

    fn refuse(home: &Path, place: &str, refresh: &str, raw: &[u8], at_ms: f64) {
        let file = home.join(".cache").join("ai-account-center").join(REFUSALS);
        fs::create_dir_all(file.parent().expect("cache")).expect("cache");
        let mut rows = Map::new();
        rows.insert(
            proof_key(place, refresh),
            json!({"digest": sha256_hex(raw), "atMs": at_ms}),
        );
        fs::write(&file, json!({"version": 1, "refused": rows}).to_string()).expect("refusals");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).expect("private refusals");
    }

    async fn reading_here(home: &Path, env: &SpecialEnv<'_>) -> InventoryResult {
        crate::failover_special::prepare("antigravity", home, &home.join(".ccs"), env).await;
        listed(home, env)
    }

    fn another_kind_of_login(home: &Path) {
        let file = home
            .join(".gemini")
            .join("antigravity-cli")
            .join("antigravity-oauth-token");
        fs::create_dir_all(file.parent().expect("agy home")).expect("agy home");
        fs::write(
            &file,
            r#"{"auth_method":"gcp","token":{"access_token":"g","refresh_token":"r","token_type":"Bearer","expiry":"2026-12-30T00:00:00Z"}}"#,
        )
        .expect("agy file");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).expect("private");
    }

    #[tokio::test]
    async fn a_login_of_another_kind_is_no_gap_and_no_account() {
        let google = Google::new(vec![(
            "access-t3",
            person("1234", "person@example.com", true),
        )]);
        let env = SpecialEnv {
            now_secs: Some(NOW),
            identity: Some(&google),
            ..SpecialEnv::default()
        };
        let (_dir, home) = fixture_home();
        sign_in(&home, "access-t3", "refresh-t3", LATER);
        another_kind_of_login(&home);

        let found = reading_here(&home, &env).await;

        assert_eq!(found.candidates.len(), 1, "the healthy login stays");
        assert!(
            found.incomplete_selectors.is_empty(),
            "a login of another kind is not a gap: {:?}",
            found.incomplete_selectors
        );
        assert_eq!(found.read_failures, 0);
    }

    #[tokio::test]
    async fn a_file_that_cannot_be_read_is_a_gap() {
        let google = Google::new(vec![(
            "access-t3",
            person("1234", "person@example.com", true),
        )]);
        let env = SpecialEnv {
            now_secs: Some(NOW),
            identity: Some(&google),
            ..SpecialEnv::default()
        };
        let (_dir, home) = fixture_home();
        sign_in(&home, "access-t3", "refresh-t3", LATER);
        let file = home
            .join(".gemini")
            .join("antigravity-cli")
            .join("antigravity-oauth-token");
        fs::create_dir_all(file.parent().expect("agy home")).expect("agy home");
        fs::write(&file, "{").expect("agy file");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).expect("private");

        let found = reading_here(&home, &env).await;

        assert_eq!(found.candidates.len(), 1);
        assert_eq!(found.incomplete_selectors, ["discover"]);
    }

    #[tokio::test]
    async fn a_staged_sign_ins_answer_stays_while_a_new_login_is_confirmed() {
        let (_scope, home) = fixture_home();
        let ccs = home.join(".ccs");
        sign_in(&home, "access-new", "refresh-old", LATER);
        let google = Google::new(vec![(
            "access-new",
            person("1234", "person@example.com", true),
        )]);
        let staged = aac_files::profile_staging::prepare_signin(
            &ccs,
            aac_files::profile_staging::SignInTool::Antigravity,
            &"a".repeat(16),
            &format!("job_{}", "b".repeat(16)),
        )
        .expect("staged home");
        let credential = json!({
            "auth_method": "consumer",
            "id_token_email": "person@example.com",
            "token": {
                "access_token": "access-staged",
                "refresh_token": "refresh-staged",
                "token_type": "Bearer",
                "expiry": LATER,
                "expires_in": 3599
            }
        });
        let file = staged.join(".gemini/antigravity-cli/antigravity-oauth-token");
        fs::create_dir_all(file.parent().expect("staged folder")).expect("staged folder");
        fs::write(&file, credential.to_string()).expect("staged credential");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).expect("private credential");
        let directory = crate::agy_usage::private_cache_dir(&home).expect("cache");
        let mut answers = BTreeMap::new();
        answers.insert(
            proof_key("native", "refresh-staged"),
            Proof {
                email: "person@example.com".to_owned(),
                subject: "1234".to_owned(),
                access: access_digest("access-staged"),
                verified_at: EARLIER.to_owned(),
            },
        );
        write_proofs(&directory, &answers);

        let env = SpecialEnv {
            now_secs: Some(NOW),
            identity: Some(&google),
            ..SpecialEnv::default()
        };
        read_once_at(&home, &ccs, &env).await;

        let saved = read_proofs(&home).expect("answers");
        assert!(
            saved.contains_key(&proof_key("native", "refresh-staged")),
            "the staged sign-in's answer stays: {saved:?}"
        );
        assert!(
            saved.contains_key(&proof_key(FOLDER, "refresh-old")),
            "the new T3 login is confirmed: {saved:?}"
        );
    }

    #[tokio::test]
    async fn a_dead_own_login_is_asked_again_only_after_a_while_or_a_changed_file() {
        let tools = tempfile::tempdir().expect("tools");
        let directory = tools.path().join("agy");
        let google = Google::new(Vec::new());
        let env = SpecialEnv {
            now_secs: Some(NOW),
            agy_binary: Some(agy_that_ends_with(
                &directory,
                "Please sign in to continue.",
            )),
            identity: Some(&google),
            ..SpecialEnv::default()
        };
        let (_dir, home) = fixture_home();
        agys_own_login(&home, "dead-access", "dead-refresh", EARLIER);

        read_once(&home, &env).await;
        assert_eq!(agy_starts(&directory), 1, "a dead login is asked once");
        read_once(&home, &env).await;
        assert_eq!(
            agy_starts(&directory),
            1,
            "and not again in the next reading of it"
        );
        agys_own_login(&home, "dead-access-2", "dead-refresh", EARLIER);
        read_once(&home, &env).await;
        assert_eq!(
            agy_starts(&directory),
            2,
            "a changed file is asked again at once"
        );
    }

    #[tokio::test]
    async fn a_dead_t3_login_is_asked_again_only_after_a_while_or_a_changed_file() {
        let tools = tempfile::tempdir().expect("tools");
        let directory = tools.path().join("agy");
        let google = Google::new(Vec::new());
        let env = SpecialEnv {
            now_secs: Some(NOW),
            agy_binary: Some(agy_that_ends_with(
                &directory,
                "Please sign in to continue.",
            )),
            identity: Some(&google),
            ..SpecialEnv::default()
        };
        let (_dir, home) = fixture_home();
        sign_in(&home, "dead-access", "refresh-dead", EARLIER);

        read_once(&home, &env).await;
        assert_eq!(agy_starts(&directory), 1, "a dead login is asked once");
        read_once(&home, &env).await;
        assert_eq!(
            agy_starts(&directory),
            1,
            "and not again in the next reading of it"
        );
        sign_in(&home, "dead-access-2", "refresh-dead", EARLIER);
        read_once(&home, &env).await;
        assert_eq!(
            agy_starts(&directory),
            2,
            "a changed file is asked again at once"
        );
    }

    #[tokio::test]
    async fn a_login_agy_could_not_ask_google_about_is_asked_again_at_once() {
        let tools = tempfile::tempdir().expect("tools");
        let directory = tools.path().join("agy");
        let google = Google::new(Vec::new());
        let env = SpecialEnv {
            now_secs: Some(NOW),
            agy_binary: Some(agy_that_ends_with(
                &directory,
                "Could not reach accounts.google.com. Check your connection.",
            )),
            identity: Some(&google),
            ..SpecialEnv::default()
        };
        let (_dir, home) = fixture_home();
        agys_own_login(&home, "dead-access", "dead-refresh", EARLIER);

        read_once(&home, &env).await;
        read_once(&home, &env).await;

        assert_eq!(
            agy_starts(&directory),
            2,
            "agy said nothing about the login, so nothing is remembered"
        );
    }

    #[tokio::test]
    async fn a_live_login_google_did_not_answer_for_is_asked_again_at_once() {
        let (_dir, home) = fixture_home();
        sign_in(&home, "access-live", "refresh-live", LATER);
        let silent = Google::new(Vec::new());
        let quiet = SpecialEnv {
            now_secs: Some(NOW),
            identity: Some(&silent),
            ..SpecialEnv::default()
        };

        read_once(&home, &quiet).await;

        assert!(
            read_proofs(&home).expect("answers").is_empty(),
            "no answer is no confirmation"
        );
        let google = Google::new(vec![(
            "access-live",
            person("1234", "person@example.com", true),
        )]);
        let answering = SpecialEnv {
            now_secs: Some(NOW),
            identity: Some(&google),
            ..SpecialEnv::default()
        };
        read_once(&home, &answering).await;
        assert_eq!(
            read_proofs(&home).expect("answers").len(),
            1,
            "the next reading asks again and confirms the account"
        );
    }

    #[tokio::test]
    async fn a_login_google_names_another_account_for_is_not_asked_again_at_once() {
        let (_dir, home) = fixture_home();
        sign_in(&home, "access-live", "refresh-live", LATER);
        let google = Google::new(vec![(
            "access-live",
            person("5678", "other@example.com", true),
        )]);
        let env = SpecialEnv {
            now_secs: Some(NOW),
            identity: Some(&google),
            ..SpecialEnv::default()
        };

        read_once(&home, &env).await;
        read_once(&home, &env).await;

        assert_eq!(
            google.asked(),
            ["access-live"],
            "a definite no is remembered for a while"
        );
        assert!(read_proofs(&home).expect("answers").is_empty());
    }

    #[tokio::test]
    async fn a_refusal_stamped_after_now_does_not_keep_a_login_out() {
        let (_dir, home) = fixture_home();
        let file = sign_in(&home, "access-live", "refresh-live", LATER);
        let raw = fs::read(&file).expect("sign-in");
        refuse(
            &home,
            FOLDER,
            "refresh-live",
            &raw,
            (NOW + 3_600.0) * 1000.0,
        );
        let google = Google::new(vec![(
            "access-live",
            person("1234", "person@example.com", true),
        )]);
        let env = SpecialEnv {
            now_secs: Some(NOW),
            identity: Some(&google),
            ..SpecialEnv::default()
        };

        read_once(&home, &env).await;

        assert_eq!(
            read_proofs(&home).expect("answers").len(),
            1,
            "a stamp in the future is not a moment ago"
        );
    }

    #[tokio::test]
    async fn a_refusals_path_that_cannot_be_read_does_not_stop_a_confirmation() {
        let (_dir, home) = fixture_home();
        sign_in(&home, "access-live", "refresh-live", LATER);
        let unreachable = home.join(".cache").join("ai-account-center").join(REFUSALS);
        fs::create_dir_all(&unreachable).expect("a refusals path that cannot be read");
        let google = Google::new(vec![(
            "access-live",
            person("1234", "person@example.com", true),
        )]);
        let env = SpecialEnv {
            now_secs: Some(NOW),
            identity: Some(&google),
            ..SpecialEnv::default()
        };

        read_once(&home, &env).await;

        assert_eq!(
            read_proofs(&home).expect("answers").len(),
            1,
            "a file that only saves time does not stop a confirmation"
        );
    }

    #[tokio::test]
    async fn agys_own_login_is_listed_once_google_confirms_its_account() {
        let (_dir, home) = fixture_home();
        agys_own_login(&home, "access-own", "refresh-own", LATER);
        let google = Google::new(vec![(
            "access-own",
            person("1234", "person@example.com", true),
        )]);
        let env = SpecialEnv {
            now_secs: Some(NOW),
            identity: Some(&google),
            ..SpecialEnv::default()
        };
        prove_here(&home, &env).await;

        let found = listed(&home, &env);
        let discover = of_the_selectors(&found, "discover");
        assert_eq!(discover.len(), 1, "agy's own login is listed: {found:?}");
        assert_eq!(discover[0]["identity"], person_identity());
        assert_eq!(discover[0]["email"], "person@example.com");
        assert_eq!(found.read_failures, 0, "{found:?}");
    }

    #[tokio::test]
    async fn agys_own_login_google_does_not_confirm_is_said_not_guessed() {
        let (_dir, home) = fixture_home();
        agys_own_login(&home, "access-own", "refresh-own", LATER);
        let google = Google::new(vec![(
            "access-own",
            person("9999", "another@example.com", true),
        )]);
        let env = SpecialEnv {
            now_secs: Some(NOW),
            identity: Some(&google),
            ..SpecialEnv::default()
        };
        prove_here(&home, &env).await;

        let found = listed(&home, &env);
        assert_eq!(
            found.candidates.len(),
            0,
            "an unconfirmed login is never listed: {found:?}"
        );
        assert_eq!(
            found.unconfirmed_selectors,
            vec!["discover".to_owned()],
            "and only the discover row says its account is unknown: {found:?}"
        );
        assert!(
            found.incomplete_selectors.is_empty(),
            "a readable login is no unread store: {found:?}"
        );
        assert_eq!(
            found.read_failures, 0,
            "a readable login is no unreadable reading: {found:?}"
        );
    }

    #[tokio::test]
    async fn a_t3_login_and_agys_own_of_one_account_are_one_account() {
        let (_dir, home) = fixture_home();
        sign_in(&home, "access-t3", "refresh-t3", LATER);
        agys_own_login(&home, "access-own", "refresh-own", LATER);
        let google = Google::new(vec![
            ("access-t3", person("1234", "person@example.com", true)),
            ("access-own", person("1234", "person@example.com", true)),
        ]);
        let env = SpecialEnv {
            now_secs: Some(NOW),
            identity: Some(&google),
            ..SpecialEnv::default()
        };
        prove_here(&home, &env).await;

        let found = listed(&home, &env);
        let identity = person_identity()["key"].as_str().expect("key").to_owned();
        let logins = crate::failover_special::antigravity_logins_of(&found.candidates, &identity);
        assert_eq!(logins.len(), 2, "both logins of the one account: {found:?}");
        assert!(
            logins
                .iter()
                .all(|login| login["identity"] == person_identity()),
            "one account, not two: {logins:?}"
        );
        assert_eq!(
            logins[0]["selectors"],
            json!(["t3"]),
            "the reading takes T3's own login first: {logins:?}"
        );
        assert_eq!(
            logins[1]["selectors"],
            json!(["discover"]),
            "and agy's own last: {logins:?}"
        );
    }

    #[tokio::test]
    async fn the_remembered_confirmation_is_private_and_holds_no_token() {
        let (_dir, home) = fixture_home();
        sign_in(&home, "access-a", "refresh-a", LATER);
        let google = Google::new(vec![(
            "access-a",
            person("1234", "person@example.com", true),
        )]);
        let env = SpecialEnv {
            now_secs: Some(NOW),
            identity: Some(&google),
            ..SpecialEnv::default()
        };
        prove_here(&home, &env).await;

        let saved = home.join(proofs_file());
        let mode = fs::metadata(&saved)
            .expect("saved confirmation")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "only the owner reads it");
        let text = fs::read_to_string(&saved).expect("saved confirmation");
        assert!(!text.contains("access-a"), "no access token: {text}");
        assert!(!text.contains("refresh-a"), "no refresh token: {text}");
        assert_eq!(listed(&home, &env).candidates.len(), 1);
        let proofs = read_proofs(&home).expect("readable");
        assert_eq!(proofs.len(), 1);
        let proof = proofs.values().next().expect("one confirmation");
        assert_eq!(proof.email, "person@example.com");
        assert_eq!(proof.access, access_digest("access-a"));
        assert_eq!(
            proofs.keys().next().map(String::as_str),
            Some(proof_key(FOLDER, "refresh-a").as_str())
        );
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
        assert!(before.incomplete_selectors.is_empty());

        prove_here(&home, &env).await;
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

        prove_here(&home, &env).await;
        assert_eq!(google.asked(), ["access-a"], "the answer is remembered");
        assert_eq!(fs::read(&file).expect("sign-in"), original);
    }

    #[tokio::test]
    async fn a_t3_sign_in_google_does_not_confirm_is_left_out() {
        for (why, file_email, answer) in [
            ("no answer", Some("person@example.com"), None),
            (
                "unverified email",
                Some("person@example.com"),
                Some(person("1234", "person@example.com", false)),
            ),
            (
                "another email",
                Some("person@example.com"),
                Some(person("1234", "someone@example.com", true)),
            ),
            (
                "a malformed account id",
                Some("person@example.com"),
                Some(person("abc", "person@example.com", true)),
            ),
            (
                "a file that names no account",
                None,
                Some(person("1234", "person@example.com", true)),
            ),
            (
                "a file whose account is not an email",
                Some("invalid"),
                Some(person("1234", "person@example.com", true)),
            ),
        ] {
            let (_dir, home) = fixture_home();
            sign_in_at(&home, FOLDER, file_email, "access-a", "refresh-a", LATER);
            let google = Google::new(answer.into_iter().map(|a| ("access-a", a)).collect());
            let env = SpecialEnv {
                now_secs: Some(NOW),
                identity: Some(&google),
                ..SpecialEnv::default()
            };
            prove_here(&home, &env).await;
            let inventory = listed(&home, &env);
            assert!(inventory.candidates.is_empty(), "{why}");
            assert!(inventory.incomplete_selectors.is_empty(), "{why}");
        }
        let (_dir, home) = fixture_home();
        sign_in_at(
            &home,
            FOLDER,
            Some("PERSON@example.com"),
            "access-a",
            "refresh-a",
            LATER,
        );
        let google = Google::new(vec![(
            "access-a",
            person("1234", "person@example.com", true),
        )]);
        let env = SpecialEnv {
            now_secs: Some(NOW),
            identity: Some(&google),
            ..SpecialEnv::default()
        };
        prove_here(&home, &env).await;
        assert_eq!(
            listed(&home, &env).candidates.len(),
            1,
            "case is not identity"
        );
    }

    #[tokio::test]
    async fn a_t3_sign_in_whose_current_token_changed_is_confirmed_again() {
        let (_dir, home) = fixture_home();
        sign_in(&home, "access-a", "refresh-a", LATER);
        let google = Google::new(vec![
            ("access-a", person("1234", "person@example.com", true)),
            ("access-renewed", person("1234", "person@example.com", true)),
            ("access-other", person("9999", "someone@example.com", true)),
        ]);
        let env = SpecialEnv {
            now_secs: Some(NOW),
            identity: Some(&google),
            ..SpecialEnv::default()
        };
        prove_here(&home, &env).await;
        assert_eq!(listed(&home, &env).candidates.len(), 1);

        sign_in(&home, "access-other", "refresh-a", LATER);
        assert!(
            listed(&home, &env).candidates.is_empty(),
            "the earlier answer does not cover a different current token"
        );
        prove_here(&home, &env).await;
        assert!(listed(&home, &env).candidates.is_empty());

        sign_in(&home, "access-renewed", "refresh-a", LATER);
        prove_here(&home, &env).await;
        assert_eq!(
            listed(&home, &env).candidates[0]["identity"],
            person_identity()
        );

        let soon = chrono::DateTime::from_timestamp(NOW as i64 + 30, 0)
            .expect("fixture time")
            .to_rfc3339();
        sign_in(&home, "access-other", "refresh-a", &soon);
        assert!(
            listed(&home, &env).candidates.is_empty(),
            "a different token in its last minute is not covered either"
        );
        sign_in(&home, "access-renewed", "refresh-a", &soon);
        assert_eq!(
            listed(&home, &env).candidates.len(),
            1,
            "the confirmed token stays listed in its last minute"
        );

        sign_in(&home, "access-expired", "refresh-a", EARLIER);
        assert_eq!(
            listed(&home, &env).candidates.len(),
            1,
            "an expired token is renewed from the confirmed refresh token"
        );
        assert_eq!(
            google.asked(),
            ["access-a", "access-other", "access-renewed"]
        );
    }

    #[tokio::test]
    async fn a_t3_sign_in_beside_many_empty_instance_folders_is_still_read() {
        let (_dir, home) = fixture_home();
        for index in 0..40 {
            fs::create_dir_all(home.join(HOMES).join(format!("{index:064x}")))
                .expect("empty instance folder");
        }
        sign_in(&home, "access-a", "refresh-a", LATER);
        let google = Google::new(vec![(
            "access-a",
            person("1234", "person@example.com", true),
        )]);
        let env = SpecialEnv {
            now_secs: Some(NOW),
            identity: Some(&google),
            ..SpecialEnv::default()
        };
        prove_here(&home, &env).await;
        let inventory = listed(&home, &env);
        assert_eq!(inventory.candidates.len(), 1);
        assert!(inventory.incomplete_selectors.is_empty());

        let (_dir, home) = fixture_home();
        for index in 0..=MAX_LOGINS {
            sign_in_at(
                &home,
                &format!("{index:064x}"),
                Some("person@example.com"),
                &format!("access-{index}"),
                &format!("refresh-{index}"),
                LATER,
            );
        }
        let mut tracker = ReadTracker::default();
        assert_eq!(logins(&home, &mut tracker).len(), MAX_LOGINS);
        assert_eq!(tracker.total_failures(), 1, "more sign-ins than are read");
    }

    struct Concurrent<'a> {
        home: &'a Path,
        during: Box<dyn Fn(&Path) + Send + Sync + 'a>,
        answers: Vec<(&'static str, Value)>,
    }

    impl IdentityTransport for Concurrent<'_> {
        fn userinfo<'a>(
            &'a self,
            access_token: &'a str,
        ) -> Pin<Box<dyn Future<Output = Option<Value>> + Send + 'a>> {
            (self.during)(self.home);
            let answer = self
                .answers
                .iter()
                .find(|(access, _)| *access == access_token)
                .map(|(_, answer)| answer.clone());
            Box::pin(async move { answer })
        }
    }

    fn other_proof(place: &str, key_of: &str, sub: &str, access: &str) -> (String, Proof) {
        (
            proof_key(place, key_of),
            Proof {
                email: "person@example.com".into(),
                subject: sub.into(),
                access: access_digest(access),
                verified_at: "2026-12-01T00:00:00Z".into(),
            },
        )
    }

    #[tokio::test]
    async fn two_inventories_confirming_at_once_keep_both_answers() {
        let (_dir, home) = fixture_home();
        let second = "1".repeat(64);
        sign_in(&home, "access-a", "refresh-a", LATER);
        sign_in_at(
            &home,
            &second,
            Some("person@example.com"),
            "access-b",
            "refresh-b",
            LATER,
        );
        let transport = Concurrent {
            home: &home,
            during: Box::new(|home| {
                merge_answers(
                    home,
                    &home.join(".ccs"),
                    vec![other_proof(FOLDER, "refresh-a", "1234", "access-a")],
                    Vec::new(),
                    now_unix_secs(None) * 1000.0,
                )
            }),
            answers: vec![("access-b", person("5678", "person@example.com", true))],
        };
        let env = SpecialEnv {
            now_secs: Some(NOW),
            identity: Some(&transport),
            ..SpecialEnv::default()
        };
        prove_here(&home, &env).await;
        let proofs = read_proofs(&home).expect("answers");
        assert_eq!(proofs.len(), 2, "{proofs:?}");

        let (_dir, home) = fixture_home();
        sign_in(&home, "access-a", "refresh-a", LATER);
        let replaced = home.join(HOMES).join(FOLDER);
        let transport = Concurrent {
            home: &home,
            during: Box::new(move |home| {
                let _ = fs::remove_dir_all(&replaced);
                sign_in_at(
                    home,
                    &"2".repeat(64),
                    Some("person@example.com"),
                    "access-c",
                    "refresh-c",
                    LATER,
                );
                merge_answers(
                    home,
                    &home.join(".ccs"),
                    vec![other_proof(
                        &"2".repeat(64),
                        "refresh-c",
                        "4321",
                        "access-c",
                    )],
                    Vec::new(),
                    now_unix_secs(None) * 1000.0,
                );
            }),
            answers: vec![("access-a", person("1234", "person@example.com", true))],
        };
        let env = SpecialEnv {
            now_secs: Some(NOW),
            identity: Some(&transport),
            ..SpecialEnv::default()
        };
        prove_here(&home, &env).await;
        let proofs = read_proofs(&home).expect("answers");
        assert_eq!(
            proofs.keys().cloned().collect::<Vec<_>>(),
            [proof_key(&"2".repeat(64), "refresh-c")],
            "the replaced sign-in's answer goes and the new one stays"
        );
    }

    struct Slow {
        delays: Vec<(&'static str, Duration)>,
    }

    impl IdentityTransport for Slow {
        fn userinfo<'a>(
            &'a self,
            access_token: &'a str,
        ) -> Pin<Box<dyn Future<Output = Option<Value>> + Send + 'a>> {
            let delay = self
                .delays
                .iter()
                .find(|(access, _)| *access == access_token)
                .map(|(_, delay)| *delay);
            Box::pin(async move {
                tokio::time::sleep(delay?).await;
                Some(person("1234", "person@example.com", true))
            })
        }
    }

    #[tokio::test(start_paused = true)]
    async fn confirmations_run_together_and_stop_at_the_inventory_budget() {
        let (_dir, home) = fixture_home();
        let slow = Duration::from_millis(5_500);
        let names = ["a", "b", "c", "d"];
        for (index, name) in names.iter().enumerate() {
            sign_in_at(
                &home,
                &format!("{index:064x}"),
                Some("person@example.com"),
                &format!("access-{name}"),
                &format!("refresh-{name}"),
                LATER,
            );
        }
        let transport = Slow {
            delays: vec![
                ("access-a", slow),
                ("access-b", slow),
                ("access-c", slow),
                ("access-d", Duration::from_secs(3_600)),
            ],
        };
        let env = SpecialEnv {
            now_secs: Some(NOW),
            identity: Some(&transport),
            ..SpecialEnv::default()
        };
        let started = tokio::time::Instant::now();
        prove_here(&home, &env).await;
        assert!(started.elapsed() <= PROVE_BUDGET, "{:?}", started.elapsed());
        let proofs = read_proofs(&home).expect("answers");
        assert_eq!(proofs.len(), 3, "finished answers are kept: {proofs:?}");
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
        prove_here(&home, &env).await;
        sign_in(&home, "access-b", "refresh-b", LATER);
        let unconfirmed = listed(&home, &env);
        assert!(
            unconfirmed.candidates.is_empty(),
            "the old answer is not reused"
        );
        prove_here(&home, &env).await;
        let inventory = listed(&home, &env);
        let packed = json!(["antigravity", "person@example.com", "5678"]).to_string();
        assert_eq!(
            inventory.candidates[0]["identity"]["key"],
            sha256_hex(packed)
        );
        assert_eq!(google.asked(), ["access-a", "access-b"]);
        assert_eq!(read_proofs(&home).expect("answers").len(), 1);
    }

    fn expired_logins(home: &Path, logins: usize) {
        for index in 0..logins {
            sign_in_at(
                home,
                &format!("{index:064x}"),
                Some("person@example.com"),
                &format!("expired-{index}"),
                "refresh-a",
                EARLIER,
            );
        }
    }

    fn paused_runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .start_paused(true)
            .build()
            .expect("runtime")
    }

    fn stalled_renewals_stop_at(limit: Duration, budget: Duration, logins: usize) {
        let at_once = logins.min(CHECKS_AT_ONCE);
        let tools = tempfile::tempdir().expect("tools");
        let folder = tools.path().join("stalled");
        fs::create_dir_all(&folder).expect("stalled agy directory");
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o755))
            .expect("stalled agy directory mode");
        let agy = folder.join("agy");
        let starts = folder.join("starts");
        aac_test_support::write_executable(
            &agy,
            format!(
                "#!/bin/sh\necho started >> '{}'\nexec sleep 60\n",
                starts.display()
            ),
            0o700,
        )
        .expect("stalled agy");
        let started = move || fs::read_to_string(&starts).map_or(0, |text| text.lines().count());

        let reached = Arc::new(tokio::sync::Notify::new());
        let (release, released) = std::sync::mpsc::channel::<()>();
        let released = Arc::new(Mutex::new(released));
        let clocks = Arc::new(Mutex::new(HashMap::<_, Arc<DrivenClock>>::new()));
        let clock_of_this_renewal = {
            let (clocks, reached, started) =
                (Arc::clone(&clocks), Arc::clone(&reached), started.clone());
            move || {
                let clock = Arc::clone(
                    clocks
                        .lock()
                        .expect("clocks")
                        .entry(std::thread::current().id())
                        .or_insert_with(|| {
                            let (reached, released, started) =
                                (Arc::clone(&reached), Arc::clone(&released), started.clone());
                            Arc::new(
                                DrivenClock::new(
                                    limit,
                                    "the renewed logins did not start agy",
                                    move || started() >= at_once,
                                )
                                .at_limit(move || {
                                    reached.notify_one();
                                    let _ = released.lock().expect("release").recv();
                                }),
                            )
                        }),
                );
                clock.now()
            }
        };
        let (_dir, home) = fixture_home();
        expired_logins(&home, logins);
        let google = Google::new(vec![]);
        let env = SpecialEnv {
            now_secs: Some(NOW),
            identity: Some(&google),
            agy_binary: Some(agy),
            renewal_clock: Some(Arc::new(clock_of_this_renewal)),
            ..SpecialEnv::default()
        };
        paused_runtime().block_on(async {
            let ccs = home.join(".ccs");
            let proving = prove_within(&home, &ccs, &env, budget);
            tokio::pin!(proving);
            tokio::select! {
                () = &mut proving => {}
                () = reached.notified() => {
                    tokio::time::advance(limit).await;
                    drop(release);
                    proving.await;
                }
            }
        });
        let clocks = clocks.lock().expect("clocks");
        for clock in clocks.values() {
            clock.assert_returned_at_the_deadline("a stalled renewal");
        }
        assert_eq!(clocks.len(), at_once, "renewals that waited for agy");
        assert_eq!(
            started(),
            at_once,
            "a renewal began after the confirmation budget had ended"
        );
        assert_eq!(read_proofs(&home).expect("answers").len(), 0);
    }

    #[test]
    fn renewals_never_outlast_the_confirmation_budget() {
        let budget = Duration::from_secs(1);
        stalled_renewals_stop_at(budget, budget, CHECKS_AT_ONCE + 1);
    }

    #[test]
    fn a_renewal_never_outlasts_its_own_limit_inside_a_longer_budget() {
        stalled_renewals_stop_at(Duration::from_millis(RENEW_MS), Duration::from_secs(20), 1);
    }

    #[test]
    fn a_renewal_inside_the_confirmation_budget_is_confirmed() {
        let tools = tempfile::tempdir().expect("tools");
        let (_dir, home) = fixture_home();
        expired_logins(&home, 1);
        let google = Google::new(vec![(
            "renewed-access",
            person("1234", "person@example.com", true),
        )]);
        let now = Instant::now();
        let env = SpecialEnv {
            now_secs: Some(NOW),
            identity: Some(&google),
            agy_binary: Some(fake_agy(
                &tools.path().join("quick"),
                Some("renewed-access"),
            )),
            renewal_clock: Some(Arc::new(move || now)),
            ..SpecialEnv::default()
        };
        let ccs = home.join(".ccs");
        paused_runtime().block_on(prove_within(&home, &ccs, &env, Duration::from_secs(1)));
        assert_eq!(read_proofs(&home).expect("answers").len(), 1);
    }

    #[test]
    fn a_stalled_renewal_on_the_product_clock_is_stopped_at_its_deadline() {
        let tools = tempfile::tempdir().expect("tools");
        let folder = tools.path().join("stalled");
        fs::create_dir_all(&folder).expect("stalled agy directory");
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o755))
            .expect("stalled agy directory mode");
        let agy = folder.join("agy");
        let finished = tools.path().join("finished");
        aac_test_support::write_executable(
            &agy,
            format!(
                "#!/bin/sh\nsleep 30\necho done > '{}'\n",
                finished.display()
            ),
            0o700,
        )
        .expect("stalled agy");
        let (_dir, home) = fixture_home();
        expired_logins(&home, 1);
        let google = Google::new(vec![]);
        let env = SpecialEnv {
            now_secs: Some(NOW),
            identity: Some(&google),
            agy_binary: Some(agy),
            renewal_clock: None,
            ..SpecialEnv::default()
        };
        let ccs = home.join(".ccs");
        paused_runtime().block_on(prove_within(&home, &ccs, &env, Duration::from_secs(1)));
        assert!(
            !finished.exists(),
            "a stalled renewal on the product clock outlasted its deadline and let agy finish"
        );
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
        prove_here(&home, &env).await;
        assert_eq!(google.asked(), ["renewed-access"]);
        assert_eq!(
            fs::read_to_string(tools.path().join("bin").join("calls")).expect("agy calls"),
            "models\n",
            "renewal lists models and reads no quota"
        );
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
        prove_here(&home, &unrenewed).await;
        assert_eq!(
            google.asked(),
            ["renewed-access"],
            "an expired token is never sent"
        );
        assert!(listed(&home, &unrenewed).candidates.is_empty());
    }

    fn r3_env<'a>(google: &'a Google) -> SpecialEnv<'a> {
        SpecialEnv {
            now_secs: Some(NOW),
            identity: Some(google),
            ..SpecialEnv::default()
        }
    }

    async fn r3_a_renewed_token_google_is_silent_about(own: bool) -> InventoryResult {
        let (_dir, home) = fixture_home();
        let write = |access: &str| {
            if own {
                agys_own_login(&home, access, "refresh-a", LATER)
            } else {
                sign_in(&home, access, "refresh-a", LATER)
            }
        };
        write("access-a");
        let google = Google::new(vec![(
            "access-a",
            person("1234", "person@example.com", true),
        )]);
        assert_eq!(
            reading_here(&home, &r3_env(&google)).await.candidates.len(),
            1
        );
        write("access-b");
        let silent = Google::new(Vec::new());
        reading_here(&home, &r3_env(&silent)).await
    }

    #[tokio::test]
    async fn r3_s2_fault_a_t3_login_google_is_silent_about_is_said_to_be_unknown() {
        let found = r3_a_renewed_token_google_is_silent_about(false).await;
        assert!(found.candidates.is_empty());
        assert_eq!(
            found.unconfirmed_selectors,
            ["t3"],
            "R3 S2: T3 renewed its token, Google was silent, and the agent says nothing about the login: {found:?}"
        );
    }

    #[tokio::test]
    async fn r3_s2_neighbour_agys_own_login_google_is_silent_about_is_said() {
        let found = r3_a_renewed_token_google_is_silent_about(true).await;
        assert!(found.candidates.is_empty());
        assert_eq!(found.unconfirmed_selectors, ["discover"]);
    }
    #[tokio::test]
    async fn r3_s2_fault_of_two_t3_logins_one_is_silent_and_said_to_be_unknown() {
        let (_dir, home) = fixture_home();
        sign_in(&home, "access-a", "refresh-a", LATER);
        let answered = Google::new(vec![(
            "access-a",
            person("1234", "person@example.com", true),
        )]);
        assert_eq!(
            reading_here(&home, &r3_env(&answered))
                .await
                .candidates
                .len(),
            1
        );
        sign_in_at(
            &home,
            "5b0a4c1e5b0a4c1e5b0a4c1e5b0a4c1e5b0a4c1e5b0a4c1e5b0a4c1e5b0a4c1e",
            Some("other@example.com"),
            "access-b",
            "refresh-b",
            LATER,
        );
        let found = reading_here(&home, &r3_env(&Google::new(Vec::new()))).await;
        assert_eq!(
            found.candidates.len(),
            1,
            "the login Google answered about keeps its answer: {found:?}"
        );
        assert_eq!(
            found.unconfirmed_selectors,
            ["t3"],
            "R3 S2: Google was silent about the second login and the agent says nothing about it: {found:?}"
        );
    }

    #[tokio::test]
    async fn r3_l1_fault_a_login_that_comes_back_keeps_its_answer() {
        let (_dir, home) = fixture_home();
        let native = agys_own_login(&home, "access-own", "refresh-own", LATER);
        let answered = Google::new(vec![(
            "access-own",
            person("1234", "person@example.com", true),
        )]);
        assert_eq!(
            reading_here(&home, &r3_env(&answered))
                .await
                .candidates
                .len(),
            1
        );
        fs::set_permissions(&native, fs::Permissions::from_mode(0o000)).expect("unreadable");
        assert!(
            reading_here(&home, &r3_env(&Google::new(Vec::new())))
                .await
                .candidates
                .is_empty(),
            "a login that cannot be read is no account"
        );
        fs::set_permissions(&native, fs::Permissions::from_mode(0o600)).expect("readable");
        let back = reading_here(&home, &r3_env(&Google::new(Vec::new()))).await;
        assert_eq!(
            back.candidates.len(),
            1,
            "R3 L1: a login that comes back is asked about again, its answer was thrown away: {back:?}"
        );
    }

    #[tokio::test]
    async fn r3_s2_neighbour_a_refused_login_is_no_gap() {
        let (_dir, home) = fixture_home();
        let file = sign_in(&home, "access-a", "refresh-a", LATER);
        let raw = fs::read(&file).expect("sign-in");
        refuse(&home, FOLDER, "refresh-a", &raw, (NOW - 60.0) * 1000.0);
        let found = reading_here(&home, &r3_env(&Google::new(Vec::new()))).await;
        assert!(found.candidates.is_empty());
        assert!(
            found.unconfirmed_selectors.is_empty(),
            "a refused login is a definite no, not a gap: {found:?}"
        );
    }
}
