//! Own-host Antigravity and OpenCode workspace sources for usage failover, ported from
//! `scripts/account-usage/failover_special.py`.
//!
//! Inventory is read-only and makes no provider requests. Its identity hints select a
//! candidate; collection proves the sign-in works by reading Antigravity limits through
//! `agy usage` alone, never through Google. Fields prefixed with `_` are private process
//! data, never part of the wire inventory.
pub(crate) mod t3;
pub(crate) mod wallet;

use crate::desktop_usage::AGY_REQUIRED_BUDGET_SECONDS;
pub use crate::failover_additional::InventoryResult;
use crate::failover_additional::{
    desktop::{
        Credential, ReadTracker, account, antigravity_service_label, credential_from_omp,
        decode_strict_json_object, email as desktop_email, jwt_claims, now_unix_secs,
        parse_iso_utc, platform_label, reset_at, safe_text, secret as desktop_secret,
        utc_now_iso_secs,
    },
    sqlite::{self, OmpRawRow},
};
use aac_core::sha256_hex;
use aac_files::read::{Ancestors, Mode, Owner, Read, ReadPolicy};
use aac_providers::ProviderId;
use regex::Regex;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    future::Future,
    io::ErrorKind,
    path::{Component, Path, PathBuf},
    pin::Pin,
    sync::LazyLock,
    time::Instant,
};
pub use t3::IdentityTransport;

const MAX_BYTES: usize = 1024 * 1024;
const IDENTITY_KIND: &str = "antigravity-subject";
const WALLET_KIND: &str = "opencode-workspace";

static HASH_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A[a-f0-9]{64}\z").unwrap_or_else(|_| unreachable!("constant regex"))
});
static PROFILE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A[a-z][a-z0-9_-]{0,47}\z").unwrap_or_else(|_| unreachable!("constant regex"))
});
static REGISTRY_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\Aregistry-([0-9]{12})\.json\z").unwrap_or_else(|_| unreachable!("constant regex"))
});
static SUBJECT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A[0-9]{1,128}\z").unwrap_or_else(|_| unreachable!("constant regex"))
});
/// OpenCode console wallet transport error matching `opencode_console.Unavailable`.
#[derive(Debug, Clone, PartialEq)]
pub struct WalletError {
    /// Fixed error code (`"rate_limited"`, `"needs_sign_in"`, `"workspace_mismatch"`, etc.).
    pub code: &'static str,
    /// Optional bounded retry-after seconds.
    pub retry_after_seconds: Option<f64>,
}

/// Injectable HTTP transport for OpenCode console routes (`https://opencode.ai/console/api/...`).
pub trait WalletTransport: Send + Sync {
    /// Perform a GET request against one allowed console API route.
    fn get<'a>(
        &'a self,
        route: &'a str,
        workspace: Option<&'a str>,
    ) -> Pin<Box<dyn Future<Output = Result<Value, WalletError>> + Send + 'a>>;
}

/// Optional overrides for deterministic offline tests; production uses `Default`.
#[derive(Default)]
pub struct SpecialEnv<'a> {
    /// Override current UTC timestamp in Unix seconds.
    pub now_secs: Option<f64>,
    /// Override OpenCode console HTTP transport.
    pub wallet: Option<&'a dyn WalletTransport>,
    /// Override POSIX wallet support check.
    pub wallet_supported: Option<bool>,
    /// Optional hook run immediately after provider collection and before the post-collection
    /// local inventory race check (for deterministic race/rotation tests).
    pub post_collect_hook: Option<&'a (dyn Fn() + Send + Sync)>,
    #[allow(missing_docs)]
    pub agy_binary: Option<PathBuf>,
    /// Override Google's account check for T3's Antigravity sign-ins.
    pub identity: Option<&'a dyn IdentityTransport>,
    /// Override the clock a sign-in renewal's wait for `agy` runs on.
    pub renewal_clock: Option<RenewalClock>,
}

/// The clock a sign-in renewal's wait for `agy` runs on.
pub type RenewalClock = std::sync::Arc<dyn Fn() -> std::time::Instant + Send + Sync>;

/// Stateful adapter entrypoint aligned with `failover::Adapter`.
#[derive(Debug, Default)]
pub struct SpecialAdapter;

impl SpecialAdapter {
    /// Create a new special-provider failover adapter.
    pub fn new() -> Self {
        Self
    }

    /// Run read-only local inventory and return the dispatcher's inventory object.
    #[allow(clippy::result_unit_err)]
    pub fn inventory_for(
        &mut self,
        provider: &str,
        platform: &str,
        home: &Path,
        ccs: &Path,
    ) -> Result<Value, ()> {
        #[cfg(unix)]
        if parse_special_provider(provider) == Some(ProviderId::Antigravity) {
            sweep_left_signins(ccs);
        }
        Ok(inventory(provider, home, platform, Some(ccs)).into_inventory_value())
    }

    /// Confirm the accounts of this computer's sign-ins that inventory cannot read offline,
    /// unless a sign-in of the same tool is still staged: its credential is not among the logins
    /// yet, and an answer that sign-in still needs must not be read as the answer of a login
    /// that is gone.
    pub async fn prepare_for(&mut self, provider: &str, home: &Path, ccs: &Path) {
        if parse_special_provider(provider) == Some(ProviderId::Antigravity)
            && aac_core::UtcMs::now().is_ok_and(|now| {
                aac_files::profile_staging::signin_in_flight(
                    ccs,
                    aac_files::profile_staging::SignInTool::Antigravity,
                    now.get(),
                )
            })
        {
            return;
        }
        prepare(provider, home, &SpecialEnv::default()).await;
    }

    /// Collect one previously inventoried private candidate.
    pub async fn collect_for(
        &mut self,
        candidate: &Value,
        platform: &str,
        home: &Path,
        ccs: &Path,
    ) -> Value {
        collect(candidate, home, platform, Some(ccs)).await
    }
}

#[cfg(unix)]
fn sweep_left_signins(ccs: &Path) {
    let Ok(now) = aac_core::UtcMs::now() else {
        return;
    };
    let _ = aac_files::profile_staging::sweep_signins(
        ccs,
        aac_files::profile_staging::SignInTool::Antigravity,
        None,
        now.get(),
    );
}

fn parse_special_provider(provider: &str) -> Option<ProviderId> {
    match ProviderId::parse(provider)? {
        id @ (ProviderId::Antigravity | ProviderId::OpencodeWallet) => Some(id),
        _ => None,
    }
}

/// Whether `failover_special` owns this provider id.
pub fn handles(provider: &str) -> bool {
    parse_special_provider(provider).is_some()
}

enum StrictErr {
    Missing,
    Failed,
}

fn is_linked(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    false
}

fn make_absolute(path: &Path) -> Result<PathBuf, StrictErr> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .map_err(|_| StrictErr::Failed)
    }
}

fn strict_path(root: &Path, relative: &Path) -> Result<PathBuf, StrictErr> {
    if relative.is_absolute() {
        return Err(StrictErr::Failed);
    }
    let mut parts = Vec::new();
    for comp in relative.components() {
        match comp {
            Component::Normal(p) => parts.push(p),
            Component::CurDir => {}
            _ => return Err(StrictErr::Failed),
        }
    }
    let abs_root = make_absolute(root)?;
    let mut ancestors: Vec<&Path> = abs_root.ancestors().collect();
    ancestors.reverse();
    for current in ancestors {
        if current.as_os_str().is_empty() {
            continue;
        }
        let info = fs::symlink_metadata(current).map_err(|e| {
            if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) {
                StrictErr::Missing
            } else {
                StrictErr::Failed
            }
        })?;
        if is_linked(&info) || !info.is_dir() {
            return Err(StrictErr::Failed);
        }
    }
    let mut current = abs_root;
    let total = parts.len();
    for (index, part) in parts.into_iter().enumerate() {
        current.push(part);
        let info = fs::symlink_metadata(&current).map_err(|e| {
            if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) {
                StrictErr::Missing
            } else {
                StrictErr::Failed
            }
        })?;
        if is_linked(&info) || (index + 1 < total && !info.is_dir()) {
            return Err(StrictErr::Failed);
        }
        if aac_files::path::foreign(&info) {
            return Err(StrictErr::Failed);
        }
    }
    Ok(current)
}

fn strict_read(root: &Path, relative: &Path, maximum: usize) -> Result<Vec<u8>, StrictErr> {
    let abs_root = make_absolute(root)?;
    let file = strict_path(&abs_root, relative)?;
    let before = fs::symlink_metadata(&file).map_err(|e| {
        if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) {
            StrictErr::Missing
        } else {
            StrictErr::Failed
        }
    })?;
    if !before.is_file() || before.len() > maximum as u64 {
        return Err(StrictErr::Failed);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if before.mode() & 0o077 != 0 {
            return Err(StrictErr::Failed);
        }
    }
    let policy = ReadPolicy::capped(maximum as u64)
        .ancestors(Ancestors::NoLinkBelow(&abs_root))
        .owner(Owner::Mine)
        .mode(Mode::Private);
    let (raw, opened) = match aac_files::read::read(&file, &policy) {
        Read::Bytes(bytes, meta) => (bytes, meta),
        Read::Absent | Read::Unreadable(ErrorKind::NotADirectory) => {
            return Err(StrictErr::Missing);
        }
        _ => return Err(StrictErr::Failed),
    };
    if raw.len() > maximum {
        return Err(StrictErr::Failed);
    }
    let after = fs::symlink_metadata(&file).map_err(|_| StrictErr::Failed)?;
    if is_linked(&after) {
        return Err(StrictErr::Failed);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (opened.dev(), opened.ino()) != (before.dev(), before.ino()) {
            return Err(StrictErr::Failed);
        }
        if (
            after.dev(),
            after.ino(),
            after.mtime(),
            after.mtime_nsec(),
            after.size(),
        ) != (
            opened.dev(),
            opened.ino(),
            opened.mtime(),
            opened.mtime_nsec(),
            opened.size(),
        ) {
            return Err(StrictErr::Failed);
        }
    }
    #[cfg(not(unix))]
    {
        if after.len() != opened.len() || after.modified().ok() != opened.modified().ok() {
            return Err(StrictErr::Failed);
        }
    }
    Ok(raw)
}

fn agy_identity(
    email_val: Option<&Value>,
    subject_val: Option<&Value>,
) -> Option<(String, String)> {
    let addr = email_val.and_then(desktop_email)?;
    let subject = subject_val
        .and_then(Value::as_str)
        .filter(|s| SUBJECT_RE.is_match(s))?;
    let lower = addr.to_lowercase();
    let packed = serde_json::to_string(&json!(["antigravity", &lower, subject])).ok()?;
    Some((lower, sha256_hex(packed.as_bytes())))
}

fn agy_hint(value: &Value) -> Option<(String, String)> {
    let id_token = value
        .get("id_token")
        .or_else(|| value.get("idToken"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let claims = jwt_claims(id_token);
    let email_val = claims
        .get("email")
        .filter(|v| !v.is_null() && v.as_str().is_none_or(|s| !s.is_empty()))
        .or_else(|| value.get("email"));
    let sub_val = claims
        .get("sub")
        .filter(|v| !v.is_null() && v.as_str().is_none_or(|s| !s.is_empty()))
        .or_else(|| {
            value
                .get("subject")
                .filter(|v| !v.is_null() && v.as_str().is_none_or(|s| !s.is_empty()))
        })
        .or_else(|| value.get("sub"));
    agy_identity(email_val, sub_val)
}

fn agy_native(value: &Value) -> Option<Credential> {
    if !agy_consumer(value) {
        return None;
    }
    let token = value.get("token")?.as_object()?;
    let access = token.get("access_token").and_then(desktop_secret)?;
    let expires = token
        .get("expiry")
        .and_then(reset_at)
        .and_then(|iso| parse_iso_utc(&iso))
        .map(|dt| (dt.timestamp() as f64) * 1000.0);
    let hint = agy_hint(value);
    Some(Credential {
        access,
        source: "Antigravity CLI".to_owned(),
        refresh: token
            .get("refresh_token")
            .and_then(desktop_secret)
            .unwrap_or_default(),
        expires,
        email: hint.map(|(e, _)| e),
        project: None,
        plan: None,
        google_client: Some("consumer".to_owned()),
    })
}

fn agy_candidate(
    location: &str,
    selectors: Vec<String>,
    identity: (String, String),
    revision: String,
    credential: Credential,
    plan: Option<&Value>,
) -> Value {
    let (email, key) = identity;
    json!({
        "locator": sha256_hex(format!("antigravity:{location}").as_bytes()),
        "selectors": selectors,
        "identity": {
            "kind": IDENTITY_KIND,
            "key": key
        },
        "revision": revision,
        "email": email,
        "plan": plan.and_then(|v| safe_text(v, 80)),
        "_provider": "antigravity",
        "_location": location,
        "_credential": credential.to_private_value()
    })
}

pub(crate) fn antigravity_registry(ccs_dir: &Path) -> Result<Option<Value>, ()> {
    let directory = match strict_path(ccs_dir, Path::new("antigravity-profiles")) {
        Ok(d) => d,
        Err(StrictErr::Missing) => return Ok(None),
        Err(StrictErr::Failed) => return Err(()),
    };
    let read_dir = match fs::read_dir(&directory) {
        Ok(rd) => rd,
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Ok(None);
        }
        Err(_) => return Err(()),
    };
    let mut names = Vec::new();
    for entry in read_dir {
        let entry = entry.map_err(|_| ())?;
        if let Some(name) = entry.file_name().to_str()
            && REGISTRY_RE.is_match(name)
        {
            names.push(name.to_owned());
        }
    }
    names.sort();
    let Some(latest) = names.last() else {
        return Ok(None);
    };
    let expected_rev = REGISTRY_RE
        .captures(latest)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().parse::<i64>().ok());
    let raw = match strict_read(
        ccs_dir,
        &Path::new("antigravity-profiles").join(latest),
        MAX_BYTES,
    ) {
        Ok(bytes) => bytes,
        Err(StrictErr::Missing) => return Ok(None),
        Err(StrictErr::Failed) => return Err(()),
    };
    let value = decode_strict_json_object(&raw).ok_or(())?;
    let version_ok = value.get("version").and_then(Value::as_i64) == Some(1);
    let rev_ok =
        expected_rev.is_some() && value.get("revision").and_then(Value::as_i64) == expected_rev;
    let listed = value
        .get("profiles")
        .and_then(Value::as_array)
        .is_some_and(|arr| arr.len() <= 16);
    if !version_ok || !rev_ok || !listed {
        return Err(());
    }
    Ok(Some(value))
}

fn saved_profiles(ccs_dir: &Path, tracker: &mut ReadTracker) -> Vec<Value> {
    let value = match antigravity_registry(ccs_dir) {
        Ok(Some(value)) => value,
        Ok(None) => return Vec::new(),
        Err(()) => {
            tracker.record_failure();
            return Vec::new();
        }
    };
    let Some(profiles) = value.get("profiles").and_then(Value::as_array) else {
        return Vec::new();
    };

    let mut result = Vec::new();
    let mut seen = BTreeSet::new();
    for profile in profiles {
        let Some(p_obj) = profile.as_object() else {
            tracker.record_failure();
            return Vec::new();
        };
        let Some(name) = p_obj
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| PROFILE_RE.is_match(s))
        else {
            tracker.record_failure();
            return Vec::new();
        };
        if !seen.insert(name.to_owned()) {
            tracker.record_failure();
            return Vec::new();
        }
        let Some(saved) = p_obj.get("credential").and_then(Value::as_object) else {
            tracker.record_failure();
            return Vec::new();
        };
        let Some(verified) = saved.get("identity").and_then(Value::as_object) else {
            continue;
        };
        if !matches!(
            verified.get("source").and_then(Value::as_str),
            Some("provider-userinfo" | "native-runtime")
        ) {
            continue;
        }
        let Some(identity) = agy_identity(verified.get("email"), verified.get("subject")) else {
            continue;
        };
        let Some(revision) = saved
            .get("fingerprint")
            .and_then(Value::as_str)
            .filter(|s| HASH_RE.is_match(s))
        else {
            continue;
        };
        let email_ok = p_obj.get("email").and_then(desktop_email).is_some()
            && p_obj
                .get("email")
                .and_then(Value::as_str)
                .is_some_and(|s| s.to_lowercase() == identity.0);
        let verified_at_ok = verified
            .get("verifiedAt")
            .filter(|v| v.is_string())
            .and_then(reset_at)
            .is_some();
        if p_obj.get("identityKey").and_then(Value::as_str) != Some(identity.1.as_str())
            || !email_ok
            || !verified_at_ok
        {
            continue;
        }
        let sel = format!("antigravity-profile:{name}");
        let rel = Path::new("antigravity-instances")
            .join(name)
            .join("ubuntu")
            .join(format!("credential-{revision}.bin"));
        tracker.attribute(std::slice::from_ref(&sel), |t| {
            match strict_read(ccs_dir, &rel, 16_384) {
                Ok(cred_raw) => match decode_strict_json_object(&cred_raw) {
                    Some(decoded) => {
                        if let Some(mut cred) = agy_native(&decoded)
                            && sha256_hex(&cred_raw) == revision
                        {
                            cred.email = Some(identity.0.clone());
                            result.push(agy_candidate(
                                &format!("saved:{name}"),
                                vec![sel.clone()],
                                identity.clone(),
                                revision.to_owned(),
                                cred,
                                p_obj.get("plan"),
                            ));
                        }
                    }
                    None => t.record_failure(),
                },
                Err(StrictErr::Missing) => {}
                Err(StrictErr::Failed) => t.record_failure(),
            }
        });
    }
    result
}

fn discover_antigravity(
    home: &Path,
    env: &SpecialEnv<'_>,
    tracker: &mut ReadTracker,
) -> Vec<Value> {
    let mut result = Vec::new();
    match t3::native_login(home, env) {
        t3::NativeLogin::Absent | t3::NativeLogin::NotALogin => {}
        t3::NativeLogin::Unreadable => tracker.record_failure(),
        t3::NativeLogin::Unconfirmed => tracker.note_unconfirmed("discover"),
        t3::NativeLogin::Confirmed(confirmed) => {
            let t3::ConfirmedNative {
                raw,
                credential,
                email,
                subject,
            } = *confirmed;
            match agy_identity(Some(&json!(email)), Some(&json!(subject))) {
                Some(identity) => result.push(agy_candidate(
                    "native",
                    vec!["discover".to_owned()],
                    identity,
                    sha256_hex(&raw),
                    credential,
                    None,
                )),
                None => tracker.note_unconfirmed("discover"),
            }
        }
    }

    match strict_path(home, Path::new(".omp/agent/agent.db")) {
        Ok(db_path) => {
            if !fs::symlink_metadata(&db_path).is_ok_and(|m| m.is_file()) {
                return result;
            }
            for row in sqlite::omp_antigravity_rows(&db_path, tracker) {
                match row {
                    OmpRawRow::Unusable => {
                        tracker.record_failure();
                    }
                    OmpRawRow::Valid { row_id, raw } => {
                        let Some(value) = decode_strict_json_object(raw.as_bytes()) else {
                            tracker.record_failure();
                            continue;
                        };
                        if let (Some(ident), Some(cred)) =
                            (agy_hint(&value), credential_from_omp("antigravity", &value))
                        {
                            result.push(agy_candidate(
                                &format!("omp:{row_id}"),
                                vec!["discover".to_owned()],
                                ident,
                                sha256_hex(raw.as_bytes()),
                                cred,
                                None,
                            ));
                        }
                    }
                }
            }
        }
        Err(StrictErr::Missing) => {}
        Err(StrictErr::Failed) => tracker.record_failure(),
    }
    result
}

fn check_private_dir_no_create(dir: &Path) -> Result<(), ()> {
    let meta = fs::symlink_metadata(dir).map_err(|_| ())?;
    if is_linked(&meta) || !meta.is_dir() || aac_files::path::foreign(&meta) {
        return Err(());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.mode() & 0o077 != 0 {
            return Err(());
        }
    }
    Ok(())
}

fn discover_wallet(
    ccs_dir: &Path,
    platform: &str,
    env: &SpecialEnv<'_>,
    tracker: &mut ReadTracker,
) -> Vec<Value> {
    let supported = env
        .wallet_supported
        .unwrap_or(cfg!(unix) && platform != "windows");
    if !supported {
        return Vec::new();
    }
    let relative = Path::new("account-usage").join(wallet::CAPSULE_NAME);
    let read_attempt = || -> Result<Value, ()> {
        let raw = strict_read(ccs_dir, &relative, MAX_BYTES).map_err(|_| ())?;
        let root = strict_path(ccs_dir, Path::new("account-usage")).map_err(|_| ())?;
        check_private_dir_no_create(&root)?;
        let (cookies, workspace) =
            wallet::parse_capsule_bytes(&raw, now_unix_secs(env.now_secs)).map_err(|_| ())?;
        let second = strict_read(ccs_dir, &relative, MAX_BYTES).map_err(|_| ())?;
        if second != raw {
            return Err(());
        }
        Ok(json!({
            "locator": sha256_hex(b"opencode-wallet:browser-capsule"),
            "selectors": ["wallet"],
            "identity": {
                "kind": WALLET_KIND,
                "key": sha256_hex(workspace.as_bytes())
            },
            "revision": sha256_hex(&raw),
            "email": null,
            "plan": null,
            "_provider": "opencode-wallet",
            "_cookies": cookies,
            "_workspace": workspace
        }))
    };

    match read_attempt() {
        Ok(candidate) => vec![candidate],
        Err(()) => {
            let capsule_path = ccs_dir.join("account-usage").join(wallet::CAPSULE_NAME);
            match fs::symlink_metadata(&capsule_path) {
                Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                    Vec::new()
                }
                _ => {
                    tracker.record_failure();
                    Vec::new()
                }
            }
        }
    }
}

const AGY_NATIVE: &str = ".gemini/antigravity-cli/antigravity-oauth-token";

pub(crate) fn antigravity_native_is_of(
    home: &Path,
    email: &str,
    identity: &str,
) -> Result<bool, ()> {
    let raw = match strict_read(home, Path::new(AGY_NATIVE), 16_384) {
        Ok(raw) => raw,
        Err(StrictErr::Missing) => return Ok(false),
        Err(StrictErr::Failed) => return Err(()),
    };
    let value = decode_strict_json_object(&raw).ok_or(())?;
    Ok(agy_consumer(&value)
        && match agy_hint(&value) {
            Some((_, key)) => key == identity,
            None => value["id_token_email"]
                .as_str()
                .is_some_and(|named| named.eq_ignore_ascii_case(email)),
        })
}

fn agy_consumer(value: &Value) -> bool {
    value.get("auth_method").and_then(Value::as_str) == Some("consumer")
}

/// The logins of one account among the Antigravity `candidates` of one computer, the one the
/// account's row reads first: T3's own login, then a saved profile copy, then what else was found
/// there. The usage reading walks them in this order and a new sign-in replaces the first.
pub fn antigravity_logins_of<'a>(candidates: &'a [Value], identity: &str) -> Vec<&'a Value> {
    let mut found: Vec<&Value> = candidates
        .iter()
        .filter(|candidate| {
            candidate["identity"]["kind"] == IDENTITY_KIND
                && candidate["identity"]["key"] == identity
        })
        .collect();
    found.sort_by_key(|candidate| {
        let selected = |wanted: fn(&str) -> bool| {
            candidate["selectors"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .any(wanted)
        };
        let rank = if selected(|selector| selector == "t3") {
            0
        } else if selected(|selector| selector.starts_with("antigravity-profile:")) {
            1
        } else {
            2
        };
        (rank, candidate["locator"].as_str().unwrap_or_default())
    });
    found
}

/// Read-only local credential inventory for Antigravity and OpenCode console wallet.
pub fn inventory(
    provider: &str,
    home: &Path,
    platform: &str,
    ccs_dir: Option<&Path>,
) -> InventoryResult {
    inventory_with(provider, home, platform, ccs_dir, &SpecialEnv::default())
}

/// Read-only local credential inventory with explicit test/clock overrides.
pub fn inventory_with(
    provider: &str,
    home: &Path,
    platform: &str,
    ccs_dir: Option<&Path>,
    env: &SpecialEnv<'_>,
) -> InventoryResult {
    let Some(provider_id) = parse_special_provider(provider) else {
        return InventoryResult::empty();
    };
    if platform_label(platform).is_none() {
        return InventoryResult::empty();
    }
    let ccs = ccs_dir
        .map(Path::to_path_buf)
        .unwrap_or_else(|| home.join(".ccs"));
    let mut tracker = ReadTracker::default();
    let candidates = match provider_id {
        ProviderId::Antigravity => {
            let mut out = tracker.attribute(&["antigravity-profile:*".to_owned()], |t| {
                saved_profiles(&ccs, t)
            });
            let disc = tracker.attribute(&["discover".to_owned()], |t| {
                discover_antigravity(home, env, t)
            });
            out.extend(disc);
            out.extend(tracker.attribute(&["t3".to_owned()], |t| t3::candidates(home, env, t)));
            out
        }
        ProviderId::OpencodeWallet => tracker.attribute(&["wallet".to_owned()], |t| {
            discover_wallet(&ccs, platform, env, t)
        }),
        _ => Vec::new(),
    };
    InventoryResult {
        candidates,
        incomplete_selectors: tracker.incomplete_selectors(),
        unconfirmed_selectors: tracker.unconfirmed_selectors(),
        read_failures: tracker.total_failures(),
    }
}

/// One account as the confirm step leaves it: the e-mail and subject Google answered with, and
/// when that answer was taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmedAccount {
    /// The canonical (lower-case) e-mail.
    pub email: String,
    /// Google's stable subject for the account.
    pub subject: String,
    /// When the answer was taken, as the stored ISO word.
    pub verified_at: String,
}

/// The account this computer's own `agy` login belongs to, as the confirm step last answered for
/// it. `None` while that login is unconfirmed, so a reader can say so instead of reading the
/// e-mail the file names.
pub fn confirmed_native_login(home: &Path, now_ms: f64) -> Option<ConfirmedAccount> {
    let (email, subject, verified_at) = t3::native_confirmed(home, now_ms)?;
    Some(ConfirmedAccount {
        email,
        subject,
        verified_at,
    })
}

/// The account one raw login belongs to, confirmed with Google by the same step a page sign-in's
/// account goes through.
pub async fn confirm_login_account(
    home: &Path,
    raw: &[u8],
    env: &SpecialEnv<'_>,
) -> Option<ConfirmedAccount> {
    let account = t3::account_of(home, env, raw).await?;
    Some(ConfirmedAccount {
        email: account.email,
        subject: account.subject,
        verified_at: account.verified_at,
    })
}

/// Confirm, with the provider, the accounts of sign-ins that local files do not name.
pub async fn prepare(provider: &str, home: &Path, env: &SpecialEnv<'_>) {
    if parse_special_provider(provider) == Some(ProviderId::Antigravity) {
        t3::prove(home, env).await;
    }
}

enum AgyCollectError {
    NeedsSignIn,
    NoQuota,
    Unavailable,
}

async fn collect_antigravity(
    candidate: &Value,
    home: &Path,
    platform: &str,
    env: &SpecialEnv<'_>,
) -> Result<Value, AgyCollectError> {
    let started = Instant::now();
    let Some(credential) = candidate
        .get("_credential")
        .and_then(Credential::from_private_value)
    else {
        return Ok(json!({ "sample": null, "failureCode": "unavailable" }));
    };
    let Some(email) = candidate.get("email").and_then(desktop_email) else {
        return Ok(json!({ "sample": null, "failureCode": "identity_mismatch" }));
    };
    if candidate
        .get("identity")
        .and_then(|value| value.get("kind"))
        .and_then(Value::as_str)
        != Some(IDENTITY_KIND)
    {
        return Ok(json!({ "sample": null, "failureCode": "identity_mismatch" }));
    }
    let host_label = platform_label(platform).unwrap_or("Ubuntu");
    let mut sample = account("antigravity", platform);
    sample["email"] = json!(email);
    sample["label"] = json!(email);
    sample["status"] = json!("ok");
    sample["message"] = Value::Null;
    sample["source"] = json!(format!("Verified Antigravity account on {host_label}"));
    let home_owned = home.to_path_buf();
    let bin_owned = env.agy_binary.clone();
    let access_owned = credential.access.clone();
    let token_owned = candidate
        .get("_agyToken")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let expiry_ms = credential
        .expires
        .filter(|v| v.is_finite())
        .map(|v| v as i64);
    let now_ms = (now_unix_secs(env.now_secs) * 1000.0) as i64;
    let timeout_ms = crate::agy_usage::remaining_timeout_ms(
        AGY_REQUIRED_BUDGET_SECONDS,
        started.elapsed().as_secs_f64(),
    );
    let outcome = tokio::task::spawn_blocking(move || match token_owned {
        Some(token) => crate::agy_usage::run_agy_usage_for_token(
            &home_owned,
            bin_owned.as_deref(),
            token.as_bytes(),
            timeout_ms,
        ),
        None => crate::agy_usage::run_agy_usage_for_home(
            &home_owned,
            bin_owned.as_deref(),
            &access_owned,
            expiry_ms,
            now_ms,
            timeout_ms,
        ),
    })
    .await
    .unwrap_or(crate::agy_usage::AgyUsageOutcome::Unavailable);
    use crate::agy_usage::AgyUsageOutcome as Outcome;
    match outcome {
        Outcome::Ok { summary } | Outcome::Empty { summary } => {
            sample["windows"] = json!(antigravity_service_label(
                crate::agy_usage::summary_windows(&summary),
                "cli"
            ));
            sample["quotaMethod"] = json!(crate::agy_usage::METHOD_AGY_USAGE);
        }
        Outcome::NotSignedIn => return Err(AgyCollectError::NeedsSignIn),
        Outcome::NoQuotaPlan => return Err(AgyCollectError::NoQuota),
        _ => return Err(AgyCollectError::Unavailable),
    }
    if sample
        .get("windows")
        .and_then(Value::as_array)
        .is_none_or(Vec::is_empty)
    {
        return Ok(json!({ "sample": null, "failureCode": "unavailable" }));
    }
    let stamped = utc_now_iso_secs(env.now_secs);
    sample["fetchedAt"] = json!(stamped);
    sample["sampledAt"] = json!(stamped);
    Ok(json!({ "sample": sample, "failureCode": null }))
}

async fn collect_wallet(
    candidate: &Value,
    platform: &str,
    env: &SpecialEnv<'_>,
) -> Result<Value, WalletError> {
    let cookies_val = candidate.get("_cookies").unwrap_or(&Value::Null);
    let requested = candidate.get("_workspace").and_then(Value::as_str);
    let default_client;
    let client: &dyn WalletTransport = match env.wallet {
        Some(c) => c,
        None => {
            let valid = wallet::validate_cookies(cookies_val, now_unix_secs(env.now_secs))?;
            default_client = wallet::ReqwestWalletTransport::new(&valid, env.now_secs);
            &default_client
        }
    };
    let (workspace, raw_sample) =
        wallet::collect(cookies_val, requested, client, env.now_secs).await?;
    let expected_identity = json!({
        "kind": WALLET_KIND,
        "key": sha256_hex(workspace.as_bytes())
    });
    let expected_id = format!(
        "plan-opencode-go-console-mac-{}",
        &sha256_hex(workspace.as_bytes())[..12]
    );
    if Some(workspace.as_str()) != requested
        || candidate.get("identity") != Some(&expected_identity)
        || raw_sample.get("id").and_then(Value::as_str) != Some(expected_id.as_str())
    {
        return Ok(json!({ "sample": null, "failureCode": "identity_mismatch" }));
    }
    let failure = raw_sample.get("_usageFailure").cloned();
    let mut sample = wallet::public_sample(&raw_sample);
    let host_label = platform_label(platform).unwrap_or("Ubuntu");
    sample["platform"] = json!(platform);
    sample["source"] = json!(format!(
        "Authenticated OpenCode console workspace on {host_label}"
    ));
    let mut result = json!({ "sample": sample, "failureCode": null });
    if let Some(f) = failure.as_ref().and_then(Value::as_object)
        && f.get("code").and_then(Value::as_str) == Some("rate_limited")
    {
        result["failureCode"] = json!("rate_limited");
        if let Some(retry) = f
            .get("retryAfterSeconds")
            .and_then(Value::as_f64)
            .filter(|r| r.is_finite())
        {
            result["retryAfterSeconds"] = json!(retry.clamp(0.0, 86_400.0));
        }
    }
    Ok(result)
}

/// Collect usage for one freshly inventoried private candidate.
pub async fn collect(
    candidate: &Value,
    home: &Path,
    platform: &str,
    ccs_dir: Option<&Path>,
) -> Value {
    collect_with(candidate, home, platform, ccs_dir, &SpecialEnv::default()).await
}

/// Collect usage for one private candidate with explicit test/transport overrides.
pub async fn collect_with(
    candidate: &Value,
    home: &Path,
    platform: &str,
    ccs_dir: Option<&Path>,
    env: &SpecialEnv<'_>,
) -> Value {
    let Some(provider_str) = candidate.get("_provider").and_then(Value::as_str) else {
        return json!({ "sample": null, "failureCode": "unavailable" });
    };
    let Some(provider_id) = parse_special_provider(provider_str) else {
        return json!({ "sample": null, "failureCode": "unavailable" });
    };
    if platform_label(platform).is_none() {
        return json!({ "sample": null, "failureCode": "unavailable" });
    }
    let result = match provider_id {
        ProviderId::Antigravity => {
            match collect_antigravity(candidate, home, platform, env).await {
                Ok(v) => v,
                Err(AgyCollectError::NeedsSignIn) => {
                    return json!({ "sample": null, "failureCode": "needs_sign_in" });
                }
                Err(AgyCollectError::NoQuota) => {
                    return json!({ "sample": null, "failureCode": "inactive_subscription" });
                }
                Err(AgyCollectError::Unavailable) => {
                    return json!({ "sample": null, "failureCode": "provider_error" });
                }
            }
        }
        ProviderId::OpencodeWallet => match collect_wallet(candidate, platform, env).await {
            Ok(v) => v,
            Err(err) => {
                if err.code == "rate_limited" {
                    let mut out = json!({ "sample": null, "failureCode": "rate_limited" });
                    if let Some(retry) = err.retry_after_seconds.filter(|r| r.is_finite()) {
                        out["retryAfterSeconds"] = json!(retry.clamp(0.0, 86_400.0));
                    }
                    return out;
                }
                let failure = match err.code {
                    "needs_sign_in" | "no_browser_cookie" => "needs_sign_in",
                    "workspace_mismatch" => "identity_mismatch",
                    _ => "provider_error",
                };
                return json!({ "sample": null, "failureCode": failure });
            }
        },
        _ => return json!({ "sample": null, "failureCode": "unavailable" }),
    };

    if !result["sample"].is_null() {
        if let Some(hook) = env.post_collect_hook {
            hook();
        }
        let current_inv = inventory_with(provider_str, home, platform, ccs_dir, env);
        let unchanged = current_inv.candidates.iter().any(|current| {
            current.get("locator") == candidate.get("locator")
                && current.get("identity") == candidate.get("identity")
                && current.get("revision") == candidate.get("revision")
        });
        let unreadable = current_inv.read_failures > 0;
        if !unchanged && unreadable {
            let mut failed = json!({ "sample": null, "failureCode": "unavailable" });
            if result.get("failureCode").and_then(Value::as_str) == Some("rate_limited") {
                failed["failureCode"] = json!("rate_limited");
                if let Some(retry) = result
                    .get("retryAfterSeconds")
                    .and_then(Value::as_f64)
                    .filter(|r| r.is_finite())
                {
                    failed["retryAfterSeconds"] = json!(retry.clamp(0.0, 86_400.0));
                }
            }
            return failed;
        }
        if !unchanged {
            let mut failed = json!({ "sample": null, "failureCode": "source_changed" });
            if result.get("failureCode").and_then(Value::as_str) == Some("rate_limited") {
                failed["rateLimited"] = json!(true);
                if let Some(retry) = result
                    .get("retryAfterSeconds")
                    .and_then(Value::as_f64)
                    .filter(|r| r.is_finite())
                {
                    failed["retryAfterSeconds"] = json!(retry.clamp(0.0, 86_400.0));
                }
            }
            return failed;
        }
    }
    result
}
