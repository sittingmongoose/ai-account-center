//! M5 lane K, gap G11: the reset source in the private service. It replaces the TS
//! `reset-source-adapter.ts`: account resolution (the saved Codex profile, the Claude launcher
//! inventory), the ticketed reads and the one provider send. Every rule is ported from the TS
//! adapter and its helpers (`codex-auth-dashboard-service.ts`, `claude-desktop-profile-service.ts`,
//! `usage-failover-transport.ts`, `ssh-policy.ts`, `dashboard-hosts.ts`) and the transactions and
//! host programs are the existing native ones (`aac_status::reset_source`, `reset_claude_source`).
//!
//! Send rules, exactly as the adapter: a saved-copy Codex failure is an error (the route records
//! the attempt ambiguous). Any step-3 Codex failure proven strictly before `consume` (local
//! source/registry/switch lookup failure before SSH or Codex start, expired or stale lookup,
//! identity/grant mismatch, pre-consume app-server/read RPC error, or remote hash-pinned agent
//! refusal before exec) proves nothing was sent and answers `not-sent`; once `consume` may have
//! gone out, every failure is an error (ambiguous). A Claude failure before the host command is
//! dispatched proves nothing was sent and answers `not-sent`; after that point every failure is
//! an error, never a retry.
use aac_status::reset_claude_source::HelperCommand;
use serde_json::{Map, Value, json};
use std::{
    ffi::{OsStr, OsString},
    path::{Component, Path, PathBuf},
    sync::Arc,
    time::Duration,
};

mod zai;

type Res<T> = Result<T, &'static str>;

/// One private or package file through the shared hardened read (L2): never a link leaf, at
/// most `cap` bytes. `Ok(None)` is a missing file; any other refusal is an error.
fn read_file(path: &Path, cap: u64) -> Result<Option<Vec<u8>>, ()> {
    use aac_files::read::{Read, ReadPolicy, read};
    let mut outcome = Read::Unproved;
    // A file replaced between its check and its open is read again (as the auth reader does).
    for _ in 0..3 {
        outcome = read(path, &ReadPolicy::capped(cap));
        if !matches!(outcome, Read::Unproved) {
            break;
        }
    }
    match outcome {
        Read::Bytes(bytes, _) => Ok(Some(bytes)),
        Read::Absent => Ok(None),
        _ => Err(()),
    }
}

/// `usageHelperProcessTimeoutMs('inventory')`: the claim runs under the inventory request.
const CLAIM_TIMEOUT: Duration = Duration::from_secs(12);

/// What the source reads from its process; tests build it directly.
pub(crate) struct SourceContext {
    /// The canonical private root the service owns.
    pub ccs: PathBuf,
    /// The package root (`AAC_AGENT_PACKAGE_ROOT`), for the pinned agent catalog.
    pub package: Option<PathBuf>,
    /// `CCS_HOME ?? HOME`, the default known-hosts pin's home.
    pub home: OsString,
    /// `AAC_AGENT_IDENTITY_FILE`.
    pub identity_file: Option<String>,
    /// `AAC_AGENT_KNOWN_HOSTS_FILE`.
    pub known_hosts_file: Option<String>,
    /// `os.hostname()`.
    pub hostname: String,
    /// The PATH the SSH client is found on and runs with.
    pub path: OsString,
    /// `HOME`: where the quota inventory finds the tool-owned Codex logins (the agent's rule),
    /// which step 3 reset claims use.
    pub user_home: Option<PathBuf>,
    /// `XDG_RUNTIME_DIR`: owner-private runtime directory for step-3 ephemeral `CODEX_HOME`
    /// snapshots, falling back to `<ccs>/run/reset-codex` when absent or not owner-private.
    pub runtime_dir: Option<PathBuf>,
    /// The registered computer this dashboard runs on (`None` when `AAC_DASHBOARD_COMPUTER=none`,
    /// e.g. the Unraid container).
    pub dashboard_computer: Option<&'static str>,
    log: Option<Arc<aac_log::Log>>,
}

impl SourceContext {
    pub(crate) fn from_env(ccs: &Path, package_root: Option<PathBuf>) -> Self {
        let package = std::env::var_os("AAC_AGENT_PACKAGE_ROOT")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or(package_root)
            .or_else(crate::agent_transport::package_root);
        Self {
            ccs: ccs.to_path_buf(),
            package,
            home: std::env::var_os("CCS_HOME")
                .or_else(|| std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }))
                .unwrap_or_default(),
            identity_file: std::env::var("AAC_AGENT_IDENTITY_FILE").ok(),
            known_hosts_file: std::env::var("AAC_AGENT_KNOWN_HOSTS_FILE").ok(),
            hostname: aac_files::process::hostname().unwrap_or_default(),
            path: std::env::var_os("PATH").unwrap_or_default(),
            user_home: std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute()),
            runtime_dir: std::env::var_os("XDG_RUNTIME_DIR")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute()),
            dashboard_computer: crate::dashboard_host::this_computer(),
            log: None,
        }
    }
    pub(crate) fn with_log(mut self, log: Arc<aac_log::Log>) -> Self {
        self.log = Some(log);
        self
    }
}

// ---- resolution ------------------------------------------------------------------------------

/// Which Claude credential host platform a target routes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClaudePlatform {
    Windows,
    Mac,
}

impl ClaudePlatform {
    fn as_str(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Mac => "mac",
        }
    }

    fn local_supported(self) -> bool {
        match self {
            Self::Windows => cfg!(windows),
            Self::Mac => cfg!(target_os = "macos"),
        }
    }
}

fn claude_host_id(platform: ClaudePlatform, ssh_host: Option<&str>) -> String {
    format!("{}:{}", platform.as_str(), ssh_host.unwrap_or("local"))
}

/// How a resolved Codex reset target supplies credentials to the short-lived app-server.
pub(crate) enum CodexSource {
    /// Switch off: the registered saved copy (`$CCS/codex-instances/<name>`).
    SavedHome(String),
    /// Step 3 on-host: one read-once verified snapshot of the pinned tool-owned login, with its
    /// refresh token stripped. Codex runs only in a fresh private temp `CODEX_HOME`, never in
    /// T3's live home.
    Step3Snapshot {
        login: aac_agent::ToolCodexLogin,
        pinned_email: String,
    },
    /// Step 3 off-host (`AAC_DASHBOARD_COMPUTER=none`): read and send execute ON the T3 computer
    /// over SSH through the hash-pinned `aac-agent --codex-reset`, so tokens and `codex` stay on
    /// the T3 host and never cross the wire.
    Step3Remote {
        route: aac_status::computers::EffectiveSshRoute,
        pin: aac_files::login_rollback::CodexPin,
    },
}

/// A resolved reset account.
pub(crate) enum Target {
    Zai {
        key_id: String,
        key_path: PathBuf,
        label: String,
    },
    Codex {
        source: CodexSource,
        account: String,
        profile: String,
    },
    Claude {
        platform: ClaudePlatform,
        profile: String,
        email: String,
        profile_dir: Option<String>,
        is_default: bool,
        ssh_host: Option<String>,
    },
}

/// Resolution failure carrying whether a step-3 Codex local lookup failed strictly before any
/// SSH or Codex process could start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ResolveError {
    Step3PreSend(&'static str),
    Legacy(&'static str),
}

impl ResolveError {
    fn code(self) -> &'static str {
        match self {
            Self::Step3PreSend(code) | Self::Legacy(code) => code,
        }
    }
}

pub(crate) fn resolve(ctx: &SourceContext, account: &str) -> Res<Target> {
    resolve_detailed(ctx, account).map_err(ResolveError::code)
}

fn resolve_detailed(ctx: &SourceContext, account: &str) -> Result<Target, ResolveError> {
    if let Some(name) = account.strip_prefix("codex:") {
        let (source, account) = codex_profile_detailed(ctx, name)?;
        return Ok(Target::Codex {
            source,
            account,
            profile: name.to_owned(),
        });
    }
    if account.starts_with("zai:") {
        return zai::resolve(ctx, account).map_err(ResolveError::Legacy);
    }
    if !account.starts_with("claude:") {
        return Err(ResolveError::Legacy("provider-read-only"));
    }
    claude_profile(&ctx.ccs, account).map_err(ResolveError::Legacy)
}

/// `codex-profiles.yaml` and the profile's `auth.json`, as `getCodexAuthProfilesSummary` reads
/// them for the adapter: a registered profile with a decodable `chatgpt_account_id`. With
/// Central Logins step 3 on, the saved copy is retired and the login is one verified in-memory
/// snapshot of the tool-owned login (`step3_codex_login`), never T3's live home.
fn codex_profile_detailed(
    ctx: &SourceContext,
    name: &str,
) -> Result<(CodexSource, String), ResolveError> {
    let ccs = &ctx.ccs;
    let unavailable = "credential-host-unavailable";
    let pins = match aac_files::login_rollback::read_switch(ccs) {
        Ok(Some(switch)) => switch.codex,
        Ok(None) => None,
        // Absent `logins-step3.json` returns `Ok(None)`; a damaged or non-private switch file is
        // never switch-off and fails locally before SSH or Codex start.
        Err(_) => return Err(ResolveError::Step3PreSend(unavailable)),
    };
    let lookup_err = |code: &'static str| {
        if pins.is_some() {
            ResolveError::Step3PreSend(code)
        } else {
            ResolveError::Legacy(code)
        }
    };
    let registry = read_file(&ccs.join("codex-profiles.yaml"), 4 * 1024 * 1024)
        .map_err(|()| lookup_err("registry-unavailable"))?;
    let profiles = match registry {
        None => Map::new(),
        Some(bytes) => {
            codex_registry_profiles(&bytes).ok_or_else(|| lookup_err("registry-unavailable"))?
        }
    };
    if !profiles.contains_key(name) {
        return Err(lookup_err(unavailable));
    }
    if let Some(pins) = pins {
        if ctx.dashboard_computer.is_none() {
            let pin = pins
                .get(name)
                .ok_or(ResolveError::Step3PreSend(STEP3_NO_LOGIN))?;
            let route = step3_remote_codex_route(ctx).map_err(ResolveError::Step3PreSend)?;
            return Ok((
                CodexSource::Step3Remote {
                    route,
                    pin: pin.clone(),
                },
                String::new(),
            ));
        }
        return step3_codex_login(ctx, name, &pins, now_ms()).map_err(ResolveError::Step3PreSend);
    }
    let home = ccs.join("codex-instances").join(name);
    let account =
        codex_account_id(&home.join("auth.json")).ok_or(ResolveError::Legacy(unavailable))?;
    Ok((
        CodexSource::SavedHome(
            home.to_str()
                .ok_or(ResolveError::Legacy(unavailable))?
                .to_owned(),
        ),
        account,
    ))
}

use aac_agent::codex_reset::{
    STEP3_NO_LOGIN, STEP3_RENEWAL_DUE, SanitizedCodexHome, needs_no_renewal,
    reclaim_orphaned_codex_homes, sanitized_auth_bytes,
};

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// Resolve the single accepted plain SSH route for the remote T3 Codex host when the dashboard
/// runs off-host (`AAC_DASHBOARD_COMPUTER=none`), refusing overrides, IPv6, damaged tables, and
/// Claude renewal alias mismatches before any SSH.
fn step3_remote_codex_route(ctx: &SourceContext) -> Res<aac_status::computers::EffectiveSshRoute> {
    aac_status::computers::resolve_ssh_route(
        &ctx.ccs,
        aac_status::computers::t3_codex_computer_id(),
    )
    .map_err(|_| STEP3_NO_LOGIN)
}

/// Step 3 on-host: capture the pinned tool-owned Codex login ONCE into memory (through the
/// agent's hardened inventory read), then verify both the pinned email and the freshness guard
/// against that exact in-memory snapshot. Never re-reads T3's file or hands T3's live home to
/// Codex.
fn step3_codex_login(
    ctx: &SourceContext,
    name: &str,
    pins: &std::collections::BTreeMap<String, aac_files::login_rollback::CodexPin>,
    now_ms: i64,
) -> Res<(CodexSource, String)> {
    let pin = pins.get(name).ok_or(STEP3_NO_LOGIN)?;
    let user_home = ctx.user_home.as_deref().ok_or(STEP3_NO_LOGIN)?;
    let aac_agent::ToolLogin::Found(login) =
        aac_agent::codex_tool_login(user_home, &ctx.ccs, &pin.identity)
    else {
        return Err(STEP3_NO_LOGIN);
    };
    if !login.email.eq_ignore_ascii_case(&pin.email) {
        return Err("identity-changed");
    }
    if !needs_no_renewal(&login, now_ms) {
        return Err(STEP3_RENEWAL_DUE);
    }
    let account = login.account.clone();
    Ok((
        CodexSource::Step3Snapshot {
            login,
            pinned_email: pin.email.clone(),
        },
        account,
    ))
}

/// Convenience wrapper for service startup using the process's `XDG_RUNTIME_DIR`.
pub(crate) fn reclaim_orphaned_codex_homes_from_env(ccs: &Path) {
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
    reclaim_orphaned_codex_homes(ccs, runtime_dir.as_deref());
}

/// `validateCodexProfileRegistryData`: the profiles map of a valid registry, or None.
fn codex_registry_profiles(bytes: &[u8]) -> Option<Map<String, Value>> {
    if bytes.len() > 4 * 1024 * 1024 {
        return None;
    }
    let yaml: serde_yaml::Value = serde_yaml::from_slice(bytes).ok()?;
    let data: Value = serde_json::to_value(yaml).ok()?;
    let data = data.as_object()?;
    let profiles = data.get("profiles")?.as_object()?;
    let default = data.get("default");
    match default {
        None | Some(Value::Null) => {}
        Some(Value::String(name)) if valid_codex_name(name) && profiles.contains_key(name) => {}
        Some(_) => return None,
    }
    for (name, meta) in profiles {
        let meta = meta.as_object()?;
        let optional_string = |key: &str| meta.get(key).is_none_or(Value::is_string);
        if !valid_codex_name(name)
            || meta.get("type") != Some(&json!("codex"))
            || !meta.get("created").is_some_and(Value::is_string)
            || !meta
                .get("last_used")
                .is_some_and(|v| v.is_null() || v.is_string())
            || !optional_string("email")
            || !meta
                .get("plan_type")
                .is_none_or(|v| v.is_null() || v.is_string())
            || !optional_string("account_id")
        {
            return None;
        }
    }
    Some(profiles.clone())
}

/// `isValidCodexProfileName`.
fn valid_codex_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    !name.is_empty()
        && name.len() <= 64
        && name != "default"
        && name != "current"
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_' || *b == b'-')
}

/// `decodeAccountIdentity(...).account_id`: the unverified id_token payload's
/// `https://api.openai.com/auth.chatgpt_account_id`, when the token is a well-formed JWT.
fn codex_account_id(auth: &Path) -> Option<String> {
    let raw = read_file(auth, 1024 * 1024).ok()??;
    let parsed: Value = serde_json::from_slice(&raw).ok()?;
    let token = parsed.get("tokens")?.get("id_token")?.as_str()?;
    jwt_payload(token)?
        .as_object()?
        .get("https://api.openai.com/auth")?
        .get("chatgpt_account_id")?
        .as_str()
        .map(str::to_owned)
}

/// The unverified payload of a well-formed JWT (three base64url segments, an object header).
fn jwt_payload(token: &str) -> Option<Value> {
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
    // Node's Buffer decoder accepts non-canonical trailing bits; so does this one.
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

fn claude_target_from_launcher(
    platform: ClaudePlatform,
    profile_id: Option<&str>,
    email: &str,
    launcher: Launcher,
) -> Option<Target> {
    if launcher.ssh_host.is_none() && !platform.local_supported() {
        return None;
    }
    let is_default = launcher.is_default == Some(true)
        || launcher
            .profile_path
            .as_deref()
            .is_some_and(default_claude_data_folder);
    Some(Target::Claude {
        platform,
        profile: profile_id.unwrap_or("default").to_owned(),
        email: email.to_owned(),
        profile_dir: launcher.profile_path,
        is_default,
        ssh_host: launcher.ssh_host,
    })
}

/// A runnable Claude credential-host target and its configured role in the profile.
struct ClaudeHostTarget {
    target: Target,
    /// The profile configures a primary (Windows) launcher ahead of this host. Decided from the
    /// profile, before runnable-target filtering, so a primary that this computer cannot reach
    /// (a local-only Windows launcher seen from Linux) never promotes the fallback to primary.
    fallback: bool,
}

/// `listClaudeDesktopProfiles` + the adapter's lookup: runnable Claude credential-host targets for
/// `claude:<id ?? email>`, preferring Windows first and falling back to Mac Keychain hosts.
fn claude_targets(ccs: &Path, account: &str) -> Res<Vec<ClaudeHostTarget>> {
    let invalid = "inventory-invalid";
    let unavailable = "credential-host-unavailable";
    // Over 4 MiB is over the TS limit of 1 Mi UTF-16 units whatever the characters are.
    let text = match read_file(&ccs.join("claude-desktop-profiles.json"), 4 * 1024 * 1024) {
        Ok(Some(bytes)) => String::from_utf8_lossy(&bytes).into_owned(),
        Ok(None) => return Err(unavailable),
        Err(()) => return Err(invalid),
    };
    if js_length(&text) > 1024 * 1024 {
        return Err(invalid);
    }
    let manifest: Value = serde_json::from_str(&text).map_err(|_| invalid)?;
    let profiles = manifest
        .as_object()
        .filter(|m| m.get("version").and_then(Value::as_f64) == Some(1.0))
        .and_then(|m| m.get("profiles"))
        .and_then(Value::as_array)
        .filter(|p| p.len() <= 1000)
        .ok_or(invalid)?;
    let mut ids = std::collections::HashSet::new();
    let mut found = None;
    for profile in profiles {
        let parsed = read_profile(profile).ok_or(invalid)?;
        if let Some(id) = &parsed.id
            && !ids.insert(id.clone())
        {
            return Err(invalid);
        }
        let key = format!("claude:{}", parsed.id.as_deref().unwrap_or(&parsed.email));
        if found.is_none() && key == account {
            found = Some(parsed);
        }
    }
    let profile = found.ok_or(unavailable)?;
    let mac_is_fallback = profile.windows.is_some();
    let mut targets = Vec::new();
    if let Some(windows) = profile.windows
        && let Some(target) = claude_target_from_launcher(
            ClaudePlatform::Windows,
            profile.id.as_deref(),
            &profile.email,
            windows,
        )
    {
        targets.push(ClaudeHostTarget {
            target,
            fallback: false,
        });
    }
    if let Some(mac) = profile.mac
        && let Some(target) = claude_target_from_launcher(
            ClaudePlatform::Mac,
            profile.id.as_deref(),
            &profile.email,
            mac,
        )
    {
        targets.push(ClaudeHostTarget {
            target,
            fallback: mac_is_fallback,
        });
    }
    if targets.is_empty() {
        return Err(unavailable);
    }
    Ok(targets)
}

fn claude_profile(ccs: &Path, account: &str) -> Res<Target> {
    claude_targets(ccs, account)?
        .into_iter()
        .next()
        .map(|host| host.target)
        .ok_or("credential-host-unavailable")
}

/// Pin a confirmed Claude write to the exact `identity.host` committed in the ledger.
fn resolve_claude_for_write(ccs: &Path, account: &str, write: &Value) -> Res<Target> {
    let targets = claude_targets(ccs, account)?;
    if let Some(expected_host) = write
        .get("identity")
        .and_then(|identity| identity.get("host"))
        .and_then(Value::as_str)
    {
        return targets
            .into_iter()
            .map(|host| host.target)
            .find(|target| match target {
                Target::Claude {
                    platform, ssh_host, ..
                } => claude_host_id(*platform, ssh_host.as_deref()) == expected_host,
                _ => false,
            })
            .ok_or("credential-host-unavailable");
    }
    targets
        .into_iter()
        .next()
        .map(|host| host.target)
        .ok_or("credential-host-unavailable")
}

struct ClaudeProfile {
    id: Option<String>,
    email: String,
    mac: Option<Launcher>,
    windows: Option<Launcher>,
}
struct Launcher {
    profile_path: Option<String>,
    is_default: Option<bool>,
    ssh_host: Option<String>,
}

/// JavaScript `string.length`: UTF-16 code units.
fn js_length(text: &str) -> usize {
    text.encode_utf16().count()
}
/// JavaScript `\s`: Unicode white space plus the BOM.
fn js_space(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}
/// `readText`.
fn read_text(value: Option<&Value>, max: usize) -> Option<String> {
    let text = value?.as_str()?;
    (text.trim_matches(js_space).chars().next().is_some()
        && js_length(text) <= max
        && !text.chars().any(|c| (c as u32) < 0x20 || c == '\u{7f}'))
    .then(|| text.to_owned())
}
fn read_launcher(value: &Value, windows: bool) -> Option<Launcher> {
    let value = value.as_object()?;
    read_text(value.get("launcherName"), 255)?;
    let mut profile_path = None;
    for field in ["launcherPath", "profilePath"] {
        if let Some(v) = value.get(field) {
            let text = read_text(Some(v), 4096)?;
            if field == "profilePath" {
                profile_path = Some(text);
            }
        }
    }
    if windows && let Some(v) = value.get("startMenuPath") {
        read_text(Some(v), 4096)?;
    }
    let is_default = match value.get("isDefault") {
        None => None,
        Some(v) => Some(v.as_bool()?),
    };
    let ssh_host = match value.get("sshHost") {
        None => None,
        Some(v) => {
            let host = read_text(Some(v), 128)?;
            let b = host.as_bytes();
            if !(b[0].is_ascii_alphanumeric()
                && b.iter()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(c)))
            {
                return None;
            }
            Some(host)
        }
    };
    Some(Launcher {
        profile_path,
        is_default,
        ssh_host,
    })
}
fn read_profile(value: &Value) -> Option<ClaudeProfile> {
    let value = value.as_object()?;
    let email = read_text(value.get("email"), 254)?;
    if !email_shape(&email) {
        return None;
    }
    let id = match value.get("id") {
        None => None,
        Some(v) => {
            let id = read_text(Some(v), 64)?;
            let b = id.as_bytes();
            if !(b[0].is_ascii_alphanumeric()
                && b.iter()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(c)))
            {
                return None;
            }
            Some(id)
        }
    };
    let mac = match value.get("mac") {
        None => None,
        Some(v) => Some(read_launcher(v, false)?),
    };
    let windows = match value.get("windows") {
        None => None,
        Some(v) => Some(read_launcher(v, true)?),
    };
    if mac.is_none() && windows.is_none() {
        return None;
    }
    Some(ClaudeProfile {
        id,
        email,
        mac,
        windows,
    })
}
/// `/^[^\s@]+@[^\s@]+\.[^\s@]+$/`.
fn email_shape(email: &str) -> bool {
    if email.chars().any(js_space) {
        return false;
    }
    let mut parts = email.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let chars: Vec<char> = domain.chars().collect();
    !local.is_empty()
        && chars
            .iter()
            .enumerate()
            .any(|(i, c)| *c == '.' && i >= 1 && i + 1 < chars.len())
}
/// `isDefaultClaudeDataFolder`.
fn default_claude_data_folder(path: &str) -> bool {
    path.trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .is_some_and(|last| last.to_lowercase() == "claude")
}

/// `localComputer()`: the computer table's id for this host name on this OS.
pub(crate) fn local_computer(hostname: &str) -> String {
    let kind = if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "mac"
    } else {
        "linux"
    };
    let Some(rows) = aac_status::computers::registry().as_object() else {
        return "ubuntu".to_owned();
    };
    let lower = hostname.to_lowercase();
    let names = |row: &Value| -> Vec<String> {
        row["names"]
            .as_array()
            .map(|n| {
                n.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_lowercase)
                    .collect()
            })
            .unwrap_or_default()
    };
    let exact = rows.iter().find(|(id, row)| {
        let mut candidates = vec![id.to_lowercase()];
        if let Some(alias) = row["sshAlias"].as_str() {
            candidates.push(alias.to_lowercase());
        }
        candidates.extend(names(row));
        candidates.contains(&lower)
    });
    let known = exact.or_else(|| {
        let mut ordered: Vec<(&String, &Value)> = rows.iter().collect();
        ordered.sort_by_key(|(_, row)| row["legacy"].as_bool() == Some(true));
        ordered
            .into_iter()
            .find(|(_, row)| names(row).iter().any(|n| lower.contains(n.as_str())))
    });
    match known {
        Some((id, row)) if row["os"].as_str() == Some(kind) => id.clone(),
        _ if kind == "linux" => "ubuntu".to_owned(),
        _ => kind.to_owned(),
    }
}

// ---- SSH policy (shared synchronous probe via aac_status::ssh_policy) --------------------------

fn log_ssh_downgrade(ctx: &SourceContext, option: &str) {
    let word = option.split('=').next();
    let message = "ssh capability unsupported; compatibility downgrade";
    if let Some(log) = &ctx.log {
        log.write(
            "rust-service",
            aac_log::Level::Warn,
            module_path!(),
            message,
            &Map::from_iter([("option".to_owned(), json!(word))]),
            &aac_log::Extra::default(),
        );
    } else {
        tracing::warn!(option = word, "{message}");
    }
}

/// `capabilities()`: the PATH candidate and the capability options probed for its current file.
fn capabilities(ctx: &SourceContext) -> Res<(PathBuf, Vec<String>)> {
    aac_status::ssh_policy::capabilities(&ctx.path, None, |opt| log_ssh_downgrade(ctx, opt))
}

/// `sshLaunch('ssh', args)`: the probed file, refused when the argv was built for another one.
fn ssh_launch(ctx: &SourceContext, args: &[String]) -> Res<PathBuf> {
    aac_status::ssh_policy::verify_launch(&ctx.path, args, None, |opt| {
        log_ssh_downgrade(ctx, opt);
    })
}

/// `path.join(home, rest)` on POSIX: joined, then normalized.
fn posix_join(home: &OsStr, rest: &str) -> PathBuf {
    let joined = Path::new(home).join(rest);
    let mut out = PathBuf::new();
    for part in joined.components() {
        match part {
            Component::ParentDir => {
                if !out.pop() && !joined.is_absolute() {
                    out.push("..");
                }
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

fn option_path_str(ctx: &SourceContext, file: &str) -> Res<String> {
    let refused = "ssh-policy-refused";
    let expanded = match file.strip_prefix("~/") {
        Some(rest) => posix_join(&ctx.home, rest).to_string_lossy().into_owned(),
        None => file.to_owned(),
    };
    let absolute = Path::new(&expanded).is_absolute();
    let expanded = if cfg!(windows) {
        expanded.replace('\\', "/")
    } else {
        expanded
    };
    if !absolute || expanded.contains(['\r', '\n', '%', '"', '\\']) {
        return Err(refused);
    }
    Ok(expanded)
}

/// Build SSH connection options for one plain `EffectiveSshRoute` resolved by
/// `aac_status::computers::resolve_ssh_route` (no `Hostname`, `User`, or `Port` overrides).
fn connection_options_for_route(
    ctx: &SourceContext,
    route: &aac_status::computers::EffectiveSshRoute,
) -> Res<Vec<String>> {
    let identity = [ctx.identity_file.as_deref(), route.identity_file.as_deref()]
        .into_iter()
        .flatten()
        .find(|s| !s.is_empty());
    let default_pin = posix_join(&ctx.home, ".ssh/known_hosts")
        .to_string_lossy()
        .into_owned();
    let pin = ctx
        .known_hosts_file
        .as_deref()
        .or(route.known_hosts_file.as_deref())
        .unwrap_or(&default_pin);
    let mut args = vec![
        "-o".to_owned(),
        format!("UserKnownHostsFile=\"{}\"", option_path_str(ctx, pin)?),
    ];
    if let Some(identity) = identity {
        args.extend([
            "-i".to_owned(),
            option_path_str(ctx, identity)?,
            "-o".to_owned(),
            "IdentitiesOnly=yes".to_owned(),
        ]);
    }
    Ok(args)
}

/// `sshArgv` for one plain `EffectiveSshRoute`.
fn ssh_argv_for_route(
    ctx: &SourceContext,
    route: &aac_status::computers::EffectiveSshRoute,
    command: &str,
    keepalive_count: u8,
) -> Res<Vec<String>> {
    let connection = connection_options_for_route(ctx, route)?;
    let (_, capabilities) = capabilities(ctx)?;
    let mut argv = vec!["-T".to_owned()];
    for value in aac_status::ssh_policy::SSH_ISOLATION {
        argv.extend(["-o".to_owned(), value.to_owned()]);
    }
    argv.extend(capabilities);
    argv.extend(connection);
    argv.extend([
        "-o".to_owned(),
        "ServerAliveInterval=5".to_owned(),
        "-o".to_owned(),
        format!("ServerAliveCountMax={keepalive_count}"),
        "--".to_owned(),
        route.alias.clone(),
        command.to_owned(),
    ]);
    Ok(argv)
}

/// `sshConnectionOptions(alias)`.
fn connection_options(ctx: &SourceContext, alias: &str) -> Res<Vec<String>> {
    let refused = "ssh-policy-refused";
    let b = alias.as_bytes();
    if b.is_empty()
        || b.len() > 128
        || !b[0].is_ascii_alphanumeric()
        || !b
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(c))
    {
        return Err(refused);
    }
    let config = raw_config(&ctx.ccs);
    let definition = config.as_ref().and_then(|c| {
        let alias = json!(alias);
        let matches = |id: &str, row: &Value| {
            truthy(row)
                && (id == alias
                    || row.get("id") == Some(&alias)
                    || row.get("sshAlias") == Some(&alias))
        };
        match c.get("computers") {
            Some(Value::Object(rows)) => rows
                .iter()
                .find(|(id, row)| matches(id, row))
                .map(|(_, r)| r.clone()),
            Some(Value::Array(rows)) => rows
                .iter()
                .enumerate()
                .find(|(i, row)| matches(&i.to_string(), row))
                .map(|(_, r)| r.clone()),
            _ => None,
        }
    });
    let explicit = definition
        .as_ref()
        .and_then(|d| d.get("transport"))
        .filter(|t| truthy(t));
    let settings = config.as_ref().and_then(|c| c.get("agentTransportSsh"));
    // `explicit?.key || env || config.identityFile`: the first truthy one.
    let identity = [
        explicit.and_then(|t| t.get("key")).cloned(),
        ctx.identity_file.clone().map(Value::String),
        settings.and_then(|s| s.get("identityFile")).cloned(),
    ]
    .into_iter()
    .flatten()
    .find(truthy);
    // `env ?? config.knownHostsFile ?? join(home, '.ssh/known_hosts')`: the first non-nullish one.
    let pin = match (
        &ctx.known_hosts_file,
        settings.and_then(|s| s.get("knownHostsFile")),
    ) {
        (Some(file), _) => Value::String(file.clone()),
        (None, Some(value)) if !value.is_null() => value.clone(),
        _ => Value::String(
            posix_join(&ctx.home, ".ssh/known_hosts")
                .to_string_lossy()
                .into_owned(),
        ),
    };
    let option_path = |value: &Value| -> Res<String> {
        let file = value.as_str().ok_or(refused)?;
        let expanded = match file.strip_prefix("~/") {
            Some(rest) => posix_join(&ctx.home, rest).to_string_lossy().into_owned(),
            None => file.to_owned(),
        };
        let absolute = Path::new(&expanded).is_absolute();
        let expanded = if cfg!(windows) {
            expanded.replace('\\', "/")
        } else {
            expanded
        };
        if !absolute || expanded.contains(['\r', '\n', '%', '"', '\\']) {
            return Err(refused);
        }
        Ok(expanded)
    };
    let mut args = vec![
        "-o".to_owned(),
        format!("UserKnownHostsFile=\"{}\"", option_path(&pin)?),
    ];
    if let Some(host) = explicit.and_then(|t| t.get("host")).filter(|h| truthy(h)) {
        let host = host.as_str().ok_or(refused)?;
        if host.starts_with('-')
            || !host
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".:_-".contains(&c))
        {
            return Err(refused);
        }
        args.extend(["-o".to_owned(), format!("Hostname={host}")]);
    }
    if let Some(user) = explicit.and_then(|t| t.get("user")).filter(|u| truthy(u)) {
        let user = user.as_str().ok_or(refused)?;
        if user.is_empty()
            || !user
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
        {
            return Err(refused);
        }
        args.extend(["-o".to_owned(), format!("User={user}")]);
    }
    if let Some(port) = explicit.and_then(|t| t.get("port")) {
        let port = port
            .as_f64()
            .filter(|p| p.fract() == 0.0 && (1.0..=65535.0).contains(p))
            .ok_or(refused)?;
        args.extend(["-o".to_owned(), format!("Port={}", port as u32)]);
    }
    if let Some(identity) = identity {
        args.extend([
            "-i".to_owned(),
            option_path(&identity)?,
            "-o".to_owned(),
            "IdentitiesOnly=yes".to_owned(),
        ]);
    }
    Ok(args)
}

/// JavaScript truthiness of a JSON value.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// `loadUnifiedConfig()`: the raw YAML document, or null when absent or unreadable.
fn raw_config(ccs: &Path) -> Option<Value> {
    let bytes = read_file(&ccs.join("config.yaml"), 4 * 1024 * 1024).ok()??;
    let yaml: serde_yaml::Value = serde_yaml::from_slice(&bytes).ok()?;
    serde_json::to_value(yaml).ok().filter(Value::is_object)
}

/// `sshArgv(alias, command, {interval: 5, countMax: 3})`.
fn ssh_argv(
    ctx: &SourceContext,
    alias: &str,
    command: &str,
    keepalive_count: u8,
) -> Res<Vec<String>> {
    let connection = connection_options(ctx, alias)?;
    let (_, capabilities) = capabilities(ctx)?;
    let mut argv = vec!["-T".to_owned()];
    for value in aac_status::ssh_policy::SSH_ISOLATION {
        argv.extend(["-o".to_owned(), value.to_owned()]);
    }
    argv.extend(capabilities);
    argv.extend(connection);
    argv.extend([
        "-o".to_owned(),
        "ServerAliveInterval=5".to_owned(),
        "-o".to_owned(),
        format!("ServerAliveCountMax={keepalive_count}"),
        "--".to_owned(),
        alias.to_owned(),
        command.to_owned(),
    ]);
    Ok(argv)
}

/// The pinned agent artifact a Claude credential host runs (`config/agent-artifacts.json`).
#[derive(Clone, Debug)]
pub(crate) struct ClaudeAgent {
    sha256: String,
    file: PathBuf,
}

/// The catalog entry matching `matches_target`, as the agent transport picks it.
fn pinned_agent(ctx: &SourceContext, matches_target: impl Fn(&str) -> bool) -> Res<ClaudeAgent> {
    let package = ctx
        .package
        .as_deref()
        .ok_or("credential-host-unavailable")?;
    let catalog = std::env::var_os("AAC_AGENT_CATALOG")
        .map(PathBuf::from)
        .unwrap_or_else(|| package.join("config/agent-artifacts.json"));
    let bytes = read_file(&catalog, 65536)
        .ok()
        .flatten()
        .ok_or("credential-host-unavailable")?;
    let catalog: Value =
        serde_json::from_slice(&bytes).map_err(|_| "credential-host-unavailable")?;
    let artifacts = catalog["artifacts"]
        .as_array()
        .filter(|a| a.len() <= 16)
        .ok_or("credential-host-unavailable")?;
    artifacts
        .iter()
        .find(|a| a["target"].as_str().is_some_and(&matches_target))
        .and_then(|a| {
            let sha256 = a["sha256"].as_str()?;
            let file = a["file"].as_str()?;
            (sha256.len() == 64
                && sha256
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
            .then(|| ClaudeAgent {
                sha256: sha256.to_owned(),
                file: package.join(file),
            })
        })
        .ok_or("credential-host-unavailable")
}

/// The catalog entry for `platform`, as the agent transport picks it.
fn claude_agent(ctx: &SourceContext, platform: ClaudePlatform) -> Res<ClaudeAgent> {
    pinned_agent(ctx, |target| match platform {
        ClaudePlatform::Windows => target == "x86_64-pc-windows-msvc",
        ClaudePlatform::Mac => target == "aarch64-apple-darwin" || target == "x86_64-apple-darwin",
    })
}

/// The Linux agent catalog entry for remote step-3 Codex reset calls on the T3 host.
fn linux_agent(ctx: &SourceContext) -> Res<ClaudeAgent> {
    pinned_agent(ctx, |target| {
        matches!(
            target,
            "x86_64-unknown-linux-gnu" | "x86_64-unknown-linux-musl"
        )
    })
}

/// Remote Linux command (any POSIX login shell): the shipped agent at its pinned hash, in step-3
/// Codex reset-host mode.
pub(crate) fn linux_codex_reset_command(sha256: &str) -> String {
    format!(
        r#"f="$HOME/.cache/ai-account-center/bin/aac-agent"; [ -f "$f" ] && [ ! -L "$f" ] && [ "$(sha256sum "$f" | cut -d ' ' -f 1)" = '{sha256}' ] || exit 87; exec "$f" --codex-reset"#
    )
}

/// Remote Windows command: the shipped agent, only at its pinned hash, in reset-host mode.
pub(crate) fn windows_agent_command(sha256: &str) -> String {
    use base64::Engine;
    let script = [
        "$ErrorActionPreference = 'Stop'".to_owned(),
        "$ProgressPreference = 'SilentlyContinue'".to_owned(),
        "$f = Join-Path $env:LOCALAPPDATA 'ai-account-center\\bin\\aac-agent.exe'".to_owned(),
        format!("if (!(Test-Path -LiteralPath $f -PathType Leaf) -or (Get-FileHash -LiteralPath $f -Algorithm SHA256).Hash.ToLowerInvariant() -ne '{sha256}') {{ exit 87 }}"),
        "& $f --claude-reset".to_owned(),
        "exit $LASTEXITCODE".to_owned(),
    ]
    .join("; ");
    let utf16: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    format!(
        "powershell.exe -NoProfile -NonInteractive -EncodedCommand {}",
        base64::engine::general_purpose::STANDARD.encode(utf16)
    )
}

/// Remote macOS command (any POSIX login shell): the shipped agent at its pinned hash.
pub(crate) fn mac_agent_command(sha256: &str) -> String {
    format!(
        r#"f="$HOME/.cache/ai-account-center/bin/aac-agent"; [ -f "$f" ] && [ ! -L "$f" ] && [ "$(/usr/bin/shasum -a 256 "$f" | cut -d ' ' -f 1)" = '{sha256}' ] || exit 87; exec "$f" --claude-reset"#
    )
}

fn claude_input(target: &Target, write: Option<&Value>) -> Value {
    let Target::Claude {
        platform,
        profile,
        email,
        profile_dir,
        is_default,
        ssh_host,
    } = target
    else {
        return Value::Null;
    };
    json!({
        "action": if write.is_some() { "claim" } else { "read" },
        "profile": profile,
        "expectedEmail": email,
        "profileDir": profile_dir,
        "isDefault": is_default,
        "host": claude_host_id(*platform, ssh_host.as_deref()),
        "write": write.cloned().unwrap_or(Value::Null),
    })
}

/// `privateUsageInvocation` + `sshLaunch`: the exact command the reset transaction spawns.
/// The payload carries only the non-secret request; the host agent reads it on stdin.
fn claude_command(
    ctx: &SourceContext,
    platform: ClaudePlatform,
    ssh_host: Option<&str>,
    agent: &ClaudeAgent,
    input: Value,
) -> Res<HelperCommand> {
    let (executable, args) = if let Some(ssh_host) = ssh_host {
        let remote = match platform {
            ClaudePlatform::Windows => windows_agent_command(&agent.sha256),
            ClaudePlatform::Mac => mac_agent_command(&agent.sha256),
        };
        let args = ssh_argv(ctx, ssh_host, &remote, 3)?;
        let executable = ssh_launch(ctx, &args)?;
        (
            executable.to_str().ok_or("ssh-unavailable")?.to_owned(),
            args,
        )
    } else {
        (
            agent
                .file
                .to_str()
                .ok_or("credential-host-unavailable")?
                .to_owned(),
            vec!["--claude-reset".to_owned()],
        )
    };
    Ok(HelperCommand {
        executable,
        args,
        payload: json!({"request": input}),
    })
}

// ---- operations ------------------------------------------------------------------------------

/// `sourceRead` and `sourceSend` on the claims file at `db`.
#[cfg(any(unix, test))]
pub(crate) fn call(ctx: &SourceContext, db: &Path, body: &[u8]) -> Res<Value> {
    let input: Map<String, Value> = serde_json::from_slice(body).map_err(|_| "shape")?;
    match input.get("op").and_then(Value::as_str) {
        Some("sourceRead") if input.len() == 2 => {
            let account = input
                .get("routeAccount")
                .and_then(Value::as_str)
                .ok_or("shape")?;
            read(ctx, db, account)
        }
        Some("sourceSend") if input.len() == 2 => {
            let write = input
                .get("write")
                .filter(|w| w.is_object())
                .ok_or("shape")?;
            send(ctx, db, write)
        }
        _ => Err("shape"),
    }
}

fn read_claude_target(
    ctx: &SourceContext,
    db: &Path,
    account: &str,
    target: &Target,
    fallback: bool,
    expected: Option<&aac_status::reset_claude_source::CapturedIdentity>,
) -> Result<Value, aac_status::reset_claude_source::ReadFailure> {
    let before = |code: &'static str| aac_status::reset_claude_source::ReadFailure {
        code,
        captured: None,
    };
    let Target::Claude {
        platform, ssh_host, ..
    } = target
    else {
        return Err(before("credential-host-unavailable"));
    };
    let agent = claude_agent(ctx, *platform).map_err(before)?;
    let command = claude_command(
        ctx,
        *platform,
        ssh_host.as_deref(),
        &agent,
        claude_input(target, None),
    )
    .map_err(before)?;
    aac_status::reset_claude_source::read_target(db, account, &command, fallback, expected)
}

fn claude_read_fallback_allowed(err: &str) -> bool {
    matches!(
        err,
        "credential-host-unavailable"
            | "ssh-unavailable"
            | "ssh-policy-refused"
            | "signed-out"
            | "no-matching-code-login"
    )
}

fn more_specific_claude_error(first: &'static str, next: &'static str) -> &'static str {
    let is_login_state = |code: &str| matches!(code, "signed-out" | "no-matching-code-login");
    if is_login_state(first) && !is_login_state(next) {
        first
    } else {
        next
    }
}

fn map_codex_remote_reason(reason: Option<&str>, for_send: bool) -> &'static str {
    match reason {
        Some("step3-reset-unavailable") => STEP3_NO_LOGIN,
        Some("step3-reset-renewal-due") => STEP3_RENEWAL_DUE,
        Some("identity-changed") => "identity-changed",
        Some("identity-unconfirmed") => "identity-unconfirmed",
        Some("stale-inventory") => "stale-inventory",
        Some("grant-changed") => "grant-changed",
        Some("exact-grant-unavailable") => "exact-grant-unavailable",
        Some("inventory-unavailable") => "inventory-unavailable",
        Some("inventory-incomplete") => "inventory-incomplete",
        Some("app-server-unavailable") => "app-server-unavailable",
        Some("app-server-timeout") => "app-server-timeout",
        Some("app-server-limit") => "app-server-limit",
        Some("app-server-shape") => "app-server-shape",
        Some("app-server-error") => "app-server-error",
        Some("unsafe-profile") => "unsafe-profile",
        Some("signed-out") => "signed-out",
        _ if for_send => "host-unconfirmed",
        _ => "credential-host-unavailable",
    }
}

fn codex_remote_command(
    ctx: &SourceContext,
    route: &aac_status::computers::EffectiveSshRoute,
    agent: &ClaudeAgent,
) -> Res<HelperCommand> {
    let remote = linux_codex_reset_command(&agent.sha256);
    let args = ssh_argv_for_route(ctx, route, &remote, 3)?;
    let executable = ssh_launch(ctx, &args)?;
    Ok(HelperCommand {
        executable: executable.to_str().ok_or("ssh-unavailable")?.to_owned(),
        args,
        payload: json!({"request": Value::Null}),
    })
}

fn valid_hex64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Typed send result separating proven pre-consume refusals (nothing could have gone out) from
/// dispatched sends (whose failures must remain ambiguous/pending).
#[derive(Debug, PartialEq)]
pub(crate) enum SendOutcome {
    PreConsumeNotSent { reason: Option<&'static str> },
    Dispatched(Value),
}

fn read_codex_remote(
    ctx: &SourceContext,
    db: &Path,
    account: &str,
    profile: &str,
    route: &aac_status::computers::EffectiveSshRoute,
    pin: &aac_files::login_rollback::CodexPin,
) -> Res<Value> {
    let host = route.id.as_str();
    let agent = linux_agent(ctx)?;
    let command = codex_remote_command(ctx, route, &agent)?;
    let mut store = aac_status::reset::Store::open(db)?;
    let ((captured_account, auth_binding, observed_at_ms), ticket) =
        store.capture_identity_read(account, || {
            let capture_req = json!({
                "action": "capture",
                "pinIdentity": pin.identity,
                "pinEmail": pin.email,
                "profile": profile,
                "host": host,
            });
            let raw = aac_status::reset_claude_source::run(
                &command,
                capture_req,
                Duration::from_secs(6),
            )?;
            if raw["unavailable"] == true {
                return Err(map_codex_remote_reason(raw["reason"].as_str(), false));
            }
            let cap_account = raw["account"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 512)
                .ok_or("identity-unconfirmed")?
                .to_owned();
            let cap_email = raw["email"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or("identity-unconfirmed")?;
            if !cap_email.eq_ignore_ascii_case(&pin.email) {
                return Err("identity-changed");
            }
            let cap_binding = raw["authBinding"]
                .as_str()
                .filter(|s| valid_hex64(s))
                .ok_or("identity-unconfirmed")?
                .to_owned();
            let observed = now_ms();
            let identity = aac_status::reset::Identity {
                provider: "codex".into(),
                account: cap_account.clone(),
                organization: String::new(),
                profile: profile.to_owned(),
                host: host.to_owned(),
            };
            Ok(((cap_account, cap_binding, observed), identity))
        })?;
    let read_req = json!({
        "action": "read",
        "pinIdentity": pin.identity,
        "pinEmail": pin.email,
        "expectedAccount": captured_account,
        "expectedAuthBinding": auth_binding,
        "profile": profile,
        "host": host,
    });
    let raw = aac_status::reset_claude_source::run(&command, read_req, Duration::from_secs(24))?;
    if raw["unavailable"] == true {
        return Err(map_codex_remote_reason(raw["reason"].as_str(), false));
    }
    if raw["authBinding"].as_str() != Some(auth_binding.as_str()) {
        return Err("stale-inventory");
    }
    let mut snapshot: aac_status::reset::Snapshot =
        serde_json::from_value(raw["snapshot"].clone()).map_err(|_| "app-server-shape")?;
    let expected_identity = aac_status::reset::Identity {
        provider: "codex".into(),
        account: captured_account,
        organization: String::new(),
        profile: profile.to_owned(),
        host: host.to_owned(),
    };
    if snapshot.identity != expected_identity {
        return Err("stale-inventory");
    }
    if !snapshot.account_label.eq_ignore_ascii_case(&pin.email) {
        return Err("identity-changed");
    }
    let expected_state = aac_status::reset_source::source_binding_for_auth_binding(
        &auth_binding,
        &snapshot.identity,
        &snapshot.grants,
    )?;
    if snapshot.source_binding != expected_state {
        return Err("stale-inventory");
    }
    snapshot.read_ticket = Some(ticket);
    snapshot.observed_at_ms = observed_at_ms;
    Ok(json!(snapshot))
}

#[allow(clippy::too_many_arguments)]
fn send_codex_remote(
    ctx: &SourceContext,
    db: &Path,
    account: &str,
    profile: &str,
    route: &aac_status::computers::EffectiveSshRoute,
    pin: &aac_files::login_rollback::CodexPin,
    write: &Value,
) -> Res<SendOutcome> {
    let host = route.id.as_str();
    let Some(expected_account) = write
        .get("identity")
        .and_then(|id| id.get("account"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 512)
    else {
        return Ok(SendOutcome::PreConsumeNotSent {
            reason: Some("identity-changed"),
        });
    };
    let expected_identity = aac_status::reset::Identity {
        provider: "codex".into(),
        account: expected_account.to_owned(),
        organization: String::new(),
        profile: profile.to_owned(),
        host: host.to_owned(),
    };
    if write["identity"] != json!(&expected_identity)
        || write["method"] != "account/rateLimitResetCredit/consume"
    {
        return Ok(SendOutcome::PreConsumeNotSent {
            reason: Some("identity-changed"),
        });
    }
    // H2: the reserved attempt row and its immutable grant list are mandatory BEFORE spawning SSH
    // so the remote agent can verify `sourceBinding` before touching temp files or launching Codex.
    let (Some(attempt), Some(expected_binding)) = (
        write
            .get("attemptKey")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty()),
        write
            .get("sourceBinding")
            .and_then(Value::as_str)
            .filter(|s| valid_hex64(s)),
    ) else {
        return Ok(SendOutcome::PreConsumeNotSent {
            reason: Some("identity-changed"),
        });
    };
    if !db.is_file() {
        return Ok(SendOutcome::PreConsumeNotSent {
            reason: Some("identity-changed"),
        });
    }
    let Ok(store) = aac_status::reset::Store::open(db) else {
        return Ok(SendOutcome::PreConsumeNotSent { reason: None });
    };
    let before = match store.attempt_snapshot(account, attempt) {
        Ok(Some(before))
            if before.source_binding == expected_binding
                && before.identity == expected_identity =>
        {
            before
        }
        Ok(_) => {
            return Ok(SendOutcome::PreConsumeNotSent {
                reason: Some("identity-changed"),
            });
        }
        Err(_) => return Ok(SendOutcome::PreConsumeNotSent { reason: None }),
    };
    // Everything up to building the SSH command proves nothing was transmitted.
    let Ok(agent) = linux_agent(ctx) else {
        return Ok(SendOutcome::PreConsumeNotSent { reason: None });
    };
    let Ok(command) = codex_remote_command(ctx, route, &agent) else {
        return Ok(SendOutcome::PreConsumeNotSent { reason: None });
    };
    let send_req = json!({
        "action": "send",
        "pinIdentity": pin.identity,
        "pinEmail": pin.email,
        "expectedAccount": expected_account,
        "profile": profile,
        "host": host,
        "write": write,
        "beforeGrants": before.grants,
    });
    let reply = match aac_status::reset_claude_source::run_pinned(
        &command,
        send_req,
        Duration::from_secs(22),
    ) {
        Ok(reply) => reply,
        // Remote shell hash check exited 87 with empty stdout before `exec "$f" --codex-reset`.
        Err("agent-hash-refused") => {
            return Ok(SendOutcome::PreConsumeNotSent { reason: None });
        }
        Err(_) => return Err("host-unconfirmed"),
    };
    if reply["outcome"] == "not-sent"
        && reply.get("result").is_none()
        && reply["unavailable"] != true
    {
        return match reply["reason"].as_str() {
            Some("step3-reset-renewal-due") => Ok(SendOutcome::PreConsumeNotSent {
                reason: Some(STEP3_RENEWAL_DUE),
            }),
            Some("step3-reset-unavailable") => Ok(SendOutcome::PreConsumeNotSent {
                reason: Some(STEP3_NO_LOGIN),
            }),
            Some("identity-changed") => Ok(SendOutcome::PreConsumeNotSent {
                reason: Some("identity-changed"),
            }),
            Some("identity-unconfirmed") => Ok(SendOutcome::PreConsumeNotSent {
                reason: Some("identity-unconfirmed"),
            }),
            Some("grant-changed") => Ok(SendOutcome::PreConsumeNotSent {
                reason: Some("grant-changed"),
            }),
            Some("exact-grant-unavailable") => Ok(SendOutcome::PreConsumeNotSent {
                reason: Some("exact-grant-unavailable"),
            }),
            Some("unsafe-profile")
            | Some("app-server-error")
            | Some("app-server-unavailable")
            | Some("app-server-timeout")
            | Some("app-server-limit")
            | Some("app-server-shape")
            | Some("inventory-unavailable")
            | Some("inventory-incomplete")
            | Some("shape")
            | Some("clock") => Ok(SendOutcome::PreConsumeNotSent { reason: None }),
            _ => Err("host-unconfirmed"),
        };
    }
    if reply.get("result").is_some_and(Value::is_object) {
        if reply["result"]["outcome"] == "not-sent" {
            return Err("host-unconfirmed");
        }
        return Ok(SendOutcome::Dispatched(reply["result"].clone()));
    }
    if reply["unavailable"] == true {
        return Err(map_codex_remote_reason(reply["reason"].as_str(), true));
    }
    Err("host-unconfirmed")
}

fn read_codex_target(
    ctx: &SourceContext,
    db: &Path,
    account: &str,
    target: &Target,
    binary: Option<&Path>,
) -> Res<Value> {
    let Target::Codex {
        source,
        account: expected,
        profile,
    } = target
    else {
        return Err("credential-host-unavailable");
    };
    if let CodexSource::Step3Remote { route, pin } = source {
        return read_codex_remote(ctx, db, account, profile, route, pin);
    }
    let host = local_computer(&ctx.hostname);
    let (_temp_home, home, pinned_email) = match source {
        CodexSource::SavedHome(home) => (None, home.as_str(), None),
        CodexSource::Step3Snapshot {
            login,
            pinned_email,
        } => {
            let sanitized = sanitized_auth_bytes(login)?;
            let temp =
                SanitizedCodexHome::create(&ctx.ccs, ctx.runtime_dir.as_deref(), &sanitized)?;
            let path = temp.path_str()?.to_owned();
            (Some((temp, path)), "", Some(pinned_email.as_str()))
        }
        CodexSource::Step3Remote { .. } => unreachable!(),
    };
    let home = _temp_home.as_ref().map_or(home, |(_, path)| path.as_str());
    let snapshot_result = if pinned_email.is_some() {
        let bin = binary.unwrap_or_else(|| Path::new("codex"));
        aac_status::reset_source::codex_isolated_read_with_binary(
            home,
            expected,
            profile,
            &host,
            bin,
            &aac_status::reset_source::ReadContext {
                db_path: db,
                route_account: account,
            },
        )
    } else {
        match binary {
            None => {
                let body = json!({
                    "op": "sourceCodexRead",
                    "routeAccount": account,
                    "home": home,
                    "expectedAccount": expected,
                    "profile": profile,
                    "host": host,
                });
                aac_status::reset::service_call(db, body.to_string().as_bytes())
            }
            Some(bin) => aac_status::reset_source::codex_read_for_account_with_binary(
                home,
                expected,
                profile,
                &host,
                bin,
                &aac_status::reset_source::ReadContext {
                    db_path: db,
                    route_account: account,
                },
            ),
        }
    };
    let snapshot = match snapshot_result {
        Ok(snapshot) => snapshot,
        // Step 3 uses a freshly verified, refreshless access-token snapshot: a 401/unauthorized
        // rejection means T3 needs to renew this login (AAC never rotates it).
        Err("signed-out") if pinned_email.is_some() => return Err(STEP3_RENEWAL_DUE),
        Err(err) => return Err(err),
    };
    // Step 3: the login must also answer as the pinned email (another member of the same
    // workspace shares its account id). The send is bound to this read's exact sanitized bytes.
    if let Some(pinned) = pinned_email
        && !snapshot["accountLabel"]
            .as_str()
            .is_some_and(|label| label.eq_ignore_ascii_case(pinned))
    {
        return Err("identity-changed");
    }
    Ok(snapshot)
}

fn send_codex_target(
    ctx: &SourceContext,
    db: &Path,
    account: &str,
    target: &Target,
    write: &Value,
    binary: Option<&Path>,
) -> Res<SendOutcome> {
    let Target::Codex {
        source,
        account: expected,
        profile,
    } = target
    else {
        return Err("provider-read-only");
    };
    if let CodexSource::Step3Remote { route, pin } = source {
        return send_codex_remote(ctx, db, account, profile, route, pin, write);
    }
    let host = local_computer(&ctx.hostname);
    let expected_identity = json!({
        "provider": "codex",
        "account": expected,
        "organization": "",
        "profile": profile,
        "host": host,
    });
    let is_step3 = matches!(source, CodexSource::Step3Snapshot { .. });
    if write["identity"] != expected_identity
        || write["method"] != "account/rateLimitResetCredit/consume"
    {
        if is_step3 {
            return Ok(SendOutcome::PreConsumeNotSent {
                reason: Some("identity-changed"),
            });
        }
        return Err("identity-changed");
    }
    let (_temp_home, home, step3) = match source {
        CodexSource::SavedHome(home) => (None, home.as_str(), false),
        CodexSource::Step3Snapshot {
            login,
            pinned_email,
        } => {
            if !login.email.eq_ignore_ascii_case(pinned_email) {
                return Ok(SendOutcome::PreConsumeNotSent {
                    reason: Some("identity-changed"),
                });
            }
            let Ok(sanitized) = sanitized_auth_bytes(login) else {
                return Ok(SendOutcome::PreConsumeNotSent {
                    reason: Some("identity-changed"),
                });
            };
            // H2: require the reserved attempt row and verify this immutable credential's
            // binding against the approved attempt BEFORE creating any temp home or launching Codex.
            let (Some(attempt), Some(expected_binding)) = (
                write
                    .get("attemptKey")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty()),
                write
                    .get("sourceBinding")
                    .and_then(Value::as_str)
                    .filter(|s| valid_hex64(s)),
            ) else {
                return Ok(SendOutcome::PreConsumeNotSent {
                    reason: Some("identity-changed"),
                });
            };
            if !db.is_file() {
                return Ok(SendOutcome::PreConsumeNotSent {
                    reason: Some("identity-changed"),
                });
            }
            match aac_status::reset_source::attempt_matches_auth_bytes(
                db,
                account,
                attempt,
                &sanitized,
                expected_binding,
            ) {
                Ok(true) => {}
                Ok(false) => {
                    return Ok(SendOutcome::PreConsumeNotSent {
                        reason: Some("identity-changed"),
                    });
                }
                Err(_) => return Ok(SendOutcome::PreConsumeNotSent { reason: None }),
            }
            let Ok(temp) =
                SanitizedCodexHome::create(&ctx.ccs, ctx.runtime_dir.as_deref(), &sanitized)
            else {
                return Ok(SendOutcome::PreConsumeNotSent { reason: None });
            };
            let Ok(path) = temp.path_str().map(str::to_owned) else {
                return Ok(SendOutcome::PreConsumeNotSent { reason: None });
            };
            (Some((temp, path)), "", true)
        }
        CodexSource::Step3Remote { .. } => unreachable!(),
    };
    let home = _temp_home.as_ref().map_or(home, |(_, path)| path.as_str());
    if step3 {
        let bin = binary.unwrap_or_else(|| Path::new("codex"));
        return match aac_status::reset_source::codex_isolated_send_with_binary(
            home, expected, profile, &host, write, bin,
        ) {
            Ok(value) => {
                if value["outcome"] == "not-sent" {
                    return Err("host-unconfirmed");
                }
                Ok(SendOutcome::Dispatched(value))
            }
            // Any failure strictly before `account/rateLimitResetCredit/consume` proves nothing
            // was sent and clears the hold.
            Err(aac_status::reset_source::CodexSendError {
                phase: aac_status::reset_source::CodexSendPhase::BeforeConsume,
                code,
            }) => Ok(SendOutcome::PreConsumeNotSent {
                reason: match code {
                    "signed-out" => Some(STEP3_RENEWAL_DUE),
                    "identity-changed"
                    | "identity-unconfirmed"
                    | "grant-changed"
                    | "exact-grant-unavailable" => Some(code),
                    _ => None,
                },
            }),
            // Once consume may have gone out, every failure remains ambiguous.
            Err(aac_status::reset_source::CodexSendError {
                phase: aac_status::reset_source::CodexSendPhase::ConsumeDispatched,
                code,
            }) => Err(code),
        };
    }
    let result = match binary {
        None => aac_status::reset_source::dispatch(
            &json!({
                "home": home,
                "expectedAccount": expected,
                "profile": profile,
                "host": host,
                "write": write,
            })
            .to_string(),
        ),
        Some(bin) => {
            aac_status::reset_source::codex_with_binary(home, profile, &host, Some(write), bin)
        }
    };
    match result {
        Ok(value) => {
            if value["outcome"] == "not-sent" {
                return Err("host-unconfirmed");
            }
            Ok(SendOutcome::Dispatched(value))
        }
        Err(err) => Err(err),
    }
}

/// A ticketed read through the native capture transactions on the claims file.
pub(crate) fn read(ctx: &SourceContext, db: &Path, account: &str) -> Res<Value> {
    if account.starts_with("claude:") {
        let targets = claude_targets(&ctx.ccs, account)?;
        let mut last_err: Option<&'static str> = None;
        let mut captured: Option<aac_status::reset_claude_source::CapturedIdentity> = None;
        for host in &targets {
            // The configured role, not the position after filtering, decides whether this host
            // must match the identity already captured or bound on the route.
            let fallback = host.fallback;
            match read_claude_target(ctx, db, account, &host.target, fallback, captured.as_ref()) {
                Ok(snapshot) => return Ok(snapshot),
                Err(failure) => {
                    if let Some(id) = failure.captured {
                        captured = Some(id);
                    }
                    let err = failure.code;
                    if !claude_read_fallback_allowed(err) {
                        // A fallback host refusing identity matching still fails closed, but
                        // must not replace the primary host's login-required reason.
                        if fallback
                            && err == "stale-inventory"
                            && let Some(prev) = last_err
                        {
                            return Err(more_specific_claude_error(prev, err));
                        }
                        return Err(err);
                    }
                    last_err = Some(match last_err {
                        None => err,
                        Some(prev) => more_specific_claude_error(prev, err),
                    });
                }
            }
        }
        return Err(last_err.unwrap_or("credential-host-unavailable"));
    }
    let target = resolve(ctx, account)?;
    match &target {
        Target::Zai { .. } => zai::read(ctx, db, account, &target),
        Target::Codex { .. } => read_codex_target(ctx, db, account, &target, None),
        Target::Claude { .. } => Err("credential-host-unavailable"),
    }
}

/// The one provider send for an attempt the ledger began, preserving the typed boundary between
/// proven pre-consume refusals (`PreConsumeNotSent`) and dispatched sends (`Dispatched`).
pub(crate) fn send_claim(ctx: &SourceContext, db: &Path, write: &Value) -> Res<SendOutcome> {
    let account = write
        .get("routeAccount")
        .and_then(Value::as_str)
        .ok_or("shape")?;
    if account.starts_with("zai:") {
        return Ok(SendOutcome::Dispatched(zai::send(ctx, db, account, write)));
    }
    if account.starts_with("claude:") {
        // Everything before the host command is dispatched proves nothing was sent.
        let prepared = (|| -> Res<(Target, ClaudeAgent)> {
            let target = resolve_claude_for_write(&ctx.ccs, account, write)?;
            let Target::Claude { platform, .. } = &target else {
                return Err("credential-host-unavailable");
            };
            let agent = claude_agent(ctx, *platform)?;
            Ok((target, agent))
        })();
        let Ok((target, agent)) = prepared else {
            return Ok(SendOutcome::PreConsumeNotSent { reason: None });
        };
        let Target::Claude {
            platform, ssh_host, ..
        } = &target
        else {
            return Ok(SendOutcome::PreConsumeNotSent { reason: None });
        };
        let input = claude_input(&target, Some(write));
        // Dispatched from here: a failure may follow a spend, so it is an error (ambiguous).
        let command = claude_command(ctx, *platform, ssh_host.as_deref(), &agent, input.clone())
            .map_err(|_| "host-unconfirmed")?;
        return aac_status::reset_claude_source::run(&command, input, CLAIM_TIMEOUT)
            .map(SendOutcome::Dispatched)
            .map_err(|_| "host-unconfirmed");
    }
    let target = match resolve_detailed(ctx, account) {
        Ok(target) => target,
        // Any local step-3 source lookup failure happens before SSH or Codex start, so it proves
        // nothing was sent and settles `not-sent` (clearing the pending hold).
        Err(ResolveError::Step3PreSend(code)) => {
            return Ok(SendOutcome::PreConsumeNotSent {
                reason: match code {
                    STEP3_RENEWAL_DUE | STEP3_NO_LOGIN | "identity-changed" => Some(code),
                    _ => None,
                },
            });
        }
        Err(ResolveError::Legacy(err)) => return Err(err),
    };
    send_codex_target(ctx, db, account, &target, write, None)
}

/// The one provider send for an attempt the ledger began. Never retried here.
pub(crate) fn send(ctx: &SourceContext, db: &Path, write: &Value) -> Res<Value> {
    match send_claim(ctx, db, write)? {
        SendOutcome::PreConsumeNotSent {
            reason: Some(reason),
        } => Ok(json!({"outcome": "not-sent", "reason": reason})),
        SendOutcome::PreConsumeNotSent { reason: None } => Ok(json!({"outcome": "not-sent"})),
        SendOutcome::Dispatched(value) => Ok(value),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    // The off-host spelling this pins is a POSIX absolute path, which the Windows route policy
    // refuses on purpose (it requires a drive-letter path); the quoted-scalar and comment
    // decoding itself is covered on every platform by
    // aac_status::computers::quoted_ssh_paths_read_the_way_the_yaml_loader_reads_them.
    #[cfg(unix)]
    #[test]
    fn quoted_global_ssh_paths_with_comments_build_the_ssh_options() {
        // Astra review finding 2: the supported `config.yaml` spelling quotes both paths and
        // comments one. The option builder must receive the plain path, not quotes or a `#`.
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("config.yaml"),
            "agentTransportSsh:\n  identityFile: \"/mnt/aac/ssh/id_ed25519\" # mounted key\n  knownHostsFile: '/mnt/aac/ssh/known_hosts'\n",
        )
        .unwrap();
        let ctx = fixture_context(root.path());
        let route = aac_status::computers::resolve_ssh_route(root.path(), "ubuntu").unwrap();
        assert_eq!(
            connection_options_for_route(&ctx, &route).unwrap(),
            vec![
                "-o".to_owned(),
                "UserKnownHostsFile=\"/mnt/aac/ssh/known_hosts\"".to_owned(),
                "-i".to_owned(),
                "/mnt/aac/ssh/id_ed25519".to_owned(),
                "-o".to_owned(),
                "IdentitiesOnly=yes".to_owned(),
            ]
        );
    }

    fn fixture_context(ccs: &Path) -> SourceContext {
        SourceContext {
            ccs: ccs.to_path_buf(),
            package: None,
            home: ccs.as_os_str().to_os_string(),
            identity_file: None,
            known_hosts_file: None,
            hostname: "ubuntuserver".to_owned(),
            path: OsString::new(),
            user_home: Some(ccs.to_path_buf()),
            runtime_dir: None,
            dashboard_computer: Some("ubuntu"),
            log: None,
        }
    }

    #[test]
    fn default_folder_email_and_name_rules_match_the_ts_helpers() {
        for (path, expected) in [
            ("C:\\Users\\x\\AppData\\Roaming\\Claude", true),
            ("C:\\Users\\x\\AppData\\Roaming\\Claude\\\\", true),
            ("/Users/x/Library/Application Support/claude/", true),
            ("C:\\Profiles\\Claude-work", false),
            ("", false),
        ] {
            assert_eq!(default_claude_data_folder(path), expected, "{path}");
        }
        for (email, ok) in [
            ("a@b.c", true),
            ("fixture@example.com", true),
            ("a@b.", false),
            ("a@.b", false),
            ("a@@b.c", false),
            ("a b@c.d", false),
            ("@b.c", false),
            ("a@b..c", true),
        ] {
            assert_eq!(email_shape(email), ok, "{email}");
        }
        assert!(valid_codex_name("work-2"));
        for bad in [
            "",
            "default",
            "current",
            "Work",
            "_x",
            "-x",
            "a/b",
            &"a".repeat(65),
        ] {
            assert!(!valid_codex_name(bad), "{bad}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn local_computer_follows_the_shared_table() {
        assert_eq!(local_computer("ubuntuserver"), "ubuntu");
        assert_eq!(local_computer("ubuntu-agent-nas1"), "nas1");
        assert_eq!(local_computer("somebox"), "ubuntu");
        // A Windows name on a Linux host is not that computer.
        assert_eq!(local_computer("AlexisGamingPC"), "ubuntu");
    }

    #[test]
    fn unresolved_sources_keep_their_confirmed_send_outcomes() {
        let root = tempfile::tempdir().unwrap();
        let ctx = SourceContext::from_env(root.path(), None);
        let write = |account: &str| json!({"routeAccount": account});
        assert_eq!(
            send(&ctx, root.path(), &write("claude:missing")).unwrap(),
            json!({"outcome":"not-sent"})
        );
        assert_eq!(
            send(&ctx, root.path(), &write("codex:missing")).unwrap_err(),
            "credential-host-unavailable"
        );
        assert_eq!(
            send(&ctx, root.path(), &write("cursor:any")).unwrap_err(),
            "provider-read-only"
        );
    }

    #[test]
    fn the_windows_reset_command_runs_only_the_pinned_agent() {
        use base64::Engine;
        let command = windows_agent_command(&"a".repeat(64));
        let b64 = command
            .strip_prefix("powershell.exe -NoProfile -NonInteractive -EncodedCommand ")
            .unwrap();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .unwrap();
        let units: Vec<u16> = bytes
            .chunks(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let script = String::from_utf16(&units).unwrap();
        assert!(script.starts_with("$ErrorActionPreference = 'Stop'; "));
        assert!(script.contains(&format!("-ne '{}') {{ exit 87 }}", "a".repeat(64))));
        assert!(script.contains("& $f --claude-reset"));
        assert!(!script.contains("python"));
        assert!(script.ends_with("; exit $LASTEXITCODE"));
    }

    #[test]
    fn registry_validation_follows_validate_codex_profile_registry_data() {
        let ok = b"version: '1'\ndefault: work\nprofiles:\n  work:\n    type: codex\n    created: '2026-11-01T00:00:00Z'\n    last_used: null\n";
        assert!(codex_registry_profiles(ok).unwrap().contains_key("work"));
        for bad in [
            &b"profiles: []\n"[..],
            b"default: missing\nprofiles: {}\n",
            b"profiles:\n  work:\n    type: codex\n    created: x\n",
            b"profiles:\n  Work:\n    type: codex\n    created: x\n    last_used: null\n",
            b"profiles:\n  work:\n    type: claude\n    created: x\n    last_used: null\n",
            b"[1, 2]\n",
        ] {
            assert!(
                codex_registry_profiles(bad).is_none(),
                "{}",
                String::from_utf8_lossy(bad)
            );
        }
    }
    #[test]
    fn already_running_capture_never_falls_back_to_another_host() {
        // The per-account capture lease is per account, not per host: while one capture
        // runs, the read must say so honestly instead of trying the next host.
        assert!(!claude_read_fallback_allowed("already-running"));
    }

    #[test]
    fn mac_only_claude_profile_resolves_for_reset_claims() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("claude-desktop-profiles.json"),
            json!({
                "version": 1,
                "profiles": [
                    {
                        "id": "mac-only",
                        "email": "fixture@example.com",
                        "mac": {
                            "launcherName": "Claude (mac-only)",
                            "profilePath": "/Users/fixture/Library/Application Support/Claude-mac-only",
                            "sshHost": "fixture-mac"
                        }
                    },
                    {
                        "id": "mac-default",
                        "email": "default@example.com",
                        "mac": {
                            "launcherName": "Claude",
                            "profilePath": "/Users/fixture/Library/Application Support/Claude",
                            "sshHost": "fixture-mac"
                        }
                    },
                    {
                        "id": "mac-no-ssh",
                        "email": "local@example.com",
                        "mac": {
                            "launcherName": "Claude",
                            "profilePath": "/Users/fixture/Library/Application Support/Claude"
                        }
                    }
                ]
            })
            .to_string(),
        )
        .unwrap();
        let ctx = SourceContext::from_env(root.path(), None);
        let target = resolve(&ctx, "claude:mac-only").expect("mac-only profile must resolve");
        let input = claude_input(&target, None);
        assert_eq!(input["host"], "mac:fixture-mac");
        assert_eq!(input["profile"], "mac-only");
        assert_eq!(input["expectedEmail"], "fixture@example.com");
        assert_eq!(
            input["profileDir"],
            "/Users/fixture/Library/Application Support/Claude-mac-only"
        );
        assert_eq!(input["isDefault"], false);

        let default_target = resolve(&ctx, "claude:mac-default").unwrap();
        assert_eq!(claude_input(&default_target, None)["isDefault"], true);

        if cfg!(target_os = "macos") {
            let local_target = resolve(&ctx, "claude:mac-no-ssh").unwrap();
            assert_eq!(claude_input(&local_target, None)["host"], "mac:local");
        } else {
            assert_eq!(
                resolve(&ctx, "claude:mac-no-ssh").err(),
                Some("credential-host-unavailable")
            );
        }

        let cmd = mac_agent_command(&"b".repeat(64));
        assert!(cmd.contains(&format!("= '{}' ] || exit 87", "b".repeat(64))));
        assert!(cmd.ends_with(r#"exec "$f" --claude-reset"#));
        assert!(!cmd.contains("python"));
    }

    #[cfg(unix)]
    fn write_fake_ssh(bin_dir: &Path, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        let path = bin_dir.join("ssh");
        std::fs::write(&path, format!("#!/usr/bin/python3\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(unix)]
    fn test_context(root: &Path, bin_dir: &Path) -> SourceContext {
        let pkg = root.join("pkg");
        std::fs::create_dir_all(pkg.join("config")).unwrap();
        std::fs::write(
            pkg.join("config/agent-artifacts.json"),
            json!({"artifacts":[
                {"target":"x86_64-pc-windows-msvc","version":"0.1.0","sha256":"a".repeat(64),"file":"dist/agent/x86_64-pc-windows-msvc/aac-agent.exe"},
                {"target":"aarch64-apple-darwin","version":"0.1.0","sha256":"b".repeat(64),"file":"dist/agent/aarch64-apple-darwin/aac-agent"}
            ]})
            .to_string(),
        )
        .unwrap();
        let ssh_dir = root.join(".ssh");
        std::fs::create_dir_all(&ssh_dir).unwrap();
        std::fs::write(ssh_dir.join("known_hosts"), "").unwrap();
        SourceContext {
            ccs: root.to_path_buf(),
            package: Some(pkg),
            home: root.as_os_str().to_os_string(),
            identity_file: None,
            known_hosts_file: Some(ssh_dir.join("known_hosts").to_string_lossy().into_owned()),
            hostname: "ubuntuserver".to_owned(),
            path: bin_dir.as_os_str().to_os_string(),
            user_home: Some(root.to_path_buf()),
            runtime_dir: None,
            dashboard_computer: Some("ubuntu"),
            log: None,
        }
    }

    #[cfg(unix)]
    #[test]
    fn dual_host_read_falls_back_to_mac_and_send_pins_to_confirmed_host() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let bin = root.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let log_file = root.path().join("calls.jsonl");
        let win_mode = root.path().join("win-mode");
        std::fs::write(&win_mode, "down").unwrap();

        std::fs::write(
            root.path().join("claude-desktop-profiles.json"),
            json!({
                "version": 1,
                "profiles": [{
                    "id": "dual",
                    "email": "fixture@example.com",
                    "windows": {
                        "launcherName": "Claude (dual)",
                        "profilePath": "C:\\Users\\fixture\\AppData\\Roaming\\Claude-dual",
                        "sshHost": "fixture-win"
                    },
                    "mac": {
                        "launcherName": "Claude (dual)",
                        "profilePath": "/Users/fixture/Library/Application Support/Claude-dual",
                        "sshHost": "fixture-mac"
                    }
                }]
            })
            .to_string(),
        )
        .unwrap();

        let fake_ssh = format!(
            r#"import json, sys
from pathlib import Path
argv = sys.argv[1:]
if '-G' in argv:
    sys.exit(0)
sep = argv.index('--')
alias = argv[sep + 1]
remote_cmd = argv[sep + 2]
payload = json.loads(sys.stdin.buffer.read().decode('utf-8'))
req = payload['request']
with Path({log:?}).open('a', encoding='utf-8') as f:
    f.write(json.dumps({{'alias': alias, 'action': req.get('action'), 'host': req.get('host'), 'keys': sorted(payload), 'remote_cmd': remote_cmd}}) + '\n')
if alias == 'fixture-win':
    mode = Path({win_mode:?}).read_text().strip()
    if mode == 'down':
        sys.exit(255)
    if mode == 'rate-limited':
        if req.get('action') == 'capture':
            print(json.dumps({{'account': '11111111-1111-1111-1111-111111111111', 'organization': '33333333-3333-3333-3333-333333333333', 'savedLoginBinding': 'a' * 64, 'observedAtMs': 1700000000000}}))
        else:
            print(json.dumps({{'unavailable': True, 'reason': 'rate-limited'}}))
        sys.exit(0)
action = req.get('action')
if action == 'capture':
    print(json.dumps({{
        'account': '11111111-1111-1111-1111-111111111111',
        'organization': '33333333-3333-3333-3333-333333333333',
        'savedLoginBinding': 'b' * 64,
        'observedAtMs': 1700000000000,
    }}))
elif action == 'read':
    print(json.dumps({{
        'identity': {{
            'provider': 'claude',
            'account': '11111111-1111-1111-1111-111111111111',
            'organization': '33333333-3333-3333-3333-333333333333',
            'profile': 'dual',
            'host': req['host'],
        }},
        'observedAtMs': 1700000000000,
        'savedLoginBinding': 'b' * 64,
        'raw': {{
            'eligible': True,
            'grants': [{{'id': 'mac_grant', 'resets_left': 1, 'resets_total': 1, 'paused': False, 'usable_now': True, 'clears': ['five_hour']}}]
        }},
        'expiries': [None],
        'windows': {{'five_hour': 90}},
        'sourceBinding': 'c' * 64,
        'accountLabel': 'fixture@example.com',
    }}))
elif action == 'claim':
    print(json.dumps({{'outcome': 'reset'}}))
"#,
            log = log_file.to_string_lossy(),
            win_mode = win_mode.to_string_lossy(),
        );
        write_fake_ssh(&bin, &fake_ssh);

        let ctx = test_context(root.path(), &bin);
        let db = root.path().join("claims.sqlite");

        // 1. Windows unreachable -> read falls back to Mac cleanly.
        let snap = read(&ctx, &db, "claude:dual").expect("read must fall back to mac");
        assert_eq!(snap["identity"]["host"], "mac:fixture-mac");
        let calls: Vec<Value> = std::fs::read_to_string(&log_file)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[0]["alias"], "fixture-win");
        assert_eq!(calls[0]["keys"], json!(["request"]));
        assert!(
            calls[0]["remote_cmd"]
                .as_str()
                .unwrap()
                .starts_with("powershell.exe ")
        );
        assert_eq!(calls[1]["alias"], "fixture-mac");
        assert_eq!(calls[1]["action"], "capture");
        assert_eq!(calls[1]["keys"], json!(["request"]));
        assert_eq!(calls[1]["remote_cmd"], mac_agent_command(&"b".repeat(64)));
        assert_eq!(calls[2]["alias"], "fixture-mac");
        assert_eq!(calls[2]["action"], "read");

        // 2. Windows rate-limited -> must NOT silently fall back to Mac.
        std::fs::write(&win_mode, "rate-limited").unwrap();
        std::fs::remove_file(&log_file).unwrap();
        assert_eq!(read(&ctx, &db, "claude:dual").err(), Some("rate-limited"));
        let rl_calls: Vec<Value> = std::fs::read_to_string(&log_file)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert!(rl_calls.iter().all(|c| c["alias"] == "fixture-win"));

        // 3. send() with identity.host == "mac:fixture-mac" routes ONLY to fixture-mac.
        std::fs::remove_file(&log_file).unwrap();
        let write_mac = json!({
            "routeAccount": "claude:dual",
            "identity": {
                "provider": "claude",
                "account": "11111111-1111-1111-1111-111111111111",
                "organization": "33333333-3333-3333-3333-333333333333",
                "profile": "dual",
                "host": "mac:fixture-mac"
            },
            "sourceBinding": "c".repeat(64),
            "method": "claude.reset_rate_limits",
            "body": {"program": "cedar_ember", "grant_id": "mac_grant", "request_id": "req-1"}
        });
        assert_eq!(
            send(&ctx, &db, &write_mac).unwrap(),
            json!({"outcome": "reset"})
        );
        let send_calls: Vec<Value> = std::fs::read_to_string(&log_file)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(send_calls.len(), 1);
        assert_eq!(send_calls[0]["alias"], "fixture-mac");
        assert_eq!(send_calls[0]["action"], "claim");

        // 4. send() pinned to a missing host refuses as not-sent without spawning ssh.
        std::fs::remove_file(&log_file).unwrap();
        let mut wrong_host = write_mac.clone();
        wrong_host["identity"]["host"] = json!("mac:other-mac");
        assert_eq!(
            send(&ctx, &db, &wrong_host).unwrap(),
            json!({"outcome": "not-sent"})
        );
        assert!(!log_file.exists());
    }

    #[cfg(unix)]
    struct DualClaudeFixture {
        _root: tempfile::TempDir,
        ctx: SourceContext,
        db: PathBuf,
        log_file: PathBuf,
        state_file: PathBuf,
    }

    #[cfg(unix)]
    impl DualClaudeFixture {
        fn new(initial_state: Value) -> Self {
            use std::os::unix::fs::PermissionsExt;
            let root = tempfile::tempdir().unwrap();
            std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
            let bin = root.path().join("bin");
            std::fs::create_dir_all(&bin).unwrap();
            let log_file = root.path().join("calls.jsonl");
            let state_file = root.path().join("state.json");
            std::fs::write(&state_file, initial_state.to_string()).unwrap();

            std::fs::write(
                root.path().join("claude-desktop-profiles.json"),
                json!({
                    "version": 1,
                    "profiles": [{
                        "id": "dual",
                        "email": "fixture@example.com",
                        "windows": {
                            "launcherName": "Claude (dual)",
                            "profilePath": "C:\\Users\\fixture\\AppData\\Roaming\\Claude-dual",
                            "sshHost": "fixture-win"
                        },
                        "mac": {
                            "launcherName": "Claude (dual)",
                            "profilePath": "/Users/fixture/Library/Application Support/Claude-dual",
                            "sshHost": "fixture-mac"
                        }
                    }]
                })
                .to_string(),
            )
            .unwrap();

            let fake_ssh = format!(
                r#"import json, sys
from pathlib import Path
argv = sys.argv[1:]
if '-G' in argv:
    sys.exit(0)
sep = argv.index('--')
alias = argv[sep + 1]
payload = json.loads(sys.stdin.buffer.read().decode('utf-8'))
req = payload['request']
action = req.get('action')
with Path({log:?}).open('a', encoding='utf-8') as f:
    f.write(json.dumps({{'alias': alias, 'action': action, 'host': req.get('host')}}) + '\n')
state = json.loads(Path({state:?}).read_text(encoding='utf-8'))
cfg = state['win' if alias == 'fixture-win' else 'mac']
mode = cfg['mode']
acct = cfg['account']
org = cfg['org']
binding = cfg['binding']
grant_id = cfg['grantId']
resets_left = cfg['resetsLeft']
capture_reasons = {{
    'capture-signed-out': 'signed-out',
    'capture-ambiguous-code': 'ambiguous-code-login',
    'capture-identity-unconfirmed': 'identity-unconfirmed',
    'capture-no-matching-code': 'no-matching-code-login',
}}
if action == 'capture':
    if mode == 'capture-down':
        sys.exit(255)
    if mode == 'capture-unavailable':
        print(json.dumps({{'unavailable': True}}))
        sys.exit(0)
    if mode in capture_reasons:
        print(json.dumps({{'unavailable': True, 'reason': capture_reasons[mode]}}))
        sys.exit(0)
    print(json.dumps({{
        'account': acct,
        'organization': org,
        'savedLoginBinding': binding,
        'observedAtMs': 1700000000000,
    }}))
    sys.exit(0)
if action == 'read':
    if mode == 'read-unavailable':
        print(json.dumps({{'unavailable': True}}))
        sys.exit(0)
    if mode == 'read-ambiguous':
        print(json.dumps({{'unavailable': True, 'outcome': 'ambiguous'}}))
        sys.exit(0)
    if mode == 'read-down':
        sys.exit(255)
    if mode == 'read-signed-out':
        print(json.dumps({{'unavailable': True, 'reason': 'signed-out'}}))
        sys.exit(0)
    if mode == 'read-no-matching-code':
        print(json.dumps({{'unavailable': True, 'reason': 'no-matching-code-login'}}))
        sys.exit(0)
    if mode == 'read-rate-limited':
        print(json.dumps({{'unavailable': True, 'reason': 'rate-limited'}}))
        sys.exit(0)
    print(json.dumps({{
        'identity': {{
            'provider': 'claude',
            'account': acct,
            'organization': org,
            'profile': 'dual',
            'host': req['host'],
        }},
        'observedAtMs': 1700000000000,
        'savedLoginBinding': binding,
        'raw': {{
            'eligible': True,
            'grants': [{{
                'id': grant_id,
                'resets_left': resets_left,
                'resets_total': resets_left,
                'paused': False,
                'usable_now': True,
                'clears': ['five_hour'],
            }}]
        }},
        'expiries': [None],
        'windows': {{'five_hour': 75}},
        'sourceBinding': 'c' * 64,
        'accountLabel': 'fixture@example.com',
    }}))
"#,
                log = log_file.to_string_lossy(),
                state = state_file.to_string_lossy(),
            );
            write_fake_ssh(&bin, &fake_ssh);
            let ctx = test_context(root.path(), &bin);
            let db = root.path().join("claims.sqlite");
            Self {
                _root: root,
                ctx,
                db,
                log_file,
                state_file,
            }
        }

        fn set_state(&self, state: Value) {
            std::fs::write(&self.state_file, state.to_string()).unwrap();
        }

        /// Rewrite the `dual` profile: `windows` is `None` (Mac-only), `Some(false)` (a
        /// local-only Windows launcher with no `sshHost`) or `Some(true)` (Windows over SSH).
        fn set_profile(&self, windows: Option<bool>) {
            let mut profile = json!({
                "id": "dual",
                "email": "fixture@example.com",
                "mac": {
                    "launcherName": "Claude (dual)",
                    "profilePath": "/Users/fixture/Library/Application Support/Claude-dual",
                    "sshHost": "fixture-mac"
                }
            });
            if let Some(ssh) = windows {
                let mut launcher = json!({
                    "launcherName": "Claude (dual)",
                    "profilePath": "C:\\Users\\fixture\\AppData\\Roaming\\Claude-dual"
                });
                if ssh {
                    launcher["sshHost"] = json!("fixture-win");
                }
                profile["windows"] = launcher;
            }
            std::fs::write(
                self.ctx.ccs.join("claude-desktop-profiles.json"),
                json!({"version": 1, "profiles": [profile]}).to_string(),
            )
            .unwrap();
        }

        fn take_calls(&self) -> Vec<Value> {
            let text = std::fs::read_to_string(&self.log_file).unwrap_or_default();
            let _ = std::fs::remove_file(&self.log_file);
            text.lines()
                .filter(|line| !line.trim().is_empty())
                .map(|line| serde_json::from_str(line).unwrap())
                .collect()
        }
    }

    #[cfg(unix)]
    fn canonical_claude_key(account: &str, organization: &str) -> String {
        aac_core::sha256_hex(serde_json::to_vec(&json!(["claude", account, organization])).unwrap())
    }

    #[cfg(unix)]
    #[test]
    fn dual_host_pinned_read_unavailable_returns_stale_inventory_with_zero_mac_calls() {
        const ACCT_A: &str = "11111111-1111-1111-1111-111111111111";
        const ORG_W: &str = "33333333-3333-3333-3333-333333333333";
        const ORG_M: &str = "44444444-4444-4444-4444-444444444444";

        for win_mode in ["read-unavailable", "read-ambiguous"] {
            let fixture = DualClaudeFixture::new(json!({
                "win": {
                    "mode": win_mode,
                    "account": ACCT_A,
                    "org": ORG_W,
                    "binding": "a".repeat(64),
                    "grantId": "win_grant",
                    "resetsLeft": 1
                },
                "mac": {
                    "mode": "ok",
                    "account": ACCT_A,
                    "org": ORG_M,
                    "binding": "b".repeat(64),
                    "grantId": "mac_other_org_grant",
                    "resetsLeft": 3
                }
            }));

            assert_eq!(
                read(&fixture.ctx, &fixture.db, "claude:dual"),
                Err("stale-inventory"),
                "mode {win_mode}"
            );
            let calls = fixture.take_calls();
            assert_eq!(calls.len(), 2, "mode {win_mode}: {calls:?}");
            assert_eq!(calls[0]["alias"], "fixture-win");
            assert_eq!(calls[0]["action"], "capture");
            assert_eq!(calls[1]["alias"], "fixture-win");
            assert_eq!(calls[1]["action"], "read");
            assert!(
                calls.iter().all(|c| c["alias"] != "fixture-mac"),
                "mode {win_mode} must make zero Mac calls: {calls:?}"
            );

            let store = aac_status::reset::Store::open(&fixture.db).unwrap();
            let pending = store.pending("claude:dual", 1700000000000).unwrap();
            assert_eq!(
                pending["canonicalAccountKey"],
                canonical_claude_key(ACCT_A, ORG_W),
                "recovery must stay bound to Windows's captured organization W"
            );
            assert_ne!(
                pending["canonicalAccountKey"],
                canonical_claude_key(ACCT_A, ORG_M)
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn dual_host_fallback_with_different_organization_keeps_the_primary_login_state() {
        const ACCT_A: &str = "11111111-1111-1111-1111-111111111111";
        const ACCT_B: &str = "22222222-2222-2222-2222-222222222222";
        const ORG_W: &str = "33333333-3333-3333-3333-333333333333";
        const ORG_M: &str = "44444444-4444-4444-4444-444444444444";

        // 1. Within-read fallback after Windows captured W (SSH drop, signed-out, or missing
        // Code login on pinned read). A Mac on another account or organization refuses the
        // binding, but the Windows login-required reason survives that refusal.
        for (win_mode, mac_acct, mac_org, expected) in [
            ("read-down", ACCT_A, ORG_M, "stale-inventory"),
            ("read-signed-out", ACCT_A, ORG_M, "signed-out"),
            (
                "read-no-matching-code",
                ACCT_A,
                ORG_M,
                "no-matching-code-login",
            ),
            ("read-down", ACCT_B, ORG_W, "stale-inventory"),
        ] {
            let fixture = DualClaudeFixture::new(json!({
                "win": {
                    "mode": win_mode,
                    "account": ACCT_A,
                    "org": ORG_W,
                    "binding": "a".repeat(64),
                    "grantId": "win_grant",
                    "resetsLeft": 1
                },
                "mac": {
                    "mode": "ok",
                    "account": mac_acct,
                    "org": mac_org,
                    "binding": "b".repeat(64),
                    "grantId": "mac_other_org_grant",
                    "resetsLeft": 3
                }
            }));

            assert_eq!(
                read(&fixture.ctx, &fixture.db, "claude:dual"),
                Err(expected),
                "within-read fallback ({win_mode}, {mac_acct}, {mac_org}) must fail closed with {expected}"
            );
            let calls = fixture.take_calls();
            assert!(
                !calls
                    .iter()
                    .any(|c| c["alias"] == "fixture-mac" && c["action"] == "read"),
                "Mac must never run a provider read after mismatched capture: {calls:?}"
            );
            let store = aac_status::reset::Store::open(&fixture.db).unwrap();
            let pending = store.pending("claude:dual", 1700000000000).unwrap();
            assert_eq!(
                pending["canonicalAccountKey"],
                canonical_claude_key(ACCT_A, ORG_W),
                "mismatched fallback must not overwrite the route binding"
            );
        }

        // 2. Prior-read binding on Windows followed by genuine Windows loss on capture, with Mac on another org.
        let fixture = DualClaudeFixture::new(json!({
            "win": {
                "mode": "ok",
                "account": ACCT_A,
                "org": ORG_W,
                "binding": "a".repeat(64),
                "grantId": "win_grant",
                "resetsLeft": 1
            },
            "mac": {
                "mode": "ok",
                "account": ACCT_A,
                "org": ORG_M,
                "binding": "b".repeat(64),
                "grantId": "mac_other_org_grant",
                "resetsLeft": 3
            }
        }));
        let initial = read(&fixture.ctx, &fixture.db, "claude:dual").unwrap();
        let initial_snap: aac_status::reset::Snapshot = serde_json::from_value(initial).unwrap();
        let mut store = aac_status::reset::Store::open(&fixture.db).unwrap();
        let inv = store
            .inventory("claude:dual", &initial_snap, 1700000000000, &"1".repeat(64))
            .unwrap();
        assert_eq!(inv["status"], "ok");
        assert_eq!(
            inv["canonicalAccountKey"],
            canonical_claude_key(ACCT_A, ORG_W)
        );
        let _ = fixture.take_calls();

        fixture.set_state(json!({
            "win": {
                "mode": "capture-down",
                "account": ACCT_A,
                "org": ORG_W,
                "binding": "a".repeat(64),
                "grantId": "win_grant",
                "resetsLeft": 1
            },
            "mac": {
                "mode": "ok",
                "account": ACCT_A,
                "org": ORG_M,
                "binding": "b".repeat(64),
                "grantId": "mac_other_org_grant",
                "resetsLeft": 3
            }
        }));
        assert_eq!(
            read(&fixture.ctx, &fixture.db, "claude:dual"),
            Err("stale-inventory")
        );
        let calls = fixture.take_calls();
        assert_eq!(calls.len(), 2, "{calls:?}");
        assert_eq!(calls[0]["alias"], "fixture-win");
        assert_eq!(calls[0]["action"], "capture");
        assert_eq!(calls[1]["alias"], "fixture-mac");
        assert_eq!(calls[1]["action"], "capture");
        let pending = store.pending("claude:dual", 1700000000000).unwrap();
        assert_eq!(
            pending["canonicalAccountKey"],
            canonical_claude_key(ACCT_A, ORG_W)
        );
    }

    #[cfg(unix)]
    #[test]
    fn dual_host_fallback_login_state_or_refusal_never_replaces_the_primary_login_state() {
        const ACCT_A: &str = "11111111-1111-1111-1111-111111111111";
        const ORG_W: &str = "33333333-3333-3333-3333-333333333333";

        for (win_mode, mac_mode, expected) in [
            ("capture-signed-out", "capture-ambiguous-code", "signed-out"),
            (
                "capture-signed-out",
                "capture-identity-unconfirmed",
                "signed-out",
            ),
            ("capture-signed-out", "read-no-matching-code", "signed-out"),
            (
                "capture-signed-out",
                "capture-no-matching-code",
                "signed-out",
            ),
            (
                "capture-no-matching-code",
                "capture-signed-out",
                "no-matching-code-login",
            ),
            (
                "read-no-matching-code",
                "capture-signed-out",
                "no-matching-code-login",
            ),
            ("read-signed-out", "capture-ambiguous-code", "signed-out"),
            ("capture-signed-out", "read-rate-limited", "rate-limited"),
            (
                "capture-down",
                "capture-ambiguous-code",
                "ambiguous-code-login",
            ),
            ("capture-down", "capture-signed-out", "signed-out"),
        ] {
            let fixture = DualClaudeFixture::new(json!({
                "win": {
                    "mode": win_mode,
                    "account": ACCT_A,
                    "org": ORG_W,
                    "binding": "a".repeat(64),
                    "grantId": "win_grant",
                    "resetsLeft": 1
                },
                "mac": {
                    "mode": mac_mode,
                    "account": ACCT_A,
                    "org": ORG_W,
                    "binding": "b".repeat(64),
                    "grantId": "mac_grant",
                    "resetsLeft": 3
                }
            }));
            assert_eq!(
                read(&fixture.ctx, &fixture.db, "claude:dual"),
                Err(expected),
                "windows {win_mode}, mac {mac_mode}"
            );
            let calls = fixture.take_calls();
            assert!(
                calls.iter().any(|c| c["alias"] == "fixture-mac"),
                "windows {win_mode} must fall back to the Mac: {calls:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn dual_host_genuine_host_loss_falls_back_when_mac_matches_account_and_org() {
        const ACCT_A: &str = "11111111-1111-1111-1111-111111111111";
        const ORG_W: &str = "33333333-3333-3333-3333-333333333333";

        let fixture = DualClaudeFixture::new(json!({
            "win": {
                "mode": "ok",
                "account": ACCT_A,
                "org": ORG_W,
                "binding": "a".repeat(64),
                "grantId": "win_grant",
                "resetsLeft": 1
            },
            "mac": {
                "mode": "ok",
                "account": ACCT_A,
                "org": ORG_W,
                "binding": "b".repeat(64),
                "grantId": "mac_same_org_grant",
                "resetsLeft": 2
            }
        }));

        let first = read(&fixture.ctx, &fixture.db, "claude:dual").unwrap();
        let first_snap: aac_status::reset::Snapshot = serde_json::from_value(first).unwrap();
        let mut store = aac_status::reset::Store::open(&fixture.db).unwrap();
        let inv1 = store
            .inventory("claude:dual", &first_snap, 1700000000000, &"1".repeat(64))
            .unwrap();
        assert_eq!(inv1["status"], "ok");
        assert_eq!(
            inv1["canonicalAccountKey"],
            canonical_claude_key(ACCT_A, ORG_W)
        );
        let _ = fixture.take_calls();

        for (step, win_mode) in [
            ("2", "capture-down"),
            ("3", "capture-unavailable"),
            ("4", "read-down"),
        ] {
            fixture.set_state(json!({
                "win": {
                    "mode": win_mode,
                    "account": ACCT_A,
                    "org": ORG_W,
                    "binding": "a".repeat(64),
                    "grantId": "win_grant",
                    "resetsLeft": 1
                },
                "mac": {
                    "mode": "ok",
                    "account": ACCT_A,
                    "org": ORG_W,
                    "binding": "b".repeat(64),
                    "grantId": "mac_same_org_grant",
                    "resetsLeft": 2
                }
            }));
            let fallback = read(&fixture.ctx, &fixture.db, "claude:dual").unwrap_or_else(|e| {
                panic!("mode {win_mode} should fall back to matching Mac: {e}")
            });
            assert_eq!(fallback["identity"]["host"], "mac:fixture-mac");
            assert_eq!(fallback["identity"]["account"], ACCT_A);
            assert_eq!(fallback["identity"]["organization"], ORG_W);
            let snap: aac_status::reset::Snapshot = serde_json::from_value(fallback).unwrap();
            let inv = store
                .inventory("claude:dual", &snap, 1700000000000, &step.repeat(64))
                .unwrap();
            assert_eq!(inv["status"], "ok");
            assert_eq!(
                inv["canonicalAccountKey"],
                canonical_claude_key(ACCT_A, ORG_W)
            );
            assert_eq!(inv["grants"][0]["resetsLeft"], 2);
            let _ = fixture.take_calls();
        }
    }
    #[cfg(unix)]
    fn dual_state(win: (&str, &str, &str), mac: (&str, &str, &str)) -> Value {
        json!({
            "win": {
                "mode": win.0,
                "account": win.1,
                "org": win.2,
                "binding": "a".repeat(64),
                "grantId": "win_grant",
                "resetsLeft": 1
            },
            "mac": {
                "mode": mac.0,
                "account": mac.1,
                "org": mac.2,
                "binding": "b".repeat(64),
                "grantId": "mac_grant",
                "resetsLeft": 3
            }
        })
    }

    /// Release 66 deep review, finding 1: a dual-host profile bound on Windows whose Windows
    /// launcher then loses its `sshHost`. Linux cannot run that local-only Windows target, so
    /// the Mac is the only runnable host, but it keeps its configured fallback role: a Mac on
    /// another organization, or another account under the same email, never replaces the bound
    /// canonical key and never runs a provider read.
    #[cfg(unix)]
    #[test]
    fn local_only_windows_launcher_keeps_the_mac_a_fallback_for_a_bound_route() {
        const ACCT_A: &str = "11111111-1111-1111-1111-111111111111";
        const ACCT_B: &str = "22222222-2222-2222-2222-222222222222";
        const ORG_W: &str = "33333333-3333-3333-3333-333333333333";
        const ORG_M: &str = "44444444-4444-4444-4444-444444444444";

        for (mac_acct, mac_org) in [(ACCT_A, ORG_M), (ACCT_B, ORG_W)] {
            let fixture =
                DualClaudeFixture::new(dual_state(("ok", ACCT_A, ORG_W), ("ok", ACCT_A, ORG_W)));
            let first = read(&fixture.ctx, &fixture.db, "claude:dual").unwrap();
            assert_eq!(first["identity"]["host"], "windows:fixture-win");
            let first_snap: aac_status::reset::Snapshot = serde_json::from_value(first).unwrap();
            let mut store = aac_status::reset::Store::open(&fixture.db).unwrap();
            let inv = store
                .inventory("claude:dual", &first_snap, 1700000000000, &"1".repeat(64))
                .unwrap();
            assert_eq!(inv["status"], "ok");
            let bound = canonical_claude_key(ACCT_A, ORG_W);
            assert_eq!(inv["canonicalAccountKey"], bound);
            let _ = fixture.take_calls();

            fixture.set_profile(Some(false));
            fixture.set_state(dual_state(("ok", ACCT_A, ORG_W), ("ok", mac_acct, mac_org)));
            assert_eq!(
                read(&fixture.ctx, &fixture.db, "claude:dual").map(|snap| snap["identity"].clone()),
                Err("stale-inventory"),
                "a mismatched Mac ({mac_acct}, {mac_org}) must fail closed with no snapshot or grants"
            );
            let calls = fixture.take_calls();
            assert_eq!(calls.len(), 1, "{calls:?}");
            assert_eq!(calls[0]["alias"], "fixture-mac");
            assert_eq!(calls[0]["action"], "capture");
            assert!(
                !calls.iter().any(|c| c["action"] == "read"),
                "the Mac must never run a provider read: {calls:?}"
            );
            let pending = store.pending("claude:dual", 1700000000000).unwrap();
            assert_eq!(pending["canonicalAccountKey"], bound);
            assert!(pending.get("reason").is_none(), "{pending}");
        }
    }

    /// The success control for the local-only Windows launcher: a Mac on the bound account and
    /// organization still serves the route as its fallback.
    #[cfg(unix)]
    #[test]
    fn local_only_windows_launcher_still_falls_back_to_a_matching_mac() {
        const ACCT_A: &str = "11111111-1111-1111-1111-111111111111";
        const ORG_W: &str = "33333333-3333-3333-3333-333333333333";

        let fixture =
            DualClaudeFixture::new(dual_state(("ok", ACCT_A, ORG_W), ("ok", ACCT_A, ORG_W)));
        let first = read(&fixture.ctx, &fixture.db, "claude:dual").unwrap();
        let first_snap: aac_status::reset::Snapshot = serde_json::from_value(first).unwrap();
        let mut store = aac_status::reset::Store::open(&fixture.db).unwrap();
        store
            .inventory("claude:dual", &first_snap, 1700000000000, &"1".repeat(64))
            .unwrap();
        let _ = fixture.take_calls();

        fixture.set_profile(Some(false));
        let snapshot = read(&fixture.ctx, &fixture.db, "claude:dual").unwrap();
        assert_eq!(snapshot["identity"]["host"], "mac:fixture-mac");
        assert_eq!(snapshot["identity"]["account"], ACCT_A);
        assert_eq!(snapshot["identity"]["organization"], ORG_W);
        let calls = fixture.take_calls();
        assert!(
            calls.iter().all(|c| c["alias"] == "fixture-mac"),
            "{calls:?}"
        );
        let snap: aac_status::reset::Snapshot = serde_json::from_value(snapshot).unwrap();
        let inv = store
            .inventory("claude:dual", &snap, 1700000000000, &"2".repeat(64))
            .unwrap();
        assert_eq!(inv["status"], "ok");
        assert_eq!(
            inv["canonicalAccountKey"],
            canonical_claude_key(ACCT_A, ORG_W)
        );
        assert_eq!(inv["grants"][0]["resetsLeft"], 3);
    }

    /// A Mac-only profile has no primary ahead of it, so the Mac stays primary: it binds the
    /// route on its first read and a later capture on another organization rebinds it the way
    /// any primary host does.
    #[cfg(unix)]
    #[test]
    fn mac_only_profile_keeps_the_mac_primary() {
        const ACCT_A: &str = "11111111-1111-1111-1111-111111111111";
        const ORG_W: &str = "33333333-3333-3333-3333-333333333333";
        const ORG_M: &str = "44444444-4444-4444-4444-444444444444";

        let fixture =
            DualClaudeFixture::new(dual_state(("ok", ACCT_A, ORG_W), ("ok", ACCT_A, ORG_W)));
        fixture.set_profile(None);
        let first = read(&fixture.ctx, &fixture.db, "claude:dual").unwrap();
        assert_eq!(first["identity"]["host"], "mac:fixture-mac");
        let first_snap: aac_status::reset::Snapshot = serde_json::from_value(first).unwrap();
        let mut store = aac_status::reset::Store::open(&fixture.db).unwrap();
        let inv = store
            .inventory("claude:dual", &first_snap, 1700000000000, &"1".repeat(64))
            .unwrap();
        assert_eq!(inv["status"], "ok");
        assert_eq!(
            inv["canonicalAccountKey"],
            canonical_claude_key(ACCT_A, ORG_W)
        );
        let calls = fixture.take_calls();
        assert!(
            calls.iter().all(|c| c["alias"] == "fixture-mac"),
            "{calls:?}"
        );

        fixture.set_state(dual_state(("ok", ACCT_A, ORG_W), ("ok", ACCT_A, ORG_M)));
        let moved = read(&fixture.ctx, &fixture.db, "claude:dual")
            .unwrap_or_else(|e| panic!("a Mac-only primary must rebind, got {e}"));
        assert_eq!(moved["identity"]["organization"], ORG_M);
        let pending = store.pending("claude:dual", 1700000000000).unwrap();
        assert_eq!(
            pending["canonicalAccountKey"],
            canonical_claude_key(ACCT_A, ORG_M)
        );
    }

    /// A synthetic Codex `auth.json`: an id_token naming `account` and `email`, an access token
    /// expiring at `expires_s` and the `last_refresh` stamp (omitted when `None`).
    fn codex_auth(account: &str, email: &str, expires_s: i64, renewed: Option<&str>) -> String {
        use base64::Engine;
        let encode = |value: Value| {
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(value.to_string())
        };
        let jwt =
            |claims: Value| format!("{}.{}.c2ln", encode(json!({"alg":"none"})), encode(claims));
        let mut auth = json!({"tokens":{
            "id_token": jwt(json!({"email":email,"https://api.openai.com/auth":{"chatgpt_account_id":account}})),
            "access_token": jwt(json!({"exp":expires_s})),
            "refresh_token": "synthetic-test-refresh-strip-me",
            "account_id": account,
        }});
        if let Some(renewed) = renewed {
            auth["last_refresh"] = json!(renewed);
        }
        auth.to_string()
    }

    /// The agent inventory's identity key for a login with only an account and an email.
    fn identity_key(account: &str, email: &str) -> String {
        aac_core::sha256_hex(
            serde_json::to_vec(&json!(["codex", [account, null, null, null, email]])).unwrap(),
        )
    }

    fn stamp(at_ms: i64) -> String {
        chrono::DateTime::from_timestamp_millis(at_ms)
            .unwrap()
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    }

    const WORK: (&str, &str) = ("acct-work", "work@example.test");
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    const OTHER: (&str, &str) = ("acct-other", "other@example.test");

    /// A fixture home with the registered `work` profile. With `pins`, its saved copy (signed in
    /// to WORK) is quarantined by the real step 3 command and the switch names those pins.
    struct Step3 {
        root: tempfile::TempDir,
    }

    impl Step3 {
        fn new(pins: Option<Vec<(&str, (&str, &str))>>) -> Self {
            let root = tempfile::tempdir().unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700))
                    .unwrap();
            }
            let fixture = Self { root };
            let ccs = fixture.ccs();
            let instance = ccs.join("codex-instances/work");
            std::fs::create_dir_all(&instance).unwrap();
            let later = (now_ms() / 1000) + 86_400;
            std::fs::write(
                instance.join("auth.json"),
                codex_auth(WORK.0, WORK.1, later, Some(&stamp(now_ms()))),
            )
            .unwrap();
            std::fs::write(
                ccs.join("codex-profiles.yaml"),
                b"version: '1'\ndefault: work\nprofiles:\n  work:\n    type: codex\n    created: '2026-11-01T00:00:00Z'\n    last_used: null\n",
            )
            .unwrap();
            if let Some(pins) = pins {
                let places = aac_files::login_rollback::Places {
                    home: fixture.root.path().to_path_buf(),
                    ccs: ccs.clone(),
                };
                let switch = aac_files::login_rollback::Switch {
                    version: 1,
                    since: "2026-11-27T18:00:00Z".into(),
                    codex: Some(
                        pins.into_iter()
                            .map(|(name, (account, email))| {
                                (
                                    name.to_owned(),
                                    aac_files::login_rollback::CodexPin {
                                        identity: identity_key(account, email),
                                        email: email.into(),
                                    },
                                )
                            })
                            .collect(),
                    ),
                    claude_renewal_host: None,
                };
                aac_files::login_rollback::quarantine(
                    &places,
                    &[aac_files::login_rollback::Planned {
                        kind: aac_files::login_rollback::Kind::CodexSaved,
                        profile: "work".into(),
                    }],
                    Some(&switch),
                    "2026-11-27T18:00:00Z",
                    "restore",
                )
                .unwrap();
                assert!(
                    !instance.join("auth.json").exists(),
                    "the saved copy was quarantined"
                );
            }
            fixture
        }

        fn ccs(&self) -> PathBuf {
            self.root.path().join(".ccs")
        }

        /// A T3 instance's own Codex login, `~/.codex-t3/<name>`.
        fn t3_login(
            &self,
            name: &str,
            who: (&str, &str),
            expires_ms: i64,
            renewed: Option<i64>,
        ) -> PathBuf {
            let folder = self.root.path().join(".codex-t3").join(name);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(
                folder.join("auth.json"),
                codex_auth(
                    who.0,
                    who.1,
                    expires_ms / 1000,
                    renewed.map(stamp).as_deref(),
                ),
            )
            .unwrap();
            folder
        }

        /// The source as the service builds it, with the fixture as HOME (never the real one).
        fn ctx(&self) -> SourceContext {
            let mut ctx = SourceContext::from_env(&self.ccs(), None);
            ctx.user_home = Some(self.root.path().to_path_buf());
            ctx.runtime_dir = None;
            ctx.dashboard_computer = Some("ubuntu");
            ctx
        }

        fn resolved(&self) -> Res<(String, String, Option<String>)> {
            match resolve(&self.ctx(), "codex:work")? {
                Target::Codex {
                    source: CodexSource::SavedHome(home),
                    account,
                    ..
                } => Ok((home, account, None)),
                Target::Codex {
                    source:
                        CodexSource::Step3Snapshot {
                            login,
                            pinned_email,
                        },
                    account,
                    ..
                } => Ok((
                    login.folder.to_str().unwrap().to_owned(),
                    account,
                    Some(pinned_email),
                )),
                _ => Err("not-codex"),
            }
        }
    }

    const DAY_MS: i64 = 86_400_000;

    /// Switch on and a T3 instance signed in to the pinned account: reset reads and sends use
    /// that T3 login (folder, account and pinned email), never the retired saved copy.
    #[cfg(target_os = "linux")]
    #[test]
    fn step3_reset_claims_use_the_pinned_t3_login() {
        let fixture = Step3::new(Some(vec![("work", WORK)]));
        let now = now_ms();
        fixture.t3_login("other", OTHER, now + DAY_MS, Some(now));
        let t3 = fixture.t3_login("work", WORK, now + DAY_MS, Some(now));
        assert_eq!(
            fixture.resolved(),
            Ok((
                t3.to_str().unwrap().to_owned(),
                WORK.0.to_owned(),
                Some(WORK.1.to_owned())
            ))
        );
    }

    /// Another account's T3 login is never used for a pinned profile, even with the same email.
    #[cfg(target_os = "linux")]
    #[test]
    fn step3_reset_claims_refuse_another_accounts_t3_login() {
        let fixture = Step3::new(Some(vec![("work", WORK)]));
        let now = now_ms();
        fixture.t3_login("other", OTHER, now + DAY_MS, Some(now));
        fixture.t3_login(
            "same-email",
            ("acct-elsewhere", WORK.1),
            now + DAY_MS,
            Some(now),
        );
        assert_eq!(fixture.resolved(), Err("step3-reset-unavailable"));
        let db = fixture.root.path().join("claims.sqlite");
        assert_eq!(
            read(&fixture.ctx(), &db, "codex:work").err(),
            Some("step3-reset-unavailable")
        );
    }

    /// No pin for the profile, or no T3 login at all: the honest step 3 refusal, and the saved
    /// copy is never a fallback.
    #[test]
    fn step3_reset_claims_without_a_pinned_t3_login_are_refused() {
        let unpinned = Step3::new(Some(vec![("gmail", WORK)]));
        let now = now_ms();
        unpinned.t3_login("work", WORK, now + DAY_MS, Some(now));
        assert_eq!(unpinned.resolved(), Err("step3-reset-unavailable"));
        let no_login = Step3::new(Some(vec![("work", WORK)]));
        assert_eq!(no_login.resolved(), Err("step3-reset-unavailable"));
    }

    /// AAC never starts Codex on a T3 login Codex would renew: an access token close to expiry,
    /// an old or missing last renewal.
    #[cfg(target_os = "linux")]
    #[test]
    fn step3_reset_claims_never_run_codex_on_a_login_due_for_renewal() {
        let now = now_ms();
        for (expires, renewed) in [
            (now + 5 * 60_000, Some(now)),
            (now + DAY_MS, Some(now - 8 * DAY_MS)),
            (now + DAY_MS, None),
        ] {
            let fixture = Step3::new(Some(vec![("work", WORK)]));
            let t3 = fixture.t3_login("work", WORK, expires, renewed);
            let before = std::fs::read(t3.join("auth.json")).unwrap();
            assert_eq!(
                fixture.resolved(),
                Err("step3-reset-renewal-due"),
                "{expires} {renewed:?}"
            );
            assert_eq!(
                std::fs::read(t3.join("auth.json")).unwrap(),
                before,
                "never written"
            );
        }
    }

    /// Switch off: the saved copy, exactly as before step 3, even when a T3 login is there.
    #[test]
    fn without_the_switch_reset_claims_use_the_saved_copy() {
        let fixture = Step3::new(None);
        let now = now_ms();
        fixture.t3_login("work", WORK, now + DAY_MS, Some(now));
        let saved = fixture.ccs().join("codex-instances").join("work");
        assert_eq!(
            fixture.resolved(),
            Ok((saved.to_str().unwrap().to_owned(), WORK.0.to_owned(), None))
        );
    }

    /// A damaged switch reads nothing.
    #[test]
    fn a_damaged_switch_refuses_reset_claims() {
        let fixture = Step3::new(None);
        let path = fixture.ccs().join("logins-step3.json");
        std::fs::write(&path, b"{\"version\":2}").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        assert_eq!(fixture.resolved(), Err("credential-host-unavailable"));
    }

    /// M1: T3 switches `~/.codex-t3/work/auth.json` to account B between lookup and launch, or
    /// rotates account A's tokens between `begin` and `send`. Codex must NEVER start on account B,
    /// NEVER run in T3's live home, NEVER start on a stale binding, and always delete its temp home.
    #[cfg(target_os = "linux")]
    #[test]
    fn step3_m1_t3_swap_between_lookup_and_launch_never_starts_codex_on_account_b() {
        use std::os::unix::fs::PermissionsExt;

        let fixture = Step3::new(Some(vec![("work", WORK)]));
        let now = now_ms();
        let t3 = fixture.t3_login("work", WORK, now + DAY_MS, Some(now));
        let ctx = fixture.ctx();
        let target = resolve(&ctx, "codex:work").unwrap();

        // T3 signs in as Account B between lookup and launch!
        let swapped_bytes = codex_auth(OTHER.0, OTHER.1, (now + DAY_MS) / 1000, Some(&stamp(now)));
        std::fs::write(t3.join("auth.json"), &swapped_bytes).unwrap();

        let launched_log = fixture.root.path().join("launched-accounts.jsonl");
        let consume_log = fixture.root.path().join("consumed.jsonl");
        let fake_codex = fixture.root.path().join("fake-codex-m1");
        std::fs::write(
            &fake_codex,
            format!(
                r#"#!/usr/bin/python3
import json, os, stat, sys
home = os.environ['CODEX_HOME']
auth = json.load(open(os.path.join(home, 'auth.json')))
tokens = auth['tokens']
who = tokens['account_id']
with open({log:?}, 'a') as f:
    f.write(json.dumps({{
        'account': who,
        'home': home,
        'mode': stat.S_IMODE(os.stat(home).st_mode),
        'auth_mode': auth.get('auth_mode'),
        'refresh_token': tokens.get('refresh_token'),
    }}) + '\n')
for line in sys.stdin:
    req = json.loads(line)
    if 'id' not in req:
        continue
    m = req['method']
    if m == 'initialize':
        res = {{}}
    elif m == 'account/read':
        email = {work_email:?} if who == {work_acct:?} else {other_email:?}
        res = {{'account': {{'type': 'chatgpt', 'email': email}}}}
    elif m == 'account/rateLimits/read':
        res = {{
            'accountId': who,
            'rateLimits': {{'primary': {{'usedPercent': 15}}}},
            'rateLimitResetCredits': {{
                'availableCount': 1,
                'credits': [{{'id': 'c1', 'resetType': 'codexRateLimits', 'status': 'available'}}]
            }}
        }}
    elif m == 'account/rateLimitResetCredit/consume':
        with open({consume:?}, 'a') as f:
            f.write(who + '\n')
        res = {{'outcome': 'reset'}}
    else:
        res = {{}}
    print(json.dumps({{'id': req['id'], 'result': res}}), flush=True)
"#,
                log = launched_log.to_string_lossy(),
                consume = consume_log.to_string_lossy(),
                work_email = WORK.1,
                work_acct = WORK.0,
                other_email = OTHER.1,
            ),
        )
        .unwrap();
        std::fs::set_permissions(&fake_codex, std::fs::Permissions::from_mode(0o700)).unwrap();

        let db = fixture.root.path().join("claims.sqlite");
        // 1. Running the already-resolved target uses the immutable sanitized snapshot of A,
        // never launching Codex on B or T3's live home.
        let snapshot =
            read_codex_target(&ctx, &db, "codex:work", &target, Some(&fake_codex)).unwrap();
        assert_eq!(snapshot["identity"]["account"], WORK.0);
        let launched: Vec<Value> = std::fs::read_to_string(&launched_log)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(launched.len(), 1);
        assert_eq!(launched[0]["account"], WORK.0);
        assert_ne!(
            PathBuf::from(launched[0]["home"].as_str().unwrap()),
            t3,
            "Codex must never run in T3's live home"
        );
        assert_eq!(launched[0]["mode"], 0o700);
        assert_eq!(launched[0]["auth_mode"], "chatgptAuthTokens");
        assert_eq!(launched[0]["refresh_token"], "");
        assert!(
            !Path::new(launched[0]["home"].as_str().unwrap()).exists(),
            "temp CODEX_HOME must be deleted after exit"
        );
        assert_eq!(
            std::fs::read_to_string(t3.join("auth.json")).unwrap(),
            swapped_bytes,
            "T3 auth.json must remain untouched"
        );

        // 2. A fresh lookup after T3 switched to B refuses BEFORE launching Codex.
        assert_eq!(
            resolve(&ctx, "codex:work").err(),
            Some("step3-reset-unavailable")
        );
        assert_eq!(
            std::fs::read_to_string(&launched_log)
                .unwrap()
                .lines()
                .count(),
            1,
            "refused lookup must never launch Codex"
        );

        // 3. Approved begin on A (token gen 1), then T3 rotates A to gen 2 before send:
        // pre-launch binding check refuses with identity-changed BEFORE launching Codex!
        let mut store = aac_status::reset::Store::open(&db).unwrap();
        let snap_struct: aac_status::reset::Snapshot = serde_json::from_value(snapshot).unwrap();
        let ledger_now = now_ms();
        let inv = store
            .inventory("codex:work", &snap_struct, ledger_now, &"1".repeat(64))
            .unwrap();
        let grant_key = inv["grants"][0]["grantKey"].as_str().unwrap().to_owned();
        let tok = "2".repeat(64);
        store
            .prepare(
                "codex:work",
                &grant_key,
                "local",
                &snap_struct,
                ledger_now,
                &tok,
            )
            .unwrap();
        let attempt = "3".repeat(64);
        let write_struct = store
            .begin(
                "codex:work",
                &grant_key,
                "local",
                &tok,
                &snap_struct,
                ledger_now,
                &attempt,
            )
            .unwrap();
        let write = json!({
            "method": write_struct.method,
            "body": write_struct.body,
            "identity": write_struct.identity,
            "sourceBinding": write_struct.source_binding,
            "attemptKey": attempt,
            "routeAccount": "codex:work",
        });

        // T3 rotates Account A's access token (different exp -> different sanitized bytes).
        fixture.t3_login("work", WORK, now + 2 * DAY_MS, Some(now));
        let rotated_target = resolve(&ctx, "codex:work").unwrap();
        let before_launches = std::fs::read_to_string(&launched_log)
            .unwrap()
            .lines()
            .count();
        assert_eq!(
            send_codex_target(
                &ctx,
                &db,
                "codex:work",
                &rotated_target,
                &write,
                Some(&fake_codex)
            ),
            Ok(SendOutcome::PreConsumeNotSent {
                reason: Some("identity-changed")
            })
        );
        assert_eq!(
            std::fs::read_to_string(&launched_log)
                .unwrap()
                .lines()
                .count(),
            before_launches,
            "M1: send with a rotated credential must fail binding check BEFORE launching Codex"
        );
        assert!(!consume_log.exists());
    }

    #[cfg(unix)]
    #[test]
    fn step3_runtime_home_and_startup_reclamation_stay_owner_private_and_scoped() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().unwrap();
        let ccs = root.path().join(".ccs");
        let xdg = root.path().join("xdg");
        let loose_xdg = root.path().join("loose-xdg");
        for d in [&ccs, &xdg, &loose_xdg] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::set_permissions(&ccs, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::set_permissions(&xdg, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::set_permissions(&loose_xdg, std::fs::Permissions::from_mode(0o755)).unwrap();

        // 1. Owner-private XDG_RUNTIME_DIR is preferred; temp home lives under its root-tagged dir.
        let home_in_xdg = SanitizedCodexHome::create(&ccs, Some(&xdg), b"{}").unwrap();
        let xdg_parent = home_in_xdg.path().parent().unwrap().to_path_buf();
        assert!(xdg_parent.starts_with(&xdg));
        assert_eq!(
            std::fs::symlink_metadata(&xdg_parent)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        // Simulate SIGKILL of a dead worker by leaking the TempDir and giving it a dead PID name.
        let kept_xdg = home_in_xdg.into_kept_path();
        assert!(kept_xdg.join("auth.json").exists());
        let leaked_xdg_orphan = xdg_parent.join("aac-codex-reset-99999999-xdg");
        std::fs::rename(&kept_xdg, &leaked_xdg_orphan).unwrap();

        // 2. Loose-mode XDG_RUNTIME_DIR (e.g. 0755) is refused and falls back to <ccs>/run/reset-codex.
        let home_in_fallback = SanitizedCodexHome::create(&ccs, Some(&loose_xdg), b"{}").unwrap();
        let fallback_parent = ccs.join("run/reset-codex");
        assert_eq!(
            home_in_fallback.path().parent().unwrap(),
            fallback_parent.as_path()
        );
        let kept_fallback = home_in_fallback.into_kept_path();
        assert!(kept_fallback.join("auth.json").exists());
        let leaked_fallback_orphan = fallback_parent.join("aac-codex-reset-99999999-fb");
        std::fs::rename(&kept_fallback, &leaked_fallback_orphan).unwrap();

        // Plant unrelated non-prefix dirs and symlink decoys in both parents.
        let outside = root.path().join("outside-sentinel");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("keep.txt"), b"safe").unwrap();
        let unrelated_xdg = xdg_parent.join("keep-other");
        let unrelated_fb = fallback_parent.join("keep-other");
        std::fs::create_dir_all(&unrelated_xdg).unwrap();
        std::fs::create_dir_all(&unrelated_fb).unwrap();
        let symlink_decoy = xdg_parent.join("aac-codex-reset-symlink");
        std::os::unix::fs::symlink(&outside, &symlink_decoy).unwrap();

        // Startup reclamation removes both leaked AAC-owned orphans and touches nothing else.
        reclaim_orphaned_codex_homes(&ccs, Some(&xdg));
        assert!(!leaked_xdg_orphan.exists());
        assert!(!leaked_fallback_orphan.exists());
        assert!(unrelated_xdg.exists());
        assert!(unrelated_fb.exists());
        assert!(outside.join("keep.txt").exists());
        assert!(std::fs::symlink_metadata(&symlink_decoy).is_ok());

        // Loose-mode parent is never entered during reclamation.
        let loose_parent = loose_xdg.join(format!(
            "aac-reset-codex-{}",
            aac_agent::codex_reset::root_tag(&ccs)
        ));
        let loose_orphan = loose_parent.join("aac-codex-reset-skipme");
        std::fs::create_dir_all(&loose_orphan).unwrap();
        reclaim_orphaned_codex_homes(&ccs, Some(&loose_xdg));
        assert!(loose_orphan.exists());
    }

    #[test]
    fn the_linux_codex_reset_command_runs_only_the_pinned_agent() {
        let sha = "e".repeat(64);
        let cmd = linux_codex_reset_command(&sha);
        assert!(cmd.contains(&format!("= '{sha}' ] || exit 87")), "{cmd}");
        assert!(cmd.ends_with(r#"exec "$f" --codex-reset"#), "{cmd}");
        assert!(!cmd.contains("python"), "{cmd}");
    }

    /// Blocker 2 unit coverage: off-host (`dashboard_computer: None`) resolves step 3 to
    /// `Step3Remote` (and refuses unpinned without SSH), while switch-off still resolves
    /// `SavedHome` locally (byte-identical).
    #[test]
    fn offhost_step3_codex_resolves_remote_while_switch_off_stays_saved_home() {
        let off_switch_on = Step3::new(Some(vec![("work", WORK)]));
        let mut ctx = off_switch_on.ctx();
        ctx.dashboard_computer = None;
        ctx.user_home = None; // container has no local T3 homes
        match resolve(&ctx, "codex:work").unwrap() {
            Target::Codex {
                source: CodexSource::Step3Remote { route, pin },
                profile,
                ..
            } => {
                assert_eq!(route.id, "ubuntu");
                assert_eq!(route.alias, "ubuntu-vm");
                assert_eq!(profile, "work");
                assert_eq!(pin.email, WORK.1);
            }
            _ => panic!("expected Step3Remote when off-host with switch on"),
        }
        // Unpinned profile refuses honestly before any SSH.
        let unpinned = Step3::new(Some(vec![("other", WORK)]));
        let mut ctx_unpinned = unpinned.ctx();
        ctx_unpinned.dashboard_computer = None;
        assert_eq!(
            resolve(&ctx_unpinned, "codex:work").err(),
            Some("step3-reset-unavailable")
        );

        // Switch OFF even when off-host: stays local SavedHome (byte-identical).
        let off_switch_off = Step3::new(None);
        let mut ctx_off = off_switch_off.ctx();
        ctx_off.dashboard_computer = None;
        match resolve(&ctx_off, "codex:work").unwrap() {
            Target::Codex {
                source: CodexSource::SavedHome(home),
                account,
                ..
            } => {
                assert_eq!(
                    PathBuf::from(home),
                    off_switch_off.ccs().join("codex-instances").join("work")
                );
                assert_eq!(account, WORK.0);
            }
            _ => panic!("switch-off must keep SavedHome even when off-host"),
        }
    }

    /// Round-1 H2 (dashboard side): both off-host and on-host step-3 sends MUST require the
    /// reserved attempt row and its immutable grant list BEFORE spawning SSH or launching Codex.
    #[cfg(target_os = "linux")]
    #[test]
    fn step3_send_requires_reserved_attempt_and_grants_before_ssh_or_codex() {
        use std::os::unix::fs::PermissionsExt;

        // 1. Off-host: missing attemptKey or missing/replaced ledger DB must refuse without SSH.
        let dir = tempfile::tempdir().unwrap();
        let pkg = dir.path().join("pkg");
        let bin = dir.path().join("bin");
        let ccs = dir.path().join("ccs");
        let kh = dir.path().join("known_hosts");
        for d in [&pkg.join("config"), &bin, &ccs] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::set_permissions(&ccs, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::write(&kh, "").unwrap();
        std::fs::write(
            pkg.join("config/agent-artifacts.json"),
            json!({"artifacts": [{
                "target": "x86_64-unknown-linux-gnu",
                "version": "0.1.0",
                "sha256": "d".repeat(64),
                "file": "dist/agent/x86_64-unknown-linux-gnu/aac-agent"
            }]})
            .to_string(),
        )
        .unwrap();
        let ssh_log = dir.path().join("ssh-called.log");
        let fake_ssh = bin.join("ssh");
        std::fs::write(
            &fake_ssh,
            format!(
                r#"#!/usr/bin/python3
import sys
if '-G' in sys.argv[1:]:
    sys.exit(0)
with open({log:?}, 'a') as f:
    f.write('called\n')
print('{{"result": {{"outcome": "reset"}}}}')
"#,
                log = ssh_log.to_string_lossy()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&fake_ssh, std::fs::Permissions::from_mode(0o755)).unwrap();

        let ctx = SourceContext {
            ccs: ccs.clone(),
            package: Some(pkg),
            home: dir.path().as_os_str().to_owned(),
            identity_file: None,
            known_hosts_file: Some(kh.to_string_lossy().into_owned()),
            hostname: "container".into(),
            path: std::env::join_paths([bin, PathBuf::from("/usr/bin"), PathBuf::from("/bin")])
                .unwrap(),
            user_home: None,
            runtime_dir: None,
            dashboard_computer: None,
            log: None,
        };
        let pin = aac_files::login_rollback::CodexPin {
            identity: "a".repeat(64),
            email: WORK.1.into(),
        };
        let identity = json!({
            "provider": "codex",
            "account": WORK.0,
            "organization": "",
            "profile": "work",
            "host": "ubuntu",
        });

        let route = aac_status::computers::EffectiveSshRoute {
            id: "ubuntu".into(),
            os: "linux".into(),
            alias: "ubuntu-vm".into(),
            identity_file: None,
            known_hosts_file: None,
        };

        // Case (a): missing attemptKey in write.
        let empty_db = ccs.join("replaced-empty.sqlite");
        let _ = aac_status::reset::Store::open(&empty_db).unwrap();
        let write_no_attempt = json!({
            "method": "account/rateLimitResetCredit/consume",
            "body": {"creditId": "c1", "idempotencyKey": "4".repeat(64)},
            "identity": identity,
            "sourceBinding": "e".repeat(64),
        });
        let res_a = send_codex_remote(
            &ctx,
            &empty_db,
            "codex:work",
            "work",
            &route,
            &pin,
            &write_no_attempt,
        );
        assert_eq!(
            res_a,
            Ok(SendOutcome::PreConsumeNotSent {
                reason: Some("identity-changed")
            })
        );
        assert!(
            !ssh_log.exists(),
            "H2: missing attemptKey must never spawn SSH (got {res_a:?})"
        );

        // Case (b): ledger replaced between reservation and dispatch (attempt row absent).
        let write_replaced_ledger = json!({
            "method": "account/rateLimitResetCredit/consume",
            "body": {"creditId": "c1", "idempotencyKey": "4".repeat(64)},
            "identity": identity,
            "sourceBinding": "e".repeat(64),
            "attemptKey": "9".repeat(64),
        });
        let res_b = send_codex_remote(
            &ctx,
            &empty_db,
            "codex:work",
            "work",
            &route,
            &pin,
            &write_replaced_ledger,
        );
        assert_eq!(
            res_b,
            Ok(SendOutcome::PreConsumeNotSent {
                reason: Some("identity-changed")
            })
        );
        assert!(
            !ssh_log.exists(),
            "H2: missing reserved attempt row must never spawn SSH (got {res_b:?})"
        );

        // 2. On-host: replaced ledger DB with missing attempt row must refuse BEFORE launching Codex.
        let fixture = Step3::new(Some(vec![("work", WORK)]));
        let now = now_ms();
        fixture.t3_login("work", WORK, now + DAY_MS, Some(now));
        let on_ctx = fixture.ctx();
        let on_target = resolve(&on_ctx, "codex:work").unwrap();
        let launched = dir.path().join("codex-launched.log");
        let fake_codex = dir.path().join("fake-codex-h2");
        std::fs::write(
            &fake_codex,
            format!(
                "#!/usr/bin/python3\nopen({log:?}, 'a').write('launched\\n')\n",
                log = launched.to_string_lossy()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&fake_codex, std::fs::Permissions::from_mode(0o755)).unwrap();
        let on_write = json!({
            "method": "account/rateLimitResetCredit/consume",
            "body": {"creditId": "c1", "idempotencyKey": "4".repeat(64)},
            "identity": {
                "provider": "codex",
                "account": WORK.0,
                "organization": "",
                "profile": "work",
                "host": local_computer(&on_ctx.hostname),
            },
            "sourceBinding": "e".repeat(64),
            "attemptKey": "9".repeat(64),
        });
        let res_on = send_codex_target(
            &on_ctx,
            &empty_db,
            "codex:work",
            &on_target,
            &on_write,
            Some(&fake_codex),
        );
        assert_eq!(
            res_on,
            Ok(SendOutcome::PreConsumeNotSent {
                reason: Some("identity-changed")
            })
        );
        assert!(
            !launched.exists(),
            "H2: on-host missing attempt row must never launch Codex (got {res_on:?})"
        );
    }

    /// Round-1 H4 (reset): off-host reset resolves the T3 computer through private
    /// `<ccs>/computers.json` + `config.yaml` overrides and requires an admitted SSH route.
    #[test]
    fn step3_offhost_reset_follows_private_computers_json_and_requires_ssh_route() {
        let fixture = Step3::new(Some(vec![("work", WORK)]));
        std::fs::write(
            fixture.ccs().join("computers.json"),
            json!({
                "ubuntu": {
                    "label": "Replacement VM",
                    "os": "linux",
                    "sshAlias": "replacement-vm",
                    "machineId": "vm"
                }
            })
            .to_string(),
        )
        .unwrap();
        let mut ctx = fixture.ctx();
        ctx.dashboard_computer = None;
        ctx.user_home = None;
        match resolve(&ctx, "codex:work").unwrap() {
            Target::Codex {
                source: CodexSource::Step3Remote { route, .. },
                ..
            } => {
                assert_eq!(route.id, "ubuntu");
                assert_eq!(
                    route.alias, "replacement-vm",
                    "H4: reset must use private computers.json replacement endpoint"
                );
            }
            _ => panic!("expected Step3Remote"),
        }

        // Removing the SSH route in private computers.json must refuse off-host.
        std::fs::write(
            fixture.ccs().join("computers.json"),
            json!({"ubuntu": {"label": "Ubuntu", "os": "linux", "sshAlias": null}}).to_string(),
        )
        .unwrap();
        assert!(
            resolve(&ctx, "codex:work").is_err(),
            "H4: off-host reset must refuse when ubuntu has no SSH route"
        );
    }

    /// Round-1 M2: native dashboard startup cleanup (`reclaim_orphaned_codex_homes`) MUST NOT
    /// remove a live SSH reset home sharing `<ccs>/run/reset-codex`, while still reclaiming dead-PID orphans.
    #[cfg(unix)]
    #[test]
    fn startup_reclamation_preserves_live_ssh_reset_home_while_reclaiming_dead_orphans() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().unwrap();
        let ccs = root.path().join(".ccs");
        let run = ccs.join("run");
        let parent = run.join("reset-codex");
        std::fs::create_dir_all(&parent).unwrap();
        for d in [&ccs, &run, &parent] {
            std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        // Live SSH reset home owned by a live PID (this process).
        let live_home = parent.join(format!("aac-codex-reset-{}-live", std::process::id()));
        let dead_home = parent.join("aac-codex-reset-99999999-dead");
        for d in [&live_home, &dead_home] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700)).unwrap();
            std::fs::write(d.join("auth.json"), b"{}").unwrap();
        }

        reclaim_orphaned_codex_homes(&ccs, None);
        assert!(
            live_home.join("auth.json").exists(),
            "M2: dashboard startup cleanup must not delete a live SSH reset home"
        );
        assert!(
            !dead_home.exists(),
            "M2: dead-PID orphan must still be reclaimed"
        );
    }

    /// Round-2 Findings 2 & 3 (reset): off-host step-3 reset refuses YAML sequence tables,
    /// Hostname/transport overrides, IPv6 routes, and renewal-alias != dashboard-alias BEFORE any
    /// SSH (unavailable on read, not-sent on send_claim); plain matching alias resolves cleanly.
    #[cfg(unix)]
    #[test]
    fn step3_offhost_reset_refuses_overrides_ipv6_and_renewal_mismatch_before_ssh() {
        use std::os::unix::fs::PermissionsExt;

        let cases = [
            (
                "yaml-sequence",
                Some(
                    "computers:\n- id: ubuntu\n  label: Replacement VM\n  os: linux\n  transport:\n    kind: ssh\n    host: replacement-vm\n    key: /keys/id\n",
                ),
                None,
                None,
            ),
            (
                "hostname-override",
                None,
                Some(
                    r#"{"ubuntu":{"label":"Replacement VM","os":"linux","sshAlias":"ubuntu-vm","transport":{"kind":"ssh","host":"replacement-vm","key":"/keys/id"}}}"#,
                ),
                None,
            ),
            (
                "ipv6-unbracketed",
                None,
                Some(r#"{"ubuntu":{"label":"Ubuntu","os":"linux","sshAlias":"2001:db8::1"}}"#),
                None,
            ),
            (
                "ipv6-bracketed",
                None,
                Some(r#"{"ubuntu":{"label":"Ubuntu","os":"linux","sshAlias":"[::1]"}}"#),
                None,
            ),
            (
                "renewal-mismatch",
                None,
                Some(
                    r#"{"ubuntu":{"label":"Replacement VM","os":"linux","sshAlias":"replacement-vm"}}"#,
                ),
                Some(r#"{"hosts":[{"name":"ubuntu","os":"linux","ssh":"ubuntu-vm"}]}"#),
            ),
        ];

        for (label, config_yaml, computers_json, renew_json) in cases {
            let fixture = Step3::new(Some(vec![("work", WORK)]));
            if let Some(yaml) = config_yaml {
                std::fs::write(fixture.ccs().join("config.yaml"), yaml).unwrap();
            }
            if let Some(comp) = computers_json {
                std::fs::write(fixture.ccs().join("computers.json"), comp).unwrap();
            }
            if let Some(renew) = renew_json {
                std::fs::create_dir_all(fixture.ccs().join("claude-renew")).unwrap();
                std::fs::write(fixture.ccs().join("claude-renew/config.json"), renew).unwrap();
            }
            let bin = fixture.ccs().join("bin");
            std::fs::create_dir_all(&bin).unwrap();
            let ssh_log = fixture.ccs().join("ssh-called.log");
            let fake_ssh = bin.join("ssh");
            std::fs::write(
                &fake_ssh,
                format!(
                    "#!/usr/bin/python3\nopen({:?}, 'a').write('ssh\\n')\n",
                    ssh_log.to_string_lossy()
                ),
            )
            .unwrap();
            std::fs::set_permissions(&fake_ssh, std::fs::Permissions::from_mode(0o755)).unwrap();

            let mut ctx = fixture.ctx();
            ctx.dashboard_computer = None;
            ctx.user_home = None;
            ctx.path = bin.as_os_str().to_owned();

            let db = fixture.ccs().join("claims.sqlite");
            let read_res = read(&ctx, &db, "codex:work");
            assert_eq!(
                read_res.as_ref().err(),
                Some(&STEP3_NO_LOGIN),
                "{label}: off-host read must refuse before SSH (got {read_res:?})"
            );
            let write = json!({
                "routeAccount": "codex:work",
                "method": "account/rateLimitResetCredit/consume",
                "body": {"creditId": "c1", "idempotencyKey": "4".repeat(64)},
                "identity": {"provider": "codex", "account": WORK.0, "organization": "", "profile": "work", "host": "ubuntu"},
                "sourceBinding": "e".repeat(64),
                "attemptKey": "9".repeat(64),
            });
            let send_res = send_claim(&ctx, &db, &write);
            assert_eq!(
                send_res,
                Ok(SendOutcome::PreConsumeNotSent {
                    reason: Some(STEP3_NO_LOGIN)
                }),
                "{label}: off-host send must settle not-sent before SSH"
            );
            assert!(
                !ssh_log.exists(),
                "{label}: refused off-host route must never invoke SSH"
            );
        }

        // Plain matching case (`ubuntu-vm` == `ubuntu-vm`) resolves cleanly.
        let ok_fixture = Step3::new(Some(vec![("work", WORK)]));
        std::fs::create_dir_all(ok_fixture.ccs().join("claude-renew")).unwrap();
        std::fs::write(
            ok_fixture.ccs().join("claude-renew/config.json"),
            r#"{"hosts":[{"name":"ubuntu","os":"linux","ssh":"ubuntu-vm"}]}"#,
        )
        .unwrap();
        let mut ok_ctx = ok_fixture.ctx();
        ok_ctx.dashboard_computer = None;
        ok_ctx.user_home = None;
        assert!(
            resolve(&ok_ctx, "codex:work").is_ok(),
            "plain matching dashboard and renewal alias must resolve"
        );
    }

    /// Astra Max Finding 1 (unit): every local step-3 source lookup failure during `send_claim`
    /// (damaged/unreadable/absent `codex-profiles.yaml`, missing profile, damaged switch) occurs
    /// before SSH or Codex start and must settle `PreConsumeNotSent` (not-sent), never `Err`
    /// (ambiguous), while `read()` keeps its existing error codes and switch-off keeps `Err`.
    #[cfg(unix)]
    #[test]
    fn step3_local_source_lookup_failures_settle_not_sent_while_switch_off_keeps_err() {
        use std::os::unix::fs::PermissionsExt;

        let write_for = |host: &str| {
            json!({
                "routeAccount": "codex:work",
                "method": "account/rateLimitResetCredit/consume",
                "body": {"creditId": "c1", "idempotencyKey": "4".repeat(64)},
                "identity": {
                    "provider": "codex",
                    "account": WORK.0,
                    "organization": "",
                    "profile": "work",
                    "host": host,
                },
                "sourceBinding": "e".repeat(64),
                "attemptKey": "9".repeat(64),
            })
        };

        #[derive(Clone, Copy)]
        enum Fault {
            DamagedRegistry,
            UnreadableRegistrySymlink,
            AbsentRegistry,
            MissingProfile,
            DamagedSwitch,
        }

        let cases = [
            (
                "damaged-registry",
                Fault::DamagedRegistry,
                "registry-unavailable",
            ),
            (
                "unreadable-registry-symlink",
                Fault::UnreadableRegistrySymlink,
                "registry-unavailable",
            ),
            (
                "absent-registry",
                Fault::AbsentRegistry,
                "credential-host-unavailable",
            ),
            (
                "missing-profile",
                Fault::MissingProfile,
                "credential-host-unavailable",
            ),
            (
                "damaged-switch",
                Fault::DamagedSwitch,
                "credential-host-unavailable",
            ),
        ];

        for offhost in [true, false] {
            let mode_label = if offhost { "off-host" } else { "on-host" };
            for (label, fault, expected_read_err) in cases {
                let fixture = Step3::new(Some(vec![("work", WORK)]));
                let now = now_ms();
                if !offhost {
                    fixture.t3_login("work", WORK, now + DAY_MS, Some(now));
                }
                let bin = fixture.ccs().join("bin");
                std::fs::create_dir_all(&bin).unwrap();
                let exec_log = fixture.ccs().join("exec-called.log");
                for tool in ["ssh", "codex"] {
                    let fake = bin.join(tool);
                    std::fs::write(
                        &fake,
                        format!(
                            "#!/usr/bin/python3\nopen({:?}, 'a').write({:?} + '\\n')\n",
                            exec_log.to_string_lossy(),
                            tool,
                        ),
                    )
                    .unwrap();
                    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755))
                        .unwrap();
                }

                let reg_path = fixture.ccs().join("codex-profiles.yaml");
                match fault {
                    Fault::DamagedRegistry => {
                        std::fs::write(&reg_path, b"profiles: [broken\n").unwrap();
                    }
                    Fault::UnreadableRegistrySymlink => {
                        let decoy = fixture.root.path().join("decoy-registry.yaml");
                        std::fs::write(&decoy, b"profiles: {}\n").unwrap();
                        std::fs::remove_file(&reg_path).unwrap();
                        std::os::unix::fs::symlink(&decoy, &reg_path).unwrap();
                    }
                    Fault::AbsentRegistry => {
                        std::fs::remove_file(&reg_path).unwrap();
                    }
                    Fault::MissingProfile => {
                        std::fs::write(
                            &reg_path,
                            b"version: '1'\ndefault: other\nprofiles:\n  other:\n    type: codex\n    created: '2026-11-01T00:00:00Z'\n    last_used: null\n",
                        )
                        .unwrap();
                    }
                    Fault::DamagedSwitch => {
                        let sw = fixture.ccs().join("logins-step3.json");
                        std::fs::write(&sw, b"{\"version\":2}").unwrap();
                        std::fs::set_permissions(&sw, std::fs::Permissions::from_mode(0o600))
                            .unwrap();
                    }
                }

                let mut ctx = fixture.ctx();
                if offhost {
                    ctx.dashboard_computer = None;
                    ctx.user_home = None;
                }
                ctx.path = bin.as_os_str().to_owned();
                let db = fixture.ccs().join("claims.sqlite");
                let host = if offhost {
                    "ubuntu".to_owned()
                } else {
                    local_computer(&ctx.hostname)
                };

                // `read()` and `resolve()` preserve their exact error codes.
                assert_eq!(
                    read(&ctx, &db, "codex:work").as_ref().err(),
                    Some(&expected_read_err),
                    "{mode_label}/{label}: read() must keep its error code"
                );
                // `send_claim()` must settle `PreConsumeNotSent`, never `Err` (ambiguous).
                assert_eq!(
                    send_claim(&ctx, &db, &write_for(&host)),
                    Ok(SendOutcome::PreConsumeNotSent { reason: None }),
                    "{mode_label}/{label}: step-3 local lookup failure during send_claim must settle PreConsumeNotSent"
                );
                assert!(
                    !exec_log.exists(),
                    "{mode_label}/{label}: local lookup failure must never invoke ssh or codex"
                );
            }
        }

        // Switch OFF (no logins-step3.json): preserve legacy Err outcomes unchanged.
        for (label, expected_err, mutate) in [
            (
                "switch-off-damaged-registry",
                "registry-unavailable",
                (|ccs: &Path| {
                    std::fs::write(ccs.join("codex-profiles.yaml"), b"profiles: [broken\n")
                        .unwrap();
                }) as fn(&Path),
            ),
            (
                "switch-off-absent-registry",
                "credential-host-unavailable",
                (|ccs: &Path| {
                    std::fs::remove_file(ccs.join("codex-profiles.yaml")).unwrap();
                }) as fn(&Path),
            ),
            (
                "switch-off-missing-profile",
                "credential-host-unavailable",
                (|ccs: &Path| {
                    std::fs::write(
                        ccs.join("codex-profiles.yaml"),
                        b"version: '1'\nprofiles:\n  other:\n    type: codex\n    created: '2026-11-01T00:00:00Z'\n    last_used: null\n",
                    )
                    .unwrap();
                }) as fn(&Path),
            ),
            (
                "switch-off-missing-saved-auth",
                "credential-host-unavailable",
                (|ccs: &Path| {
                    std::fs::remove_file(ccs.join("codex-instances/work/auth.json")).unwrap();
                }) as fn(&Path),
            ),
        ] {
            let fixture = Step3::new(None);
            mutate(&fixture.ccs());
            let ctx = fixture.ctx();
            let db = fixture.ccs().join("claims.sqlite");
            assert_eq!(
                send_claim(&ctx, &db, &write_for("ubuntu")),
                Err(expected_err),
                "{label}: switch-off send_claim must preserve Err({expected_err})"
            );
        }

        // Switch file with only Claude renewal host (`codex: None`): Codex is still switch-off.
        {
            let fixture = Step3::new(None);
            let sw = fixture.ccs().join("logins-step3.json");
            std::fs::write(
                &sw,
                br#"{"version":1,"since":"2026-11-27T18:00:00Z","claudeRenewalHost":"windows"}"#,
            )
            .unwrap();
            std::fs::set_permissions(&sw, std::fs::Permissions::from_mode(0o600)).unwrap();
            std::fs::write(
                fixture.ccs().join("codex-profiles.yaml"),
                b"profiles: [broken\n",
            )
            .unwrap();
            let ctx = fixture.ctx();
            let db = fixture.ccs().join("claims.sqlite");
            assert_eq!(
                send_claim(&ctx, &db, &write_for("ubuntu")),
                Err("registry-unavailable"),
                "claude-only switch must preserve switch-off Err for Codex"
            );
        }
    }
}
