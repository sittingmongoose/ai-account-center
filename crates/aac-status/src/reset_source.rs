//! Profile-bound, short-lived Codex app-server transport. No HTTPS consume guess.
//! Protocol evidence: local t3code-ref generated V2 schema (creditId is mandatory here).
use crate::reset::{Grant, Identity, Result, Snapshot, Store};
use aac_files::read::{self as files, ReadPolicy};
use base64::Engine;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};
fn hash(s: &[u8]) -> String {
    Sha256::digest(s).iter().map(|byte| format!("{byte:02x}")).collect()
}
struct Rpc {
    child: Child,
    rx: mpsc::Receiver<Vec<u8>>,
    deadline: Instant,
    next: u64,
}
impl Drop for Rpc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
/// Non-auth environment variables forwarded to a step-3 isolated Codex child. Everything else
/// (including workload identity `OPENAI_FEDERATION_*` / `OPENAI_IDENTITY_*` / `OPENAI_SPIFFE_*` /
/// `SPIFFE_*`, ambient `OPENAI_*` / `CODEX_*` / `AWS_*`, `XDG_*`, and `CCS_*`) is cleared.
const ISOLATED_ENV_ALLOWLIST: &[&str] = &[
    "PATH",
    "USER",
    "LOGNAME",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TZ",
    "TMPDIR",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "no_proxy",
    #[cfg(windows)]
    "SYSTEMROOT",
    #[cfg(windows)]
    "WINDIR",
];

impl Rpc {
    fn start(home: &str, binary: &Path, isolated_env: bool) -> Result<Self> {
        let mut cmd = Command::new(binary);
        cmd.arg("app-server");
        if isolated_env {
            cmd.env_clear();
            for name in ISOLATED_ENV_ALLOWLIST {
                if let Some(value) = std::env::var_os(name) {
                    cmd.env(name, value);
                }
            }
            cmd.env("HOME", home).env("CODEX_HOME", home);
        } else {
            cmd.env("CODEX_HOME", home);
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "app-server-unavailable")?;
        let out = child.stdout.take().ok_or("app-server-unavailable")?;
        let (tx, rx) = mpsc::sync_channel(4);
        std::thread::spawn(move || {
            let mut reader = BufReader::new(out);
            loop {
                let mut buf = vec![];
                let result = reader.by_ref().take(2 * 1024 * 1024 + 1).read_until(b'\n', &mut buf);
                if result.is_err() || buf.is_empty() || buf.len() > 2 * 1024 * 1024 {
                    break;
                }
                if tx.send(buf).is_err() {
                    break;
                }
            }
        });
        let mut rpc = Self {
            child,
            rx,
            deadline: Instant::now() + Duration::from_secs(20),
            next: 0,
        };
        rpc.call("initialize",json!({"clientInfo":{"name":"ai_account_center","version":"8.10.0"},"capabilities":{"experimentalApi":true}}))?;
        rpc.send(json!({"method":"initialized"}))?;
        Ok(rpc)
    }
    fn send(&mut self, v: Value) -> Result<()> {
        let input = self.child.stdin.as_mut().ok_or("app-server-unavailable")?;
        writeln!(input, "{v}").map_err(|_| "app-server-unavailable")?;
        input.flush().map_err(|_| "app-server-unavailable")
    }
    fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.call_with_auth_errors(method, params, false)
    }
    fn call_with_auth_errors(&mut self, method: &str, params: Value, map_unauthorized: bool) -> Result<Value> {
        self.next += 1;
        let id = self.next;
        self.send(json!({"id":id,"method":method,"params":params}))?;
        let mut bytes = 0;
        loop {
            let left = self
                .deadline
                .checked_duration_since(Instant::now())
                .ok_or("app-server-timeout")?;
            let line = self.rx.recv_timeout(left).map_err(|_| "app-server-timeout")?;
            bytes += line.len();
            if bytes > 2 * 1024 * 1024 {
                return Err("app-server-limit");
            }
            let v: Value = serde_json::from_slice(&line).map_err(|_| "app-server-shape")?;
            if v["id"] == id {
                if !v["error"].is_null() {
                    if map_unauthorized && is_unauthorized_rpc_error(&v["error"]) {
                        return Err("signed-out");
                    }
                    return Err("app-server-error");
                }
                return Ok(v["result"].clone());
            }
        }
    }
}
/// Fixed-code classification of unauthorized/401 JSON-RPC errors on read RPCs (`account/read` and
/// `account/rateLimits/read`). Raw error messages never cross the boundary.
fn is_unauthorized_rpc_error(error: &Value) -> bool {
    let Some(msg) = error["message"].as_str() else {
        return false;
    };
    let lower = msg.to_ascii_lowercase();
    lower.contains("unauthorized")
        || lower.contains("(401)")
        || lower.contains("status 401")
        || lower.contains("http 401")
        || lower.contains("authentication required")
        || lower.contains("could not be refreshed")
}
/// The saved login: a regular file of at most 1 MiB, never a link (L2 one file policy).
const AUTH_POLICY: ReadPolicy<'static> = ReadPolicy::capped(1024 * 1024);

/// The saved login's bytes through the one hardened read (L2): a link, FIFO or other file swapped
/// in after the check is never opened or followed. Missing or unreadable is `signed-out`; a link,
/// a non-file or an oversized file is `unsafe-profile`, as before. A file replaced between its check
/// and its open (Codex rewrites it on refresh) is read again; one that keeps changing is unproved.
fn auth_bytes(path: &Path) -> Result<Vec<u8>> {
    let mut outcome = files::Read::Unproved;
    for _ in 0..3 {
        outcome = files::read(path, &AUTH_POLICY);
        if !matches!(outcome, files::Read::Unproved) {
            break;
        }
    }
    match outcome {
        files::Read::Bytes(raw, _) => Ok(raw),
        files::Read::Absent | files::Read::Unreadable(_) | files::Read::ChainUnreadable(_) => Err("signed-out"),
        files::Read::Link
        | files::Read::Directory
        | files::Read::NotRegular
        | files::Read::TooLarge
        | files::Read::Foreign
        | files::Read::BadMode
        | files::Read::Unproved => Err("unsafe-profile"),
    }
}
fn auth(home: &str) -> Result<(String, String, String)> {
    let raw = auth_bytes(&Path::new(home).join("auth.json"))?;
    let v: Value = serde_json::from_slice(&raw).map_err(|_| "signed-out")?;
    let token = v["tokens"]["id_token"].as_str().ok_or("signed-out")?;
    let body = token.split('.').nth(1).ok_or("signed-out")?;
    let body = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(body)
        .map_err(|_| "signed-out")?;
    let claims: Value = serde_json::from_slice(&body).map_err(|_| "signed-out")?;
    let account = claims["https://api.openai.com/auth"]["chatgpt_account_id"]
        .as_str()
        .ok_or("signed-out")?;
    if v["tokens"]["account_id"].as_str() != Some(account) {
        return Err("identity-changed");
    }
    let email = claims["email"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            claims["https://api.openai.com/profile"]["email"]
                .as_str()
                .filter(|s| !s.is_empty())
        })
        .ok_or("signed-out")?;
    Ok((account.to_owned(), email.to_owned(), hash(&raw)))
}
/// Deterministic `sourceBinding` digest over an auth-file digest, identity and grant list.
pub fn source_binding_for_auth_binding(auth_binding: &str, identity: &Identity, grants: &[Grant]) -> Result<String> {
    Ok(hash(
        serde_json::to_string(&json!([auth_binding, identity, grants]))
            .map_err(|_| "shape")?
            .as_bytes(),
    ))
}

/// Verify that `raw_auth` produces the exact `sourceBinding` committed on the reserved `attempt`
/// BEFORE launching Codex. Returns `Ok(false)` when the attempt row is missing or any binding
/// component differs.
pub fn attempt_matches_auth_bytes(
    db_path: &Path,
    account: &str,
    attempt: &str,
    raw_auth: &[u8],
    expected_source_binding: &str,
) -> Result<bool> {
    let store = Store::open(db_path)?;
    let Some(before) = store.attempt_snapshot(account, attempt)? else {
        return Ok(false);
    };
    if before.source_binding != expected_source_binding {
        return Ok(false);
    }
    let binding = hash(raw_auth);
    let state = source_binding_for_auth_binding(&binding, &before.identity, &before.grants)?;
    Ok(state == expected_source_binding)
}
/// Production caller supplies a manifest-resolved exact local home; never a request path.
pub fn codex(home: &str, profile: &str, host: &str, write: Option<&Value>) -> Result<Value> {
    codex_with_binary(home, profile, host, write, Path::new("codex"))
}

pub struct ReadContext<'a> {
    pub db_path: &'a Path,
    pub route_account: &'a str,
}

fn observed_now() -> Result<i64> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| "clock")?
        .as_millis()
        .try_into()
        .map_err(|_| "clock")
}

struct CodexTarget<'a> {
    home: &'a str,
    expected_account: Option<&'a str>,
    profile: &'a str,
    host: &'a str,
    binary: &'a Path,
    isolated_env: bool,
}

/// Offline fixtures supply their own executable; the Node ABI never accepts one.
/// Unticketed transport reads cannot establish Store inventory authority.
pub fn codex_with_binary(home: &str, profile: &str, host: &str, write: Option<&Value>, binary: &Path) -> Result<Value> {
    codex_inner(
        CodexTarget {
            home,
            expected_account: None,
            profile,
            host,
            binary,
            isolated_env: false,
        },
        write,
        None,
    )
}

/// The production capture boundary also serves fake-process source regressions.
pub fn codex_read_with_binary(
    home: &str,
    profile: &str,
    host: &str,
    binary: &Path,
    context: &ReadContext<'_>,
) -> Result<Value> {
    codex_inner(
        CodexTarget {
            home,
            expected_account: None,
            profile,
            host,
            binary,
            isolated_env: false,
        },
        None,
        Some(context),
    )
}

/// Ticketed read pinned to `expected_account` BEFORE Codex launches or any route binding commits.
pub fn codex_read_for_account_with_binary(
    home: &str,
    expected_account: &str,
    profile: &str,
    host: &str,
    binary: &Path,
    context: &ReadContext<'_>,
) -> Result<Value> {
    codex_inner(
        CodexTarget {
            home,
            expected_account: Some(expected_account),
            profile,
            host,
            binary,
            isolated_env: false,
        },
        None,
        Some(context),
    )
}

/// Ticketed read for a step-3 sanitized temporary home: pins `expected_account` before launch
/// and starts Codex with an explicit minimal non-auth environment.
pub fn codex_isolated_read_with_binary(
    home: &str,
    expected_account: &str,
    profile: &str,
    host: &str,
    binary: &Path,
    context: &ReadContext<'_>,
) -> Result<Value> {
    if expected_account.is_empty() {
        return Err("identity-unconfirmed");
    }
    let result = codex_inner(
        CodexTarget {
            home,
            expected_account: Some(expected_account),
            profile,
            host,
            binary,
            isolated_env: true,
        },
        None,
        Some(context),
    )?;
    if result["identity"]["account"] != expected_account {
        return Err("identity-changed");
    }
    Ok(result)
}

/// Isolated step-3 Codex read for a remote agent host where the reset ledger lives on the
/// dashboard (the dashboard captures the identity & allocates `read_ticket` around this call).
/// Pins `expected_account` before launch and starts Codex with an explicit minimal non-auth env.
pub fn codex_isolated_read_remote_with_binary(
    home: &str,
    expected_account: &str,
    profile: &str,
    host: &str,
    binary: &Path,
) -> Result<Value> {
    if expected_account.is_empty() {
        return Err("identity-unconfirmed");
    }
    let result = codex_inner(
        CodexTarget {
            home,
            expected_account: Some(expected_account),
            profile,
            host,
            binary,
            isolated_env: true,
        },
        None,
        None,
    )?;
    if result["identity"]["account"] != expected_account {
        return Err("identity-changed");
    }
    Ok(result)
}

/// Execution phase when a Codex reset send fails.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodexSendPhase {
    /// Failed strictly before `account/rateLimitResetCredit/consume` was sent (proven no-send).
    BeforeConsume,
    /// Failed once `account/rateLimitResetCredit/consume` may have gone out (must stay ambiguous).
    ConsumeDispatched,
}

/// Typed failure from a Codex reset send carrying whether consume could have gone out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CodexSendError {
    pub phase: CodexSendPhase,
    pub code: &'static str,
}

/// Approved consume for a step-3 sanitized temporary home: verifies `expected_account` and
/// `write["identity"]` before launch, starts Codex with an explicit minimal non-auth environment,
/// and reports the exact execution phase on failure so pre-consume errors settle as `not-sent`
/// while failures once consume may have gone out stay ambiguous.
pub fn codex_isolated_send_with_binary(
    home: &str,
    expected_account: &str,
    profile: &str,
    host: &str,
    write: &Value,
    binary: &Path,
) -> std::result::Result<Value, CodexSendError> {
    if expected_account.is_empty() {
        return Err(CodexSendError {
            phase: CodexSendPhase::BeforeConsume,
            code: "identity-unconfirmed",
        });
    }
    if write["identity"]["account"] != expected_account {
        return Err(CodexSendError {
            phase: CodexSendPhase::BeforeConsume,
            code: "identity-changed",
        });
    }
    codex_inner_phased(
        CodexTarget {
            home,
            expected_account: Some(expected_account),
            profile,
            host,
            binary,
            isolated_env: true,
        },
        Some(write),
        None,
    )
}

fn codex_inner(target: CodexTarget<'_>, write: Option<&Value>, context: Option<&ReadContext<'_>>) -> Result<Value> {
    codex_inner_phased(target, write, context).map_err(|err| err.code)
}

fn codex_inner_phased(
    target: CodexTarget<'_>,
    write: Option<&Value>,
    context: Option<&ReadContext<'_>>,
) -> std::result::Result<Value, CodexSendError> {
    let pre = |code: &'static str| CodexSendError {
        phase: CodexSendPhase::BeforeConsume,
        code,
    };
    let CodexTarget {
        home,
        expected_account,
        profile,
        host,
        binary,
        isolated_env,
    } = target;
    let capture = || -> Result<_> {
        let captured = auth(home)?;
        if let Some(expected) = expected_account
            && captured.0 != expected
        {
            return Err("identity-changed");
        }
        Ok((captured, observed_now()?))
    };
    let ((login_capture, observed_at_ms), read_ticket) = if let Some(context) = context {
        let mut store = Store::open(context.db_path).map_err(pre)?;
        let (captured, ticket) = store
            .capture_identity_read(context.route_account, || {
                let captured = capture()?;
                let identity = Identity {
                    provider: "codex".into(),
                    account: captured.0.0.clone(),
                    organization: String::new(),
                    profile: profile.into(),
                    host: host.into(),
                };
                Ok((captured, identity))
            })
            .map_err(pre)?;
        (captured, Some(ticket))
    } else {
        (capture().map_err(pre)?, None)
    };
    let (account, email, binding) = login_capture;
    if let Some(w) = write {
        let identity = Identity {
            provider: "codex".into(),
            account: account.clone(),
            organization: String::new(),
            profile: profile.into(),
            host: host.into(),
        };
        if w["identity"] != json!(identity) || w["method"] != "account/rateLimitResetCredit/consume" {
            return Err(pre("identity-changed"));
        }
    }
    let mut rpc = Rpc::start(home, binary, isolated_env).map_err(pre)?;
    let login = rpc
        .call_with_auth_errors("account/read", json!({"refreshToken":false}), isolated_env)
        .map_err(pre)?;
    if login["account"]["type"] != "chatgpt" || login["account"]["email"].as_str() != Some(email.as_str()) {
        return Err(pre("identity-changed"));
    }
    let usage = rpc
        .call_with_auth_errors(
            "account/rateLimits/read",
            json!({"excludeResetCreditDetails":false}),
            isolated_env,
        )
        .map_err(pre)?;
    if usage["accountId"].as_str() != Some(account.as_str()) {
        return Err(pre("identity-unconfirmed"));
    }
    let credits = usage["rateLimitResetCredits"]["credits"]
        .as_array()
        .ok_or_else(|| pre("exact-grant-unavailable"))?;
    let limits = if usage["rateLimitsByLimitId"]["codex"].is_object() {
        &usage["rateLimitsByLimitId"]["codex"]
    } else {
        &usage["rateLimits"]
    };
    if !limits["limitId"].is_null() && limits["limitId"] != "codex" {
        return Err(pre("inventory-unavailable"));
    }
    let available = usage["rateLimitResetCredits"]["availableCount"]
        .as_u64()
        .ok_or_else(|| pre("inventory-unavailable"))?;
    if credits.iter().filter(|g| g["status"] == "available").count() as u64 != available {
        return Err(pre("inventory-incomplete"));
    }
    let mut windows = BTreeMap::new();
    for k in ["primary", "secondary"] {
        if let Some(n) = limits[k]["usedPercent"].as_f64() {
            // primary/secondary are positions. A window the provider says is 5 hours or a week is named that way,
            // so the confirmation can say which limit it is; anything else keeps its position name.
            let named = match limits[k]["windowDurationMins"].as_i64() {
                Some(300) => "five_hour",
                Some(10_080) => "seven_day",
                _ => k,
            };
            let name = if windows.contains_key(named) { k } else { named };
            windows.insert(name.to_owned(), n);
        }
    }
    let mut grants = vec![];
    if credits.len() > 256 {
        return Err(pre("app-server-limit"));
    }
    for g in credits {
        if !matches!(g["status"].as_str(), Some("available" | "redeemed" | "redeeming")) || !g["resetType"].is_string()
        {
            return Err(pre("inventory-unavailable"));
        }
        if !g["expiresAt"].is_null() && g["expiresAt"].as_i64().is_none() {
            return Err(pre("shape"));
        }
        let id = g["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| pre("exact-grant-unavailable"))?;
        // A credit can be used at any usage. OpenAI chooses which limits it refills, so its target is every
        // limit the provider reports; nothing here promises which of them will refill.
        let clears = windows.keys().cloned().collect::<Vec<_>>();
        let known = g["resetType"] == "codexRateLimits";
        grants.push(Grant {
            id: Some(id.to_owned()),
            kind: if known { "banked" } else { "unknown" }.into(),
            variant: None,
            words: if known {
                None
            } else {
                g["resetType"].as_str().and_then(crate::reset_inventory::provider_words)
            },
            clears,
            // `redeeming` is in progress, not a finished spend: it keeps its count but can't be used or sent, and
            // only `redeemed` shows the decrement that confirms a claim.
            left: if g["status"] == "redeemed" { 0 } else { 1 },
            expires_at_ms: g["expiresAt"].as_i64().and_then(|n| n.checked_mul(1000)),
            usable: g["status"] == "available",
        });
    }
    let identity = Identity {
        provider: "codex".into(),
        account,
        organization: String::new(),
        profile: profile.into(),
        host: host.into(),
    };
    let state = hash(
        serde_json::to_string(&json!([&binding, &identity, &grants]))
            .map_err(|_| pre("shape"))?
            .as_bytes(),
    );
    if let Some(w) = write {
        if w["identity"] != json!(identity)
            || w["sourceBinding"] != state
            || w["method"] != "account/rateLimitResetCredit/consume"
        {
            return Err(pre("identity-changed"));
        }
        let body = &w["body"];
        let id = body["creditId"]
            .as_str()
            .ok_or_else(|| pre("exact-grant-unavailable"))?;
        if body.as_object().is_none_or(|m| m.len() != 2)
            || body["idempotencyKey"]
                .as_str()
                .is_none_or(|s| s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()))
            || !grants
                .iter()
                .any(|g| g.id.as_deref() == Some(id) && g.left == 1 && g.usable)
        {
            return Err(pre("grant-changed"));
        }
        if auth(home).map_err(pre)?.2 != binding {
            return Err(pre("identity-changed"));
        }
        return rpc
            .call("account/rateLimitResetCredit/consume", body.clone())
            .map_err(|code| CodexSendError {
                phase: CodexSendPhase::ConsumeDispatched,
                code,
            });
    }
    // Reads have the same saved-login boundary as writes. A replaced or removed
    // login makes the whole response stale, even when the old process answered correctly.
    if auth(home).map_err(|_| pre("stale-inventory"))? != (identity.account.clone(), email.clone(), binding) {
        return Err(pre("stale-inventory"));
    }
    Ok(json!(Snapshot {
        read_ticket,
        identity,
        observed_at_ms,
        grants,
        windows,
        executor_ready: true,
        source_binding: state,
        weekly_reset_at_ms: None,
        account_label: email
    }))
}

/// Private adapter ABI; all paths are server-resolved registry paths.
pub fn dispatch(args: &str) -> Result<Value> {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Input {
        home: String,
        expected_account: String,
        profile: String,
        host: String,
        write: Option<Value>,
        db_path: Option<String>,
        route_account: Option<String>,
    }
    let a: Input = serde_json::from_str(args).map_err(|_| "shape")?;
    if a.expected_account.is_empty() {
        return Err("identity-unconfirmed");
    }
    if let Some(w) = &a.write
        && w["identity"]["account"] != a.expected_account
    {
        return Err("identity-changed");
    }
    let result = if a.write.is_none() {
        let context = ReadContext {
            db_path: Path::new(a.db_path.as_deref().ok_or("source-capture-required")?),
            route_account: a.route_account.as_deref().ok_or("source-capture-required")?,
        };
        codex_read_for_account_with_binary(
            &a.home,
            &a.expected_account,
            &a.profile,
            &a.host,
            Path::new("codex"),
            &context,
        )?
    } else {
        codex_inner(
            CodexTarget {
                home: &a.home,
                expected_account: Some(&a.expected_account),
                profile: &a.profile,
                host: &a.host,
                binary: Path::new("codex"),
                isolated_env: false,
            },
            a.write.as_ref(),
            None,
        )?
    };
    if a.write.is_none() && result["identity"]["account"] != a.expected_account {
        return Err("identity-changed");
    }
    Ok(result)
}
