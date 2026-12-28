//! Step-3 Codex reset host (`aac-agent --codex-reset`) and shared sanitized temp-home helpers.
//!
//! Runs on the computer that holds the T3 Codex logins and the `codex` CLI (the Ubuntu VM when
//! the dashboard runs off-host in Unraid with `AAC_DASHBOARD_COMPUTER=none`). Every token stays
//! on this computer: only non-secret identity bindings, public snapshots, and fixed reason codes
//! cross stdin/stdout.
use crate::failover::{ToolCodexLogin, ToolLogin, codex_tool_login};
use crate::private_home::{
    ensure_owned_dir, ensure_owner_private_dir, is_owned_real_dir, is_owner_private_dir,
    reclaim_left_homes,
};
use aac_status::reset::{Grant, Identity};
use serde_json::{Value, json};
use std::{
    ffi::OsStr,
    io::{Read, Write},
    path::{Path, PathBuf},
};

/// No usable pinned T3 login for this profile: no pin, no tool-owned login with the pinned
/// identity, or the logins could not be listed. The saved copy is never a fallback.
pub const STEP3_NO_LOGIN: &str = "step3-reset-unavailable";
/// The pinned login would be renewed by the Codex process a reset read starts, or its current
/// access token was rejected by the provider without refresh.
pub const STEP3_RENEWAL_DUE: &str = "step3-reset-renewal-due";

const RENEWAL_MARGIN_MS: i64 = 15 * 60 * 1000;
const RENEWAL_AGE_MS: i64 = 7 * 24 * 60 * 60 * 1000;
pub(crate) const SANITIZED_HOME_PREFIX: &str = "aac-codex-reset-";
const MAX_STDIN_BYTES: usize = 2 * 1024 * 1024;

type Res<T> = Result<T, &'static str>;

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

pub(crate) fn jwt_payload(token: &str) -> Option<Value> {
    let parts: Vec<&str> = token.split('.').collect();
    let segment = |part: &str| {
        !part.is_empty()
            && part.len() % 4 != 1
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    };
    if parts.len() != 3 || !parts.iter().all(|p| segment(p)) {
        return None;
    }
    let engine = base64::engine::GeneralPurpose::new(
        &base64::alphabet::URL_SAFE,
        base64::engine::GeneralPurposeConfig::new()
            .with_decode_allow_trailing_bits(true)
            .with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent),
    );
    let decode = |part: &str| -> Option<Value> {
        use base64::Engine;
        let bytes = engine.decode(part).ok()?;
        serde_json::from_str(&String::from_utf8_lossy(&bytes)).ok()
    };
    decode(parts[0])?.as_object()?;
    decode(parts[1]).filter(Value::is_object)
}

/// True when Codex has no reason to renew this captured snapshot now: an access token valid for
/// more than the margin and a last renewal (`last_refresh`) younger than the age limit.
pub fn needs_no_renewal(login: &ToolCodexLogin, now_ms: i64) -> bool {
    let expires = jwt_payload(login.access_token())
        .and_then(|claims| claims["exp"].as_i64())
        .and_then(|seconds| seconds.checked_mul(1000));
    let renewed = login
        .last_refresh
        .as_deref()
        .and_then(|text| chrono::DateTime::parse_from_rfc3339(text).ok())
        .map(|at| at.timestamp_millis());
    matches!((expires, renewed), (Some(expires), Some(renewed))
        if expires > now_ms.saturating_add(RENEWAL_MARGIN_MS)
            && renewed <= now_ms.saturating_add(60_000)
            && now_ms.saturating_sub(renewed) < RENEWAL_AGE_MS)
}

/// Deterministic sanitized `auth.json` bytes for a private temp `CODEX_HOME`: keeps only what
/// Codex needs to authenticate with the verified current access token (`chatgptAuthTokens` mode,
/// empty `refresh_token`, no OAuth provenance or persistence metadata). Codex therefore cannot
/// invoke an OAuth refresh or write back to T3's live login.
pub fn sanitized_auth_bytes(login: &ToolCodexLogin) -> Res<Vec<u8>> {
    let last_refresh = login.last_refresh.as_deref().ok_or(STEP3_RENEWAL_DUE)?;
    let doc = json!({
        "auth_mode": "chatgptAuthTokens",
        "OPENAI_API_KEY": Value::Null,
        "tokens": {
            "id_token": login.id_token(),
            "access_token": login.access_token(),
            "refresh_token": "",
            "account_id": login.account,
        },
        "last_refresh": last_refresh,
    });
    serde_json::to_vec(&doc).map_err(|_| "unsafe-profile")
}

/// Stable 12-hex-digit tag binding a runtime temp subdirectory to one canonical `ccs` root so
/// reclamation never touches another AAC instance's live homes.
pub fn root_tag(ccs: &Path) -> String {
    let canonical = std::fs::canonicalize(ccs).unwrap_or_else(|_| ccs.to_path_buf());
    #[cfg(unix)]
    let bytes = {
        use std::os::unix::ffi::OsStrExt;
        canonical.as_os_str().as_bytes().to_vec()
    };
    #[cfg(not(unix))]
    let bytes = canonical.to_string_lossy().as_bytes().to_vec();
    aac_core::sha256_hex(&bytes)[..12].to_owned()
}

pub(crate) fn sanitized_codex_parent(
    ccs: &Path,
    home: Option<&Path>,
    runtime_dir: Option<&Path>,
) -> Res<PathBuf> {
    let tag = root_tag(ccs);
    if let Some(rt) = runtime_dir
        && rt.is_absolute()
        && is_owner_private_dir(rt)
    {
        let candidate = rt.join(format!("aac-reset-codex-{tag}"));
        if ensure_owner_private_dir(&candidate).is_ok() {
            return Ok(candidate);
        }
    }
    if ensure_owned_dir(ccs).is_ok() {
        let run = ccs.join("run");
        if ensure_owner_private_dir(&run).is_ok() {
            let fallback = run.join("reset-codex");
            if ensure_owner_private_dir(&fallback).is_ok() {
                return Ok(fallback);
            }
        }
    }
    if let Some(home) = home
        && home.is_absolute()
    {
        let cache = home.join(".cache");
        if ensure_owned_dir(&cache).is_ok() {
            let aac_cache = cache.join("ai-account-center");
            if ensure_owned_dir(&aac_cache).is_ok() {
                let fallback = aac_cache.join(format!("reset-codex-{tag}"));
                if ensure_owner_private_dir(&fallback).is_ok() {
                    return Ok(fallback);
                }
            }
        }
    }
    Err("unsafe-profile")
}

fn candidate_parents(ccs: &Path, home: Option<&Path>, runtime_dir: Option<&Path>) -> Vec<PathBuf> {
    let tag = root_tag(ccs);
    let mut parents = Vec::with_capacity(3);
    if let Some(rt) = runtime_dir
        && rt.is_absolute()
        && is_owner_private_dir(rt)
    {
        parents.push(rt.join(format!("aac-reset-codex-{tag}")));
    }
    if is_owner_private_dir(&ccs.join("run")) {
        parents.push(ccs.join("run").join("reset-codex"));
    }
    if let Some(home) = home
        && home.is_absolute()
    {
        let cache = home.join(".cache").join("ai-account-center");
        if is_owned_real_dir(&cache) {
            parents.push(cache.join(format!("reset-codex-{tag}")));
        }
    }
    parents
}

fn reclaim_in_parents(parents: Vec<PathBuf>) {
    for parent in parents {
        reclaim_left_homes(&parent, SANITIZED_HOME_PREFIX, |_| {});
    }
}

/// Securely reclaim orphaned `aac-codex-reset-*` directories left behind by a SIGKILLed reset
/// service or SSH agent, strictly scoped to this `ccs` root's own owner-private runtime
/// directories and preserving any live owning PID's temp home.
pub fn reclaim_orphaned_codex_homes(ccs: &Path, runtime_dir: Option<&Path>) {
    reclaim_in_parents(candidate_parents(ccs, None, runtime_dir));
}

/// Concurrent-safe reclamation for short-lived `aac-agent --codex-reset` invocations: deletes
/// `aac-codex-reset-<pid>-*` directories whose owning PID is confirmed dead (or past the stale
/// bound), without ever touching a live sibling invocation's temp home, symlinks, or loose dirs.
pub fn reclaim_orphaned_codex_homes_live_safe(
    ccs: &Path,
    home: Option<&Path>,
    runtime_dir: Option<&Path>,
) {
    reclaim_in_parents(candidate_parents(ccs, home, runtime_dir));
}

/// Private (0700) temporary `CODEX_HOME` containing only a sanitized `auth.json` and a file-store
/// `config.toml`, placed inside an owner-only runtime directory. Deleted automatically on drop in
/// every exit path (normal return, error, unwind) and reclaimed on startup / next run if SIGKILLed.
pub struct SanitizedCodexHome {
    dir: tempfile::TempDir,
}

impl SanitizedCodexHome {
    /// Create a sanitized temp home under `$XDG_RUNTIME_DIR/aac-reset-codex-<tag>` or
    /// `<ccs>/run/reset-codex`.
    pub fn create(ccs: &Path, runtime_dir: Option<&Path>, auth_bytes: &[u8]) -> Res<Self> {
        Self::create_with_home(ccs, None, runtime_dir, auth_bytes)
    }

    /// Create a sanitized temp home with an additional owner-private cache fallback under `home`
    /// for remote T3 hosts whose `<ccs>/run` may not exist or be `0700`.
    pub fn create_with_home(
        ccs: &Path,
        home: Option<&Path>,
        runtime_dir: Option<&Path>,
        auth_bytes: &[u8],
    ) -> Res<Self> {
        let parent = sanitized_codex_parent(ccs, home, runtime_dir)?;
        let prefix = format!("{SANITIZED_HOME_PREFIX}{}-", std::process::id());
        let dir = tempfile::Builder::new()
            .prefix(&prefix)
            .tempdir_in(&parent)
            .map_err(|_| "unsafe-profile")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700))
                .map_err(|_| "unsafe-profile")?;
        }
        let auth_text = std::str::from_utf8(auth_bytes).map_err(|_| "unsafe-profile")?;
        aac_files::share::write_atomically(dir.path(), "auth.json", auth_text, 0o600)
            .map_err(|_| "unsafe-profile")?;
        aac_files::share::write_atomically(
            dir.path(),
            "config.toml",
            "cli_auth_credentials_store = \"file\"\n",
            0o600,
        )
        .map_err(|_| "unsafe-profile")?;
        Ok(Self { dir })
    }

    /// Directory path of this temporary `CODEX_HOME`.
    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    /// UTF-8 directory path of this temporary `CODEX_HOME`.
    pub fn path_str(&self) -> Res<&str> {
        self.dir.path().to_str().ok_or("unsafe-profile")
    }

    /// Leak the temp dir on disk (used only to simulate a SIGKILLed process in tests).
    pub fn into_kept_path(self) -> PathBuf {
        self.dir.keep()
    }
}

pub(crate) fn is_executable_file(candidate: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(candidate) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        CString::new(candidate.as_os_str().as_bytes()).is_ok_and(|path| {
            #[allow(unsafe_code)]
            let ok = unsafe { libc::access(path.as_ptr(), libc::X_OK) } == 0;
            ok
        })
    }
    #[cfg(not(unix))]
    {
        true
    }
}

const CODEX_EXE: &str = if cfg!(windows) { "codex.exe" } else { "codex" };

pub(crate) fn resolve_codex_binary(home: &Path, path_env: Option<&OsStr>) -> PathBuf {
    installed_codex(home, path_env).unwrap_or_else(|| PathBuf::from(CODEX_EXE))
}

pub(crate) fn installed_codex(home: &Path, path_env: Option<&OsStr>) -> Option<PathBuf> {
    let searched = path_env
        .into_iter()
        .flat_map(std::env::split_paths)
        .filter(|dir| dir.is_absolute());
    let fallbacks = [
        home.join(".local").join("bin"),
        home.join(".bun").join("bin"),
        PathBuf::from("/usr/local/bin"),
    ];
    searched
        .chain(fallbacks)
        .map(|dir| dir.join(CODEX_EXE))
        .find(|candidate| is_executable_file(candidate))
}

fn valid_hex64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn valid_profile(name: &str) -> bool {
    let b = name.as_bytes();
    !name.is_empty()
        && name.len() <= 64
        && name != "default"
        && name != "current"
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

fn valid_email(email: &str) -> bool {
    (3..=254).contains(&email.len())
        && email.contains('@')
        && email.bytes().all(|b| b.is_ascii_graphic())
}

fn valid_account_id(value: &str) -> bool {
    !value.is_empty() && value.len() <= 512 && value.bytes().all(|b| (0x21..=0x7e).contains(&b))
}

fn unavailable(reason: &'static str) -> Value {
    json!({"unavailable": true, "reason": reason})
}

fn not_sent(reason: &'static str) -> Value {
    json!({"outcome": "not-sent", "reason": reason})
}

/// Handle one step-3 Codex reset request against an explicit `home`, `runtime_dir`, `path_env`,
/// and clock (used by `handle_request` and offline integration fixtures).
pub fn handle_request_at(
    request: &Value,
    home: &Path,
    runtime_dir: Option<&Path>,
    path_env: Option<&OsStr>,
    now: i64,
) -> Value {
    let Some(obj) = request.as_object() else {
        return unavailable("shape");
    };
    let Some(action) = obj.get("action").and_then(Value::as_str) else {
        return unavailable("shape");
    };
    let allowed: &[&str] = match action {
        "capture" => &["action", "pinIdentity", "pinEmail", "profile", "host"],
        "read" => &[
            "action",
            "pinIdentity",
            "pinEmail",
            "expectedAccount",
            "expectedAuthBinding",
            "profile",
            "host",
        ],
        "send" => &[
            "action",
            "pinIdentity",
            "pinEmail",
            "expectedAccount",
            "profile",
            "host",
            "write",
            "beforeGrants",
        ],
        _ => return unavailable("shape"),
    };
    if obj.keys().any(|k| !allowed.contains(&k.as_str())) {
        return unavailable("shape");
    }
    let Some(pin_identity) = obj
        .get("pinIdentity")
        .and_then(Value::as_str)
        .filter(|v| valid_hex64(v))
    else {
        return unavailable("shape");
    };
    let Some(pin_email) = obj
        .get("pinEmail")
        .and_then(Value::as_str)
        .filter(|v| valid_email(v))
    else {
        return unavailable("shape");
    };
    let Some(profile) = obj
        .get("profile")
        .and_then(Value::as_str)
        .filter(|v| valid_profile(v))
    else {
        return unavailable("shape");
    };
    let Some(host) = obj
        .get("host")
        .and_then(Value::as_str)
        .filter(|v| aac_files::login_rollback::valid_name(v))
    else {
        return unavailable("shape");
    };

    let send_inputs = if action == "send" {
        let Some(expected_account) = obj
            .get("expectedAccount")
            .and_then(Value::as_str)
            .filter(|v| valid_account_id(v))
        else {
            return unavailable("shape");
        };
        let Some(write) = obj.get("write").filter(|v| v.is_object()) else {
            return unavailable("shape");
        };
        let Some(raw_grants) = obj.get("beforeGrants").filter(|v| v.is_array()) else {
            return unavailable("shape");
        };
        let Ok(before_grants) = serde_json::from_value::<Vec<Grant>>(raw_grants.clone()) else {
            return unavailable("shape");
        };
        Some((expected_account, write, before_grants))
    } else {
        None
    };

    let refuse_pre = |reason: &'static str| {
        if action == "send" {
            not_sent(reason)
        } else {
            unavailable(reason)
        }
    };

    if !home.is_absolute() {
        return refuse_pre(STEP3_NO_LOGIN);
    }
    let ccs = home.join(".ccs");
    reclaim_orphaned_codex_homes_live_safe(&ccs, Some(home), runtime_dir);

    let ToolLogin::Found(login) = codex_tool_login(home, &ccs, pin_identity) else {
        return refuse_pre(STEP3_NO_LOGIN);
    };
    if !login.email.eq_ignore_ascii_case(pin_email) {
        return refuse_pre("identity-changed");
    }

    match action {
        "capture" => {
            if !needs_no_renewal(&login, now) {
                return unavailable(STEP3_RENEWAL_DUE);
            }
            let sanitized = match sanitized_auth_bytes(&login) {
                Ok(bytes) => bytes,
                Err(code) => return unavailable(code),
            };
            let auth_binding = aac_core::sha256_hex(&sanitized);
            json!({
                "account": login.account,
                "email": login.email,
                "authBinding": auth_binding,
                "observedAtMs": now,
            })
        }
        "read" => {
            let Some(expected_account) = obj
                .get("expectedAccount")
                .and_then(Value::as_str)
                .filter(|v| valid_account_id(v))
            else {
                return unavailable("shape");
            };
            let Some(expected_binding) = obj
                .get("expectedAuthBinding")
                .and_then(Value::as_str)
                .filter(|v| valid_hex64(v))
            else {
                return unavailable("shape");
            };
            if login.account != expected_account {
                return unavailable("identity-changed");
            }
            if !needs_no_renewal(&login, now) {
                return unavailable(STEP3_RENEWAL_DUE);
            }
            let sanitized = match sanitized_auth_bytes(&login) {
                Ok(bytes) => bytes,
                Err(code) => return unavailable(code),
            };
            let auth_binding = aac_core::sha256_hex(&sanitized);
            if auth_binding != expected_binding {
                return unavailable("stale-inventory");
            }
            let temp = match SanitizedCodexHome::create_with_home(
                &ccs,
                Some(home),
                runtime_dir,
                &sanitized,
            ) {
                Ok(temp) => temp,
                Err(code) => return unavailable(code),
            };
            let temp_path = match temp.path_str() {
                Ok(path) => path,
                Err(code) => return unavailable(code),
            };
            let binary = resolve_codex_binary(home, path_env);
            let snapshot = match aac_status::reset_source::codex_isolated_read_remote_with_binary(
                temp_path,
                expected_account,
                profile,
                host,
                &binary,
            ) {
                Ok(snapshot) => snapshot,
                Err("signed-out") => return unavailable(STEP3_RENEWAL_DUE),
                Err(code) => return unavailable(code),
            };
            if !snapshot["accountLabel"]
                .as_str()
                .is_some_and(|label| label.eq_ignore_ascii_case(pin_email))
            {
                return unavailable("identity-changed");
            }
            json!({
                "snapshot": snapshot,
                "authBinding": auth_binding,
            })
        }
        "send" => {
            let Some((expected_account, write, before_grants)) = send_inputs else {
                return unavailable("shape");
            };
            let expected_identity = Identity {
                provider: "codex".into(),
                account: expected_account.to_owned(),
                organization: String::new(),
                profile: profile.to_owned(),
                host: host.to_owned(),
            };
            if login.account != expected_account
                || write["identity"] != json!(&expected_identity)
                || write["method"] != "account/rateLimitResetCredit/consume"
            {
                return not_sent("identity-changed");
            }
            if !needs_no_renewal(&login, now) {
                return not_sent(STEP3_RENEWAL_DUE);
            }
            let sanitized = match sanitized_auth_bytes(&login) {
                Ok(bytes) => bytes,
                Err(code) => return not_sent(code),
            };
            let auth_binding = aac_core::sha256_hex(&sanitized);
            let Some(expected_source_binding) = write
                .get("sourceBinding")
                .and_then(Value::as_str)
                .filter(|v| valid_hex64(v))
            else {
                return not_sent("identity-changed");
            };
            let computed = match aac_status::reset_source::source_binding_for_auth_binding(
                &auth_binding,
                &expected_identity,
                &before_grants,
            ) {
                Ok(state) => state,
                Err(_) => return not_sent("identity-changed"),
            };
            if computed != expected_source_binding {
                return not_sent("identity-changed");
            }
            let temp = match SanitizedCodexHome::create_with_home(
                &ccs,
                Some(home),
                runtime_dir,
                &sanitized,
            ) {
                Ok(temp) => temp,
                Err(code) => return not_sent(code),
            };
            let temp_path = match temp.path_str() {
                Ok(path) => path,
                Err(code) => return not_sent(code),
            };
            let binary = resolve_codex_binary(home, path_env);
            match aac_status::reset_source::codex_isolated_send_with_binary(
                temp_path,
                expected_account,
                profile,
                host,
                write,
                &binary,
            ) {
                Ok(value) if value["outcome"] == "not-sent" => unavailable("app-server-shape"),
                Ok(value) => json!({"result": value}),
                Err(aac_status::reset_source::CodexSendError {
                    phase: aac_status::reset_source::CodexSendPhase::BeforeConsume,
                    code,
                }) => not_sent(if code == "signed-out" {
                    STEP3_RENEWAL_DUE
                } else {
                    code
                }),
                Err(aac_status::reset_source::CodexSendError {
                    phase: aac_status::reset_source::CodexSendPhase::ConsumeDispatched,
                    code,
                }) => unavailable(code),
            }
        }
        _ => unavailable("shape"),
    }
}

/// Handle one step-3 Codex reset request using this process's `HOME`, `XDG_RUNTIME_DIR`, and `PATH`.
pub fn handle_request(request: &Value) -> Value {
    let Some(home) = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    else {
        return unavailable(STEP3_NO_LOGIN);
    };
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
    let path_env = std::env::var_os("PATH");
    handle_request_at(
        request,
        &home,
        runtime_dir.as_deref(),
        path_env.as_deref(),
        now_ms(),
    )
}

/// `aac-agent --codex-reset`: one bounded JSON request on stdin (`{"request": {...}}`), one JSON
/// answer on stdout. Exit 0 unless framing or stdio failed; every refusal is an answer.
pub fn stdio() -> i32 {
    let mut bytes = Vec::new();
    let limit = (MAX_STDIN_BYTES as u64).saturating_add(1);
    if std::io::stdin()
        .lock()
        .take(limit)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() > MAX_STDIN_BYTES
    {
        return 1;
    }
    let Ok(payload) = serde_json::from_slice::<Value>(&bytes) else {
        return 1;
    };
    let answer = handle_request(&payload["request"]);
    let Ok(mut out) = serde_json::to_vec(&answer) else {
        return 1;
    };
    out.push(b'\n');
    let mut stdout = std::io::stdout().lock();
    if stdout.write_all(&out).is_err() || stdout.flush().is_err() {
        return 1;
    }
    0
}
