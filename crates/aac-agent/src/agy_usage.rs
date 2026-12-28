use aac_core::{Cause, Failure};
use aac_files::antigravity_store::{
    parse_credential, parse_iso_datetime_utc_ms, parse_strict_json_object,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant, SystemTime};

pub const OUTPUT_LIMIT: usize = 256 * 1024;
pub const STDERR_LIMIT: usize = 16 * 1024;
pub const DEFAULT_TIMEOUT_MS: u64 = 30_000;
pub const METHOD_AGY_USAGE: &str = "agy-usage";
pub const METHOD_HTTP_FALLBACK: &str = "http-fallback";

static STOP: AtomicBool = AtomicBool::new(false);

pub(crate) const AGY_FILE_TOKEN_STORAGE_ENV: &str = "AGY_CLI_FORCE_FILE_TOKEN_STORAGE";

const STAGED_PREFIX: &str = "aac-agy-usage-";
const STALE_PID_FALLBACK_AGE: Duration = Duration::from_secs(3600);
const STALE_UNTAGGED_AGE: Duration = Duration::from_secs(120);
const MAX_ACCESS_TOKEN_BYTES: usize = 16_384;
const MIN_USAGE_VERSION: (u64, u64, u64) = (1, 5, 22);
const EXIT_DRAIN_GRACE: Duration = Duration::from_millis(250);

#[derive(Clone, Debug, PartialEq)]
pub enum AgyUsageOutcome {
    Ok { summary: Value },
    Empty { summary: Value },
    NoQuotaPlan,
    NotSignedIn,
    Unavailable,
    UnsupportedVersion,
    InvalidOutput,
    OversizedOutput,
    Timeout,
    UnsafeBinary,
    StagingUnavailable,
    UnsupportedPlatform,
}

fn stop_flag() -> &'static AtomicBool {
    &STOP
}

/// Stop the `agy usage` read this process is still running; the agent calls it before it exits
/// so a cancelled or timed-out request never leaves `agy` or its staged token home behind.
pub fn stop_live_runs() {
    STOP.store(true, Ordering::Release);
}

pub fn remaining_timeout_ms(budget_secs: f64, elapsed_secs: f64) -> u64 {
    if !budget_secs.is_finite() || !elapsed_secs.is_finite() {
        return 200;
    }
    let rem_ms = ((budget_secs - elapsed_secs.max(0.0)).max(0.2) * 1000.0) as u64;
    rem_ms.min(DEFAULT_TIMEOUT_MS)
}

pub fn agy_version_supports_usage(version_output: &str) -> bool {
    for token in version_output.split_whitespace() {
        let trimmed = token
            .trim_start_matches('v')
            .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != '-' && c != '+');
        let core = trimmed.split(['-', '+']).next().unwrap_or("");
        let mut parts = core.split('.');
        let (Some(a), Some(b), Some(c), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if let (Ok(major), Ok(minor), Ok(patch)) =
            (a.parse::<u64>(), b.parse::<u64>(), c.parse::<u64>())
        {
            return (major, minor, patch) >= MIN_USAGE_VERSION;
        }
    }
    false
}

pub const fn agy_supported_on_this_os() -> bool {
    cfg!(target_os = "linux")
}

pub fn default_agy_binary(home: &Path) -> Option<PathBuf> {
    agy_supported_on_this_os().then(|| home.join(".local").join("bin").join("agy"))
}

pub fn validate_agy_binary(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.file_type().is_symlink() {
        return false;
    }
    let Some(parent) = path.parent() else {
        return false;
    };
    let Ok(parent_meta) = std::fs::symlink_metadata(parent) else {
        return false;
    };
    if !parent_meta.is_dir() || parent_meta.file_type().is_symlink() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let uid = aac_files::path::uid();
        if meta.uid() != uid || parent_meta.uid() != uid {
            return false;
        }
        if meta.mode() & 0o022 != 0 || meta.mode() & 0o100 == 0 {
            return false;
        }
        if parent_meta.mode() & 0o002 != 0 {
            return false;
        }
    }
    true
}

fn is_owner_private_dir(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        meta.uid() == aac_files::path::uid() && (meta.permissions().mode() & 0o077) == 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn is_owned_real_dir(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.uid() == aac_files::path::uid()
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn ensure_owner_private_dir(path: &Path) -> Result<(), ()> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => {
            if !is_owner_private_dir(path) {
                return Err(());
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            #[cfg(unix)]
            let created = {
                use std::os::unix::fs::DirBuilderExt;
                let mut builder = std::fs::DirBuilder::new();
                builder.mode(0o700);
                builder.create(path)
            };
            #[cfg(not(unix))]
            let created = std::fs::create_dir(path);
            match created {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(_) => return Err(()),
            }
            if !is_owner_private_dir(path) {
                return Err(());
            }
        }
        Err(_) => return Err(()),
    }
    Ok(())
}

fn ensure_owned_dir(path: &Path) -> Result<(), ()> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => {
            if !is_owned_real_dir(path) {
                return Err(());
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            ensure_owner_private_dir(path)?;
        }
        Err(_) => return Err(()),
    }
    Ok(())
}

fn remove_owned_tree_no_follow(path: &Path, depth: u8) {
    if depth > 12 {
        return;
    }
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.uid() != aac_files::path::uid() {
            return;
        }
    }
    if meta.file_type().is_symlink() || !meta.is_dir() {
        let _ = std::fs::remove_file(path);
        return;
    }
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            remove_owned_tree_no_follow(&entry.path(), depth + 1);
        }
    }
    let _ = std::fs::remove_dir(path);
}

fn entry_pid(name: &str) -> Option<u32> {
    let rest = name.strip_prefix(STAGED_PREFIX)?;
    let (pid_text, _) = rest.split_once('-')?;
    if pid_text.is_empty() || !pid_text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    pid_text.parse::<u32>().ok().filter(|pid| *pid > 0)
}

fn reclaim_stale_staged_dirs(parent: &Path) {
    if !is_owner_private_dir(parent) {
        return;
    }
    let self_pid = std::process::id();
    let now = SystemTime::now();
    let Ok(entries) = std::fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !name.starts_with(STAGED_PREFIX) {
            continue;
        }
        let child = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&child) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.uid() != aac_files::path::uid() {
                continue;
            }
        }
        let age = meta
            .modified()
            .ok()
            .and_then(|mtime| now.duration_since(mtime).ok());
        let dead = match entry_pid(&name) {
            Some(pid) if pid == self_pid => false,
            Some(pid) => {
                aac_files::process::is_dead(pid) || age.is_some_and(|d| d >= STALE_PID_FALLBACK_AGE)
            }
            None => age.is_some_and(|d| d >= STALE_UNTAGGED_AGE),
        };
        if dead {
            remove_owned_tree_no_follow(&child, 0);
        }
    }
}

fn is_tmp_root(path: &Path) -> bool {
    path == Path::new("/tmp") || path == Path::new("/var/tmp")
}

fn staged_parent_dir(home: &Path, runtime_dir: Option<&Path>) -> Result<PathBuf, ()> {
    if let Some(rt) = runtime_dir
        && rt.is_absolute()
        && !is_tmp_root(rt)
        && is_owner_private_dir(rt)
    {
        let candidate = rt.join("aac-agy-usage");
        if ensure_owner_private_dir(&candidate).is_ok() {
            return Ok(candidate);
        }
    }
    let candidate = private_cache_dir(home)?.join("agy-usage");
    ensure_owner_private_dir(&candidate)?;
    Ok(candidate)
}

pub(crate) fn private_cache_dir(home: &Path) -> Result<PathBuf, ()> {
    if !home.is_absolute() || !is_owned_real_dir(home) {
        return Err(());
    }
    let cache = home.join(".cache");
    ensure_owned_dir(&cache)?;
    let aac_cache = cache.join("ai-account-center");
    ensure_owned_dir(&aac_cache)?;
    Ok(aac_cache)
}

struct StagedAgyHome {
    path: PathBuf,
    _guard: tempfile::TempDir,
}

impl StagedAgyHome {
    fn create(home: &Path, runtime_dir: Option<&Path>, token_bytes: &[u8]) -> Result<Self, ()> {
        if token_bytes.is_empty() || token_bytes.len() > MAX_ACCESS_TOKEN_BYTES {
            return Err(());
        }
        parse_credential(token_bytes).map_err(|_| ())?;
        let token_text = std::str::from_utf8(token_bytes).map_err(|_| ())?;
        let parent = staged_parent_dir(home, runtime_dir)?;
        reclaim_stale_staged_dirs(&parent);
        let prefix = format!("{STAGED_PREFIX}{}-", std::process::id());
        let dir = tempfile::Builder::new()
            .prefix(&prefix)
            .tempdir_in(&parent)
            .map_err(|_| ())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700))
                .map_err(|_| ())?;
        }
        let root = dir.path().to_path_buf();
        let gemini = root.join(".gemini");
        let cli_dir = gemini.join("antigravity-cli");
        let config_dir = root.join(".config");
        let local_dir = root.join(".local");
        let share_dir = local_dir.join("share");
        let cache_dir = root.join(".cache");
        let tmp_dir = root.join("tmp");
        for sub in [
            &gemini,
            &cli_dir,
            &config_dir,
            &local_dir,
            &share_dir,
            &cache_dir,
            &tmp_dir,
        ] {
            ensure_owner_private_dir(sub)?;
        }
        aac_files::share::write_atomically(&cli_dir, "antigravity-oauth-token", token_text, 0o600)
            .map_err(|_| ())?;
        Ok(Self {
            path: root,
            _guard: dir,
        })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for StagedAgyHome {
    fn drop(&mut self) {
        remove_owned_tree_no_follow(&self.path, 0);
    }
}

fn classify_error_text(exit_code: Option<i32>, text: &str) -> AgyUsageOutcome {
    let lower = text.to_ascii_lowercase();
    if exit_code == Some(2)
        && (lower.contains("not available with a gemini api key")
            || lower.contains("does not include quota")
            || lower.contains("plan without quota"))
    {
        return AgyUsageOutcome::NoQuotaPlan;
    }
    if (exit_code == Some(2)
        && (lower.contains("unexpected argument")
            || lower.contains("unknown command")
            || lower.contains("unknown subcommand")
            || lower.contains("flags provided but not defined")))
        || lower.contains("unknown command \"usage\"")
    {
        return AgyUsageOutcome::UnsupportedVersion;
    }
    if lower.contains("please sign in")
        || lower.contains("sign in to view account usage")
        || lower.contains("not signed in")
        || lower.contains("error: authentication required")
        || lower.contains("unauthenticated")
        || lower.contains("invalid_grant")
    {
        return AgyUsageOutcome::NotSignedIn;
    }
    if lower.contains("not available with a gemini api key") {
        return AgyUsageOutcome::NoQuotaPlan;
    }
    AgyUsageOutcome::Unavailable
}

fn map_bucket(raw: &Map<String, Value>) -> Result<Value, ()> {
    let mut out = Map::new();
    if let Some(id) = raw
        .get("id")
        .or_else(|| raw.get("bucketId"))
        .and_then(Value::as_str)
    {
        out.insert("bucketId".into(), Value::String(id.to_owned()));
    }
    if let Some(name) = raw
        .get("name")
        .or_else(|| raw.get("displayName"))
        .and_then(Value::as_str)
    {
        out.insert("displayName".into(), Value::String(name.to_owned()));
    }
    if let Some(window) = raw.get("window").and_then(Value::as_str) {
        out.insert("window".into(), Value::String(window.to_owned()));
    }
    if let Some(frac) = raw
        .get("remaining_fraction")
        .or_else(|| raw.get("remainingFraction"))
        && !frac.is_null()
    {
        if frac.is_boolean() {
            return Err(());
        }
        let Some(num) = frac
            .as_f64()
            .filter(|n| n.is_finite() && (0.0..=1.0).contains(n))
        else {
            return Err(());
        };
        out.insert("remainingFraction".into(), json!(num));
    }
    if let Some(amt) = raw
        .get("remaining_amount")
        .or_else(|| raw.get("remainingAmount"))
        && !amt.is_null()
    {
        out.insert("remainingAmount".into(), amt.clone());
    }
    if let Some(reset) = raw
        .get("reset_time")
        .or_else(|| raw.get("resetTime"))
        .and_then(Value::as_str)
    {
        out.insert("resetTime".into(), Value::String(reset.to_owned()));
    }
    if let Some(unit) = raw.get("unit").and_then(Value::as_str) {
        out.insert("unit".into(), Value::String(unit.to_owned()));
    }
    if let Some(disabled) = raw.get("disabled")
        && !disabled.is_null()
    {
        let Some(b) = disabled.as_bool() else {
            return Err(());
        };
        out.insert("disabled".into(), Value::Bool(b));
    }
    if let Some(unlimited) = raw.get("unlimited")
        && !unlimited.is_null()
    {
        let Some(b) = unlimited.as_bool() else {
            return Err(());
        };
        out.insert("unlimited".into(), Value::Bool(b));
    }
    Ok(Value::Object(out))
}

pub fn parse_agy_usage_output(
    exit_code: Option<i32>,
    stdout: &[u8],
    stderr: &[u8],
) -> AgyUsageOutcome {
    if stdout.len() > OUTPUT_LIMIT {
        return AgyUsageOutcome::OversizedOutput;
    }
    if exit_code != Some(0) {
        let diag = if !stderr.is_empty() {
            String::from_utf8_lossy(stderr)
        } else {
            String::from_utf8_lossy(stdout)
        };
        return classify_error_text(exit_code, &diag);
    }
    if stdout.is_empty() {
        return AgyUsageOutcome::InvalidOutput;
    }
    let Ok(root) = parse_strict_json_object(stdout) else {
        return AgyUsageOutcome::InvalidOutput;
    };
    match root.get("status").and_then(Value::as_str) {
        Some("SUCCESS") => {}
        Some("ERROR" | "FAILED") => {
            let msg = root
                .get("error")
                .and_then(Value::as_str)
                .or_else(|| root.get("response").and_then(Value::as_str))
                .unwrap_or("");
            return classify_error_text(Some(1), msg);
        }
        _ => return AgyUsageOutcome::InvalidOutput,
    }
    let Some(cmd) = root.get("command").and_then(Value::as_object) else {
        return AgyUsageOutcome::InvalidOutput;
    };
    if cmd.get("name").and_then(Value::as_str) != Some("usage") {
        return AgyUsageOutcome::InvalidOutput;
    }
    let Some(data) = cmd.get("data").and_then(Value::as_object) else {
        return AgyUsageOutcome::InvalidOutput;
    };
    let raw_groups = match data.get("groups") {
        None | Some(Value::Null) => {
            return AgyUsageOutcome::Empty {
                summary: json!({ "groups": [] }),
            };
        }
        Some(Value::Array(groups)) => groups,
        Some(_) => return AgyUsageOutcome::InvalidOutput,
    };

    let mut mapped_groups = Vec::new();
    let mut raw_bucket_count = 0usize;
    for group in raw_groups.iter().take(32) {
        let Some(g_obj) = group.as_object() else {
            return AgyUsageOutcome::InvalidOutput;
        };
        let mut mapped_group = Map::new();
        if let Some(name) = g_obj
            .get("name")
            .or_else(|| g_obj.get("displayName"))
            .and_then(Value::as_str)
        {
            mapped_group.insert("displayName".into(), Value::String(name.to_owned()));
        }
        if let Some(models) = g_obj
            .get("model_ids")
            .or_else(|| g_obj.get("modelIds"))
            .and_then(Value::as_array)
        {
            let ids: Vec<Value> = models
                .iter()
                .filter_map(|v| v.as_str().map(|s| Value::String(s.to_owned())))
                .collect();
            if !ids.is_empty() {
                mapped_group.insert("modelIds".into(), Value::Array(ids));
            }
        }
        let mut mapped_buckets = Vec::new();
        match g_obj.get("buckets") {
            None | Some(Value::Null) => {}
            Some(Value::Array(buckets)) => {
                for bucket in buckets.iter().take(32) {
                    let Some(b_obj) = bucket.as_object() else {
                        return AgyUsageOutcome::InvalidOutput;
                    };
                    raw_bucket_count += 1;
                    let Ok(mapped) = map_bucket(b_obj) else {
                        return AgyUsageOutcome::InvalidOutput;
                    };
                    mapped_buckets.push(mapped);
                }
            }
            Some(_) => return AgyUsageOutcome::InvalidOutput,
        }
        mapped_group.insert("buckets".into(), Value::Array(mapped_buckets));
        mapped_groups.push(Value::Object(mapped_group));
    }

    let summary = json!({ "groups": mapped_groups });
    if raw_bucket_count == 0 {
        return AgyUsageOutcome::Empty { summary };
    }
    if summary_windows(&summary).is_empty() {
        return AgyUsageOutcome::InvalidOutput;
    }
    AgyUsageOutcome::Ok { summary }
}

pub fn run_agy_usage_with_token_bytes(
    binary: &Path,
    home: &Path,
    token_bytes: &[u8],
    timeout_ms: u64,
) -> AgyUsageOutcome {
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    run_agy_usage_with_runtime_dir(
        binary,
        home,
        runtime_dir.as_deref(),
        token_bytes,
        timeout_ms,
    )
}

pub fn run_agy_usage_with_runtime_dir(
    binary: &Path,
    home: &Path,
    runtime_dir: Option<&Path>,
    token_bytes: &[u8],
    timeout_ms: u64,
) -> AgyUsageOutcome {
    run_agy_usage_stoppable(
        binary,
        home,
        runtime_dir,
        token_bytes,
        timeout_ms,
        stop_flag(),
    )
}

/// Run one `agy usage` read in its own process group, stopping the whole group and removing the
/// staged token home when `stop` is set, when the read outruns `timeout_ms`, and when it exits
/// while a helper it started still holds its pipes.
pub fn run_agy_usage_stoppable(
    binary: &Path,
    home: &Path,
    runtime_dir: Option<&Path>,
    token_bytes: &[u8],
    timeout_ms: u64,
    stop: &AtomicBool,
) -> AgyUsageOutcome {
    run_agy_usage_stoppable_inner(
        binary,
        home,
        runtime_dir,
        token_bytes,
        timeout_ms,
        stop,
        AgyWaitModel {
            try_wait: std::process::Child::try_wait,
            now: Instant::now,
            #[cfg(all(test, unix))]
            observe_drain: None,
        },
    )
}

#[cfg(all(test, unix))]
type ObserveDrain = Box<dyn FnOnce(Instant, &mut PipeRead)>;

struct AgyWaitModel<W, N> {
    try_wait: W,
    now: N,
    #[cfg(all(test, unix))]
    observe_drain: Option<ObserveDrain>,
}

fn run_agy_usage_stoppable_inner<W, N>(
    binary: &Path,
    home: &Path,
    runtime_dir: Option<&Path>,
    token_bytes: &[u8],
    timeout_ms: u64,
    stop: &AtomicBool,
    wait_model: AgyWaitModel<W, N>,
) -> AgyUsageOutcome
where
    W: FnMut(&mut std::process::Child) -> std::io::Result<Option<std::process::ExitStatus>>,
    N: FnMut() -> Instant,
{
    if !validate_agy_binary(binary) {
        return AgyUsageOutcome::UnsafeBinary;
    }
    let Ok(staged) = StagedAgyHome::create(home, runtime_dir, token_bytes) else {
        return AgyUsageOutcome::StagingUnavailable;
    };
    run_staged(&staged, binary, &USAGE_ARGS, timeout_ms, stop, wait_model)
}

/// Let `agy` renew a copy of a sign-in in a private staged home by listing models, which reads no
/// quota, and return that copy as `agy` left it together with what `agy` said about the login; the
/// original file is never touched. `now` is the clock that `timeout_ms` is measured on.
pub fn refreshed_token(
    binary: &Path,
    home: &Path,
    token_bytes: &[u8],
    timeout_ms: u64,
    now: impl FnMut() -> Instant,
) -> (AgyUsageOutcome, Option<Vec<u8>>) {
    if !validate_agy_binary(binary) {
        return (AgyUsageOutcome::UnsafeBinary, None);
    }
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let Ok(staged) = StagedAgyHome::create(home, runtime_dir.as_deref(), token_bytes) else {
        return (AgyUsageOutcome::StagingUnavailable, None);
    };
    let outcome = run_staged(
        &staged,
        binary,
        &RENEW_ARGS,
        timeout_ms,
        stop_flag(),
        AgyWaitModel {
            try_wait: std::process::Child::try_wait,
            now,
            #[cfg(all(test, unix))]
            observe_drain: None,
        },
    );
    let renewed = aac_files::read_bounded(
        &staged
            .path()
            .join(".gemini")
            .join("antigravity-cli")
            .join("antigravity-oauth-token"),
        MAX_ACCESS_TOKEN_BYTES,
    )
    .ok();
    (outcome, renewed)
}

const USAGE_ARGS: [&str; 2] = ["usage", "--json"];
const RENEW_ARGS: [&str; 1] = ["models"];

fn run_staged<W, N>(
    staged: &StagedAgyHome,
    binary: &Path,
    args: &[&str],
    timeout_ms: u64,
    stop: &AtomicBool,
    wait_model: AgyWaitModel<W, N>,
) -> AgyUsageOutcome
where
    W: FnMut(&mut std::process::Child) -> std::io::Result<Option<std::process::ExitStatus>>,
    N: FnMut() -> Instant,
{
    let mut try_wait = wait_model.try_wait;
    let mut now = wait_model.now;
    #[cfg(all(test, unix))]
    let observe_drain = wait_model.observe_drain;
    let mut dbus_addr = std::ffi::OsString::from("unix:path=");
    dbus_addr.push(staged.path().join("no-bus"));
    let staged_tmp = staged.path().join("tmp");

    let ssh_connection = std::env::var_os("SSH_CONNECTION")
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| std::ffi::OsString::from("127.0.0.1 0 127.0.0.1 0"));
    let mut cmd = Command::new(binary);
    cmd.args(args)
        .current_dir(staged.path())
        .env_clear()
        .env("HOME", staged.path())
        .env("USERPROFILE", staged.path())
        .env("SSH_CONNECTION", &ssh_connection)
        .env(AGY_FILE_TOKEN_STORAGE_ENV, "true")
        .env("DBUS_SESSION_BUS_ADDRESS", &dbus_addr)
        .env("XDG_RUNTIME_DIR", &staged_tmp)
        .env("XDG_CONFIG_HOME", staged.path().join(".config"))
        .env("XDG_DATA_HOME", staged.path().join(".local").join("share"))
        .env("XDG_CACHE_HOME", staged.path().join(".cache"))
        .env("TMPDIR", &staged_tmp)
        .env("NO_COLOR", "1")
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for key in ["SSL_CERT_FILE", "SSL_CERT_DIR"] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    if std::env::var_os("SSL_CERT_FILE").is_none() && std::env::var_os("SSL_CERT_DIR").is_none() {
        for candidate in [
            "/etc/ssl/certs/ca-certificates.crt",
            "/etc/ssl/certs/ca-bundle.crt",
            "/etc/pki/tls/certs/ca-bundle.crt",
            "/etc/ssl/cert.pem",
        ] {
            if Path::new(candidate).exists() {
                cmd.env("SSL_CERT_FILE", candidate);
                break;
            }
        }
    }

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        cmd.process_group(0);
    }

    let Ok(child) = cmd.spawn() else {
        return AgyUsageOutcome::Unavailable;
    };
    let mut running = AgyChild::new(child);
    let Some(stdout_pipe) = running.child.stdout.take() else {
        return AgyUsageOutcome::Unavailable;
    };
    let Some(stderr_pipe) = running.child.stderr.take() else {
        return AgyUsageOutcome::Unavailable;
    };

    let oversized = Arc::new(AtomicBool::new(false));
    let mut stdout_read = read_pipe(stdout_pipe, OUTPUT_LIMIT, Some(Arc::clone(&oversized)));
    let mut stderr_read = read_pipe(stderr_pipe, STDERR_LIMIT, None);

    let deadline = now() + Duration::from_millis(timeout_ms.max(50));
    enum WaitResult {
        Exited(Option<i32>),
        Oversized,
        TimedOut,
        Stopped,
    }
    let wait_result = loop {
        if oversized.load(Ordering::Relaxed) {
            break WaitResult::Oversized;
        }
        if stop.load(Ordering::Acquire) {
            break WaitResult::Stopped;
        }
        match try_wait(&mut running.child) {
            Ok(Some(status)) => break WaitResult::Exited(status.code()),
            Ok(None) if now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => break WaitResult::TimedOut,
        }
    };
    running.stop();

    match wait_result {
        WaitResult::Oversized => AgyUsageOutcome::OversizedOutput,
        WaitResult::TimedOut | WaitResult::Stopped => AgyUsageOutcome::Timeout,
        WaitResult::Exited(code) => {
            let drain_deadline = deadline.max(Instant::now() + EXIT_DRAIN_GRACE);
            #[cfg(all(test, unix))]
            if let Some(observe) = observe_drain {
                observe(drain_deadline, &mut stdout_read);
            }
            let stdout_bytes = stdout_read.drain(drain_deadline);
            let stderr_bytes = stderr_read.drain(drain_deadline).unwrap_or_default();
            match stdout_bytes {
                Some(stdout_bytes) => parse_agy_usage_output(code, &stdout_bytes, &stderr_bytes),
                None => AgyUsageOutcome::Timeout,
            }
        }
    }
}

#[cfg(all(test, unix))]
thread_local! {
    static AGY_CHILD_KILLPG_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

struct AgyChild {
    child: std::process::Child,
    stopped: bool,
}

impl AgyChild {
    fn new(child: std::process::Child) -> Self {
        Self {
            child,
            stopped: false,
        }
    }

    fn stop(&mut self) {
        if self.stopped {
            return;
        }
        self.stopped = true;
        #[cfg(unix)]
        if let Ok(pgid) = i32::try_from(self.child.id()) {
            #[cfg(test)]
            AGY_CHILD_KILLPG_CALLS.with(|calls| calls.set(calls.get() + 1));
            let _ = nix::sys::signal::killpg(
                nix::unistd::Pid::from_raw(pgid),
                nix::sys::signal::Signal::SIGKILL,
            );
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for AgyChild {
    fn drop(&mut self) {
        self.stop();
    }
}

struct PipeRead {
    handle: Option<std::thread::JoinHandle<()>>,
    body: mpsc::Receiver<Vec<u8>>,
}

impl PipeRead {
    fn drain(&mut self, deadline: Instant) -> Option<Vec<u8>> {
        let body = self
            .body
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .ok();
        self.reap();
        body
    }

    fn reap(&mut self) {
        if self
            .handle
            .as_ref()
            .is_some_and(std::thread::JoinHandle::is_finished)
            && let Some(handle) = self.handle.take()
        {
            let _ = handle.join();
        }
    }
}

impl Drop for PipeRead {
    fn drop(&mut self) {
        self.reap();
    }
}

fn read_pipe(
    mut pipe: impl Read + Send + 'static,
    limit: usize,
    oversized: Option<Arc<AtomicBool>>,
) -> PipeRead {
    let (sender, body) = mpsc::channel();
    let handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    let take = n.min((limit + 1).saturating_sub(buf.len()));
                    buf.extend_from_slice(&chunk[..take]);
                    if buf.len() > limit
                        && let Some(flag) = &oversized
                    {
                        flag.store(true, Ordering::Relaxed);
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        drop(pipe);
        let _ = sender.send(buf);
    });
    PipeRead {
        handle: Some(handle),
        body,
    }
}

fn window_text(value: Option<&Value>) -> Option<String> {
    let text = value?.as_str()?.trim();
    if text.is_empty()
        || text.chars().count() > 160
        || text.chars().any(|c| c < '\u{20}' || c == '\u{7f}')
    {
        return None;
    }
    Some(text.to_owned())
}

fn bucket_key(value: Option<&Value>) -> Option<String> {
    let text = value?.as_str()?;
    if text.is_empty()
        || text.len() > 80
        || !text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return None;
    }
    Some(text.to_ascii_lowercase())
}

fn round_percent(value: f64) -> f64 {
    let clamped = value.clamp(0.0, 100.0);
    aac_num::py::round(clamped, 4).unwrap_or(clamped)
}

/// Map one parsed `agy usage` summary to dashboard quota windows.
pub fn summary_windows(summary: &Value) -> Vec<Value> {
    let Some(groups) = summary.get("groups").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut windows = Vec::new();
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for (group_index, group) in groups.iter().take(32).enumerate() {
        let Some(group_obj) = group.as_object() else {
            continue;
        };
        let group_name = window_text(
            group_obj
                .get("displayName")
                .or_else(|| group_obj.get("name")),
        )
        .unwrap_or_else(|| "Antigravity".to_owned());
        let model_ids: Vec<Value> = group_obj
            .get("modelIds")
            .and_then(Value::as_array)
            .map(|ids| {
                ids.iter()
                    .filter_map(|id| window_text(Some(id)).map(Value::String))
                    .take(64)
                    .collect()
            })
            .unwrap_or_default();
        let Some(buckets) = group_obj.get("buckets").and_then(Value::as_array) else {
            continue;
        };
        for (bucket_index, bucket) in buckets.iter().take(32).enumerate() {
            let Some(bucket_obj) = bucket.as_object() else {
                continue;
            };
            let Some(fraction) = bucket_obj
                .get("remainingFraction")
                .and_then(Value::as_f64)
                .filter(|value| value.is_finite() && (0.0..=1.0).contains(value))
            else {
                continue;
            };
            let (window_label, minutes): (String, Option<f64>) =
                match bucket_obj.get("window").and_then(Value::as_str) {
                    Some("5h") => ("5-hour".to_owned(), Some(300.0)),
                    Some("weekly") => ("Weekly".to_owned(), Some(10_080.0)),
                    _ => (
                        window_text(
                            bucket_obj
                                .get("displayName")
                                .or_else(|| bucket_obj.get("name")),
                        )
                        .unwrap_or_else(|| "Quota".to_owned()),
                        None,
                    ),
                };
            let base_key = bucket_key(bucket_obj.get("bucketId").or_else(|| bucket_obj.get("id")))
                .unwrap_or_else(|| format!("agy-{group_index}-{bucket_index}"));
            let count = seen.entry(base_key.clone()).or_insert(0);
            *count += 1;
            let key = if *count == 1 {
                base_key
            } else {
                format!("{base_key}-{count}")
            };
            let remaining = round_percent(fraction * 100.0);
            let used = round_percent(100.0 - remaining);
            let reset = bucket_obj
                .get("resetTime")
                .and_then(Value::as_str)
                .filter(|text| {
                    parse_iso_datetime_utc_ms(text)
                        .map(|(ms, _)| ms > 0)
                        .unwrap_or(false)
                });
            let mut window = json!({
                "key": key,
                "label": format!("{group_name} · {window_label}"),
                "usedPercent": used,
                "remainingPercent": remaining,
                "resetAt": reset,
                "windowMinutes": minutes,
                "used": Value::Null,
                "limit": Value::Null,
                "unit": Value::Null,
                "kind": "rate_limit",
            });
            if !model_ids.is_empty() {
                window["modelIds"] = Value::Array(model_ids.clone());
            }
            windows.push(window);
        }
    }
    windows
}

fn verb_reply(status: &'static str, reason: &'static str) -> Value {
    json!({"status": status, "reason": reason, "windows": []})
}

fn valid_profile_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn verb_home(args: &Map<String, Value>) -> Option<PathBuf> {
    match args.get("home") {
        Some(value) => value
            .as_str()
            .map(PathBuf::from)
            .filter(|path| path.is_absolute()),
        None => std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .filter(|path| path.is_absolute()),
    }
}

/// Run one `agy-usage` agent verb request inside the request's own deadline.
pub async fn run_verb(args: &Value, deadline_ms: u64) -> Result<Value, Failure> {
    let refused = |reason: &'static str| Failure::new(Cause::Refused, reason);
    let Some(obj) = args.as_object() else {
        return Err(refused("invalid agy-usage args"));
    };
    if obj.keys().any(|key| {
        !matches!(
            key.as_str(),
            "profileId" | "credentialBase64" | "home" | "agyBinary"
        )
    }) {
        return Err(refused("unexpected agy-usage field"));
    }
    let Some(profile_id) = obj.get("profileId").and_then(Value::as_str) else {
        return Err(refused("missing profile id"));
    };
    if !valid_profile_id(profile_id) {
        return Err(refused("invalid profile id"));
    }
    let Some(encoded) = obj.get("credentialBase64").and_then(Value::as_str) else {
        return Err(refused("missing credential"));
    };
    if encoded.is_empty() || encoded.len() > 24_000 {
        return Err(refused("invalid credential size"));
    }
    let Ok(token_bytes) = STANDARD.decode(encoded) else {
        return Err(refused("invalid credential encoding"));
    };
    if token_bytes.is_empty()
        || token_bytes.len() > MAX_ACCESS_TOKEN_BYTES
        || parse_credential(&token_bytes).is_err()
    {
        return Err(refused("invalid credential"));
    }
    let Some(home) = verb_home(obj) else {
        return Ok(verb_reply(
            "unavailable",
            "Could not read Antigravity limits.",
        ));
    };
    let binary = match obj.get("agyBinary") {
        Some(value) => match value
            .as_str()
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
        {
            Some(path) => path,
            None => return Err(refused("invalid agy binary path")),
        },
        None => match default_agy_binary(&home) {
            Some(path) => path,
            None => {
                return Ok(verb_reply(
                    "no_agy",
                    "Antigravity limits need agy on a computer with the AAC agent.",
                ));
            }
        },
    };
    match std::fs::symlink_metadata(&binary) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(verb_reply(
                "no_agy",
                "Antigravity limits need agy on a computer with the AAC agent.",
            ));
        }
        Err(_) => {
            return Ok(verb_reply(
                "unavailable",
                "Could not read Antigravity limits.",
            ));
        }
    }
    if !validate_agy_binary(&binary) {
        return Ok(verb_reply(
            "unavailable",
            "Could not read Antigravity limits.",
        ));
    }
    let budget_ms = deadline_ms.min(DEFAULT_TIMEOUT_MS);
    let outcome = crate::blocking(move || {
        Ok(run_agy_usage_with_token_bytes(
            &binary,
            &home,
            &token_bytes,
            budget_ms,
        ))
    })
    .await?;
    Ok(match outcome {
        AgyUsageOutcome::Ok { summary } => {
            let windows = summary_windows(&summary);
            if windows.is_empty() {
                verb_reply(
                    "unavailable",
                    "Antigravity did not return usable quota information.",
                )
            } else {
                json!({
                    "status": "ok",
                    "quotaMethod": METHOD_AGY_USAGE,
                    "windows": windows,
                })
            }
        }
        AgyUsageOutcome::Empty { .. } => verb_reply(
            "unavailable",
            "Antigravity did not return usable quota information.",
        ),
        AgyUsageOutcome::NoQuotaPlan => verb_reply(
            "no_quota_plan",
            "This Antigravity plan does not include bundled coding quota.",
        ),
        AgyUsageOutcome::NotSignedIn => verb_reply(
            "needs_sign_in",
            "Sign in with Google to see Antigravity limits.",
        ),
        AgyUsageOutcome::UnsupportedVersion => verb_reply(
            "update_antigravity",
            "Update Antigravity to 1.5.22 or newer to see limits.",
        ),
        AgyUsageOutcome::Timeout => verb_reply(
            "unavailable",
            "Antigravity limits could not be read in time.",
        ),
        AgyUsageOutcome::UnsupportedPlatform | AgyUsageOutcome::UnsafeBinary => verb_reply(
            "no_agy",
            "Antigravity limits need agy on a computer with the AAC agent.",
        ),
        _ => verb_reply("unavailable", "Could not read Antigravity limits."),
    })
}

fn read_token_file(path: &Path, access_token: &str) -> Option<Vec<u8>> {
    let bytes = aac_files::read_bounded(path, MAX_ACCESS_TOKEN_BYTES).ok()?;
    let parsed = parse_credential(&bytes).ok()?;
    (parsed.access_token == access_token).then_some(bytes)
}

fn sorted_entries(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    paths.truncate(32);
    paths
}

fn saved_token_bytes(home: &Path, access_token: &str) -> Option<Vec<u8>> {
    let instances = home.join(".ccs").join("antigravity-instances");
    for profile_dir in sorted_entries(&instances) {
        for file in sorted_entries(&profile_dir.join("ubuntu")) {
            let is_credential = file
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("credential-") && name.ends_with(".bin"));
            if is_credential && let Some(bytes) = read_token_file(&file, access_token) {
                return Some(bytes);
            }
        }
    }
    None
}

/// Read quotas for the agent host's own Antigravity login file, bound to its access token.
pub fn run_agy_usage_for_home(
    home: &Path,
    binary_override: Option<&Path>,
    access_token: &str,
    _expiry_ms: Option<i64>,
    _now_ms: i64,
    timeout_ms: u64,
) -> AgyUsageOutcome {
    let native_path = home
        .join(".gemini")
        .join("antigravity-cli")
        .join("antigravity-oauth-token");
    let Some(token_bytes) = read_token_file(&native_path, access_token)
        .or_else(|| saved_token_bytes(home, access_token))
    else {
        return AgyUsageOutcome::Unavailable;
    };
    run_agy_usage_for_token(home, binary_override, &token_bytes, timeout_ms)
}

/// Read quotas for one sign-in the caller already holds, on a staged copy in the agent's home.
pub fn run_agy_usage_for_token(
    home: &Path,
    binary_override: Option<&Path>,
    token_bytes: &[u8],
    timeout_ms: u64,
) -> AgyUsageOutcome {
    let Some(binary) = agy_binary(home, binary_override) else {
        return AgyUsageOutcome::UnsupportedPlatform;
    };
    run_agy_usage_with_token_bytes(&binary, home, token_bytes, timeout_ms)
}

pub(crate) fn agy_binary(home: &Path, binary_override: Option<&Path>) -> Option<PathBuf> {
    binary_override
        .map(Path::to_path_buf)
        .or_else(|| default_agy_binary(home))
}

#[cfg(all(test, unix))]
mod tests {
    use super::{
        AGY_CHILD_KILLPG_CALLS, AgyChild, AgyUsageOutcome, AgyWaitModel, ObserveDrain, PipeRead,
        read_pipe, run_agy_usage_for_home, run_agy_usage_stoppable_inner, stop_flag,
    };
    use std::cell::Cell;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, ExitStatus, Stdio};
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    fn must<T, E: std::fmt::Display>(result: Result<T, E>, action: &str) -> T {
        match result {
            Ok(value) => value,
            Err(error) => panic!("{action}: {error}"),
        }
    }

    fn credential_bytes() -> Vec<u8> {
        serde_json::json!({
            "auth_method": "consumer",
            "token": {
                "access_token": "fixture-access",
                "refresh_token": "fixture-refresh",
                "token_type": "Bearer",
                "expiry": "2026-12-03T10:00:00Z"
            }
        })
        .to_string()
        .into_bytes()
    }

    fn ok_usage_json() -> String {
        serde_json::json!({
            "status": "SUCCESS",
            "command": {
                "name": "usage",
                "data": {
                    "groups": [{
                        "name": "Gemini Models",
                        "buckets": [{
                            "id": "gemini-5h",
                            "name": "5-Hour Limit Remaining",
                            "window": "5h",
                            "remaining_fraction": 0.75,
                            "reset_time": "2026-12-03T04:00:00Z"
                        }]
                    }]
                }
            }
        })
        .to_string()
    }

    fn fake_agy(dir: &Path, body: &str) -> PathBuf {
        let bin_dir = dir.join("bin");
        must(
            fs::create_dir_all(&bin_dir),
            "create the fake agy directory",
        );
        must(
            fs::set_permissions(&bin_dir, fs::Permissions::from_mode(0o755)),
            "protect the fake agy directory",
        );
        let bin = bin_dir.join("agy");
        must(
            aac_test_support::write_executable(&bin, body, 0o700),
            "write the fake agy",
        );
        bin
    }

    #[test]
    fn agy_child_stop_and_drop_kill_the_process_group_once() {
        let child = match std::process::Command::new("sleep").arg("5").spawn() {
            Ok(child) => child,
            Err(error) => panic!("sleep did not spawn: {error}"),
        };
        let mut running = AgyChild::new(child);
        AGY_CHILD_KILLPG_CALLS.with(|calls| calls.set(0));
        running.stop();
        drop(running);
        let calls = AGY_CHILD_KILLPG_CALLS.with(|calls| calls.get());
        assert_eq!(
            calls, 1,
            "stop and drop signalled the process group {calls} times"
        );
    }

    struct ReleaseStdout {
        path: PathBuf,
        child: Option<Child>,
    }

    fn wait_for_exit(child: &mut Child, wait: Duration) -> std::io::Result<Option<ExitStatus>> {
        let cap = Instant::now() + wait;
        loop {
            let status = child.try_wait()?;
            if status.is_some() || Instant::now() >= cap {
                return Ok(status);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn wait_until_read(stdout: &PipeRead, wait: Duration) {
        let cap = Instant::now() + wait;
        while !stdout
            .handle
            .as_ref()
            .is_none_or(std::thread::JoinHandle::is_finished)
        {
            assert!(
                Instant::now() < cap,
                "the agy stdout reader did not finish within 30 seconds of the exit"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    impl ReleaseStdout {
        fn start(dir: &Path) -> (Self, PipeRead) {
            let ready = dir.join("stdout-held");
            let mut holder = Self {
                path: dir.join("release-stdout"),
                child: None,
            };
            let child = holder.child.insert(must(
                Command::new("/usr/bin/perl")
                    .args([
                        "-MPOSIX=setsid",
                        "-MTime::HiRes=usleep",
                        "-e",
                        r#"
my (undef, $dir, $ready, $release) = @ARGV;
$SIG{ALRM} = sub { die "agy stdout was not released within 90 seconds\n" };
alarm 90;
my $session = setsid();
die "could not start the agy stdout holder in a new session\n"
    unless defined($session) && $session >= 0;
exit unless -d $dir;
open(my $signal, ">", $ready) or die "could not signal the agy stdout hold: $!\n";
close($signal);
usleep(5_000) while -d $dir && !-e $release;
"#,
                        "aac-agy-edge-stdout-holder",
                    ])
                    .arg(dir)
                    .arg(&ready)
                    .arg(&holder.path)
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .spawn(),
                "start the agy stdout holder",
            ));
            let stdout = child
                .stdout
                .take()
                .expect("the agy holder has a stdout pipe");
            let cap = Instant::now() + Duration::from_secs(30);
            while !ready.exists() {
                assert!(
                    Instant::now() < cap,
                    "the agy stdout holder was not ready within 30 seconds"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
            (holder, read_pipe(stdout, super::OUTPUT_LIMIT, None))
        }
    }

    impl Drop for ReleaseStdout {
        fn drop(&mut self) {
            let released = fs::write(&self.path, b"").is_ok();
            if let Some(child) = &mut self.child {
                let exited = wait_for_exit(child, Duration::from_secs(30))
                    .is_ok_and(|status| status.is_some_and(|status| status.success()));
                if !exited {
                    let _ = child.kill();
                    let _ = wait_for_exit(child, Duration::from_secs(30));
                }
                assert!(
                    (released && exited) || std::thread::panicking(),
                    "the agy stdout holder did not exit cleanly within 30 seconds of release"
                );
            }
        }
    }

    fn read_at_deadline_edge(
        bin: &Path,
        home: &Path,
        stdout_held: Option<PipeRead>,
    ) -> AgyUsageOutcome {
        let started = Instant::now() - Duration::from_secs(1);
        let deadline = started + Duration::from_millis(300);
        let expect_pending = stdout_held.is_some();
        let initialized = Cell::new(false);
        let probed_pending = Cell::new(false);
        let checked_pending = Cell::new(false);
        let exited_at = Rc::new(Cell::new(None));
        let exit_seen = Rc::clone(&exited_at);
        let observe_drain: ObserveDrain = Box::new(move |drain_deadline, stdout: &mut PipeRead| {
            let exited: Instant = exit_seen
                .get()
                .expect("the agy exit was seen before the drain");
            assert!(
                drain_deadline > deadline && drain_deadline >= exited + super::EXIT_DRAIN_GRACE,
                "the finished agy read had no drain grace"
            );
            match stdout_held {
                Some(held) => *stdout = held,
                None => wait_until_read(stdout, Duration::from_secs(30)),
            }
        });
        run_agy_usage_stoppable_inner(
            bin,
            home,
            None,
            &credential_bytes(),
            300,
            stop_flag(),
            AgyWaitModel {
                try_wait: |child: &mut std::process::Child| {
                    if expect_pending && !probed_pending.replace(true) {
                        return Ok(None);
                    }
                    assert!(
                        !expect_pending || checked_pending.get(),
                        "the agy deadline was not checked after the pending read"
                    );
                    let status = wait_for_exit(child, Duration::from_secs(30))?
                        .expect("the agy child did not exit within 30 seconds");
                    exited_at.set(Some(Instant::now()));
                    Ok(Some(status))
                },
                now: || {
                    if !initialized.replace(true)
                        || (probed_pending.get() && !checked_pending.replace(true))
                    {
                        started
                    } else {
                        deadline + Duration::from_millis(1)
                    }
                },
                observe_drain: Some(observe_drain),
            },
        )
    }

    #[test]
    fn an_exit_at_the_deadline_edge_still_answers_its_finished_read() {
        let dir = must(tempfile::tempdir(), "create the agy fixture directory");
        let home = dir.path().join("home");
        must(fs::create_dir_all(&home), "create the agy fixture home");
        must(
            fs::write(dir.path().join("ok.json"), ok_usage_json()),
            "write the agy usage fixture",
        );
        let bin = fake_agy(
            dir.path(),
            "#!/bin/sh\nexec cat \"${0%/bin/agy}/ok.json\"\n",
        );
        let (release, held_stdout) = ReleaseStdout::start(dir.path());
        assert_eq!(
            read_at_deadline_edge(&bin, &home, Some(held_stdout)),
            AgyUsageOutcome::Timeout,
            "an agy stdout pipe still held open at the end of the grace period times out"
        );
        drop(release);
        let outcome = read_at_deadline_edge(&bin, &home, None);
        assert!(
            matches!(outcome, AgyUsageOutcome::Ok { .. }),
            "a read that exits at the deadline edge answers its finished output: {outcome:?}"
        );
    }

    #[test]
    fn the_limits_of_agys_own_login_are_read_from_the_file_agy_writes() {
        let dir = must(tempfile::tempdir(), "create the agy fixture directory");
        let home = dir.path().join("home");
        let native = home.join(".gemini/antigravity-cli");
        must(fs::create_dir_all(&native), "create the agy fixture home");
        let written = serde_json::json!({
            "auth_method": "consumer",
            "id_token_email": "person@example.com",
            "token": {
                "access_token": "fixture-access",
                "refresh_token": "fixture-refresh",
                "token_type": "Bearer",
                "expiry": "2026-12-03T10:00:00Z",
                "expires_in": 3599
            }
        });
        must(
            fs::write(native.join("antigravity-oauth-token"), written.to_string()),
            "write the login",
        );
        must(
            fs::write(dir.path().join("ok.json"), ok_usage_json()),
            "write the agy usage fixture",
        );
        let bin = fake_agy(
            dir.path(),
            "#!/bin/sh\nexec cat \"${0%/bin/agy}/ok.json\"\n",
        );

        let outcome = run_agy_usage_for_home(&home, Some(&bin), "fixture-access", None, 0, 30_000);

        assert!(matches!(outcome, AgyUsageOutcome::Ok { .. }), "{outcome:?}");
    }

    #[test]
    fn the_read_gives_agy_the_file_storage_setting_it_knows() {
        let dir = must(tempfile::tempdir(), "create the agy fixture directory");
        let home = dir.path().join("home");
        let native = home.join(".gemini/antigravity-cli");
        must(fs::create_dir_all(&native), "create the agy fixture home");
        let written = serde_json::json!({
            "auth_method": "consumer",
            "id_token_email": "person@example.com",
            "token": {
                "access_token": "fixture-access",
                "refresh_token": "fixture-refresh",
                "token_type": "Bearer",
                "expiry": "2026-12-03T10:00:00Z",
                "expires_in": 3599
            }
        });
        must(
            fs::write(native.join("antigravity-oauth-token"), written.to_string()),
            "write the login",
        );
        must(
            fs::write(dir.path().join("ok.json"), ok_usage_json()),
            "write the agy usage fixture",
        );
        let bin = fake_agy(
            dir.path(),
            "#!/bin/sh\n[ \"$AGY_CLI_FORCE_FILE_TOKEN_STORAGE\" = true ] || exit 9\nexec cat \"${0%/bin/agy}/ok.json\"\n",
        );

        let outcome = run_agy_usage_for_home(&home, Some(&bin), "fixture-access", None, 0, 30_000);

        assert!(
            matches!(outcome, AgyUsageOutcome::Ok { .. }),
            "agy answers only when the setting is the value it knows, true: {outcome:?}"
        );
    }

    #[test]
    fn neighbour_agy_that_only_asks_for_a_setting_reads_the_same_output() {
        let dir = must(tempfile::tempdir(), "create the agy fixture directory");
        let home = dir.path().join("home");
        let native = home.join(".gemini/antigravity-cli");
        must(fs::create_dir_all(&native), "create the agy native folder");
        let written = serde_json::json!({
            "auth_method": "consumer",
            "id_token_email": "person@example.com",
            "token": {
                "access_token": "fixture-access",
                "refresh_token": "fixture-refresh",
                "token_type": "Bearer",
                "expiry": "2026-12-03T10:00:00Z",
                "expires_in": 3599
            }
        });
        must(
            fs::write(native.join("antigravity-oauth-token"), written.to_string()),
            "write the login",
        );
        must(
            fs::write(dir.path().join("ok.json"), ok_usage_json()),
            "write the agy usage fixture",
        );
        let bin = fake_agy(
            dir.path(),
            "#!/bin/sh\n[ -n \"$AGY_CLI_FORCE_FILE_TOKEN_STORAGE\" ] || exit 9\nexec cat \"${0%/bin/agy}/ok.json\"\n",
        );

        let outcome = run_agy_usage_for_home(&home, Some(&bin), "fixture-access", None, 0, 30_000);

        assert!(
            matches!(outcome, AgyUsageOutcome::Ok { .. }),
            "a stand-in that only asks for the name still reads: {outcome:?}"
        );
    }

    #[test]
    fn a_read_that_outlives_the_deadline_times_out() {
        let dir = must(tempfile::tempdir(), "create the agy fixture directory");
        let home = dir.path().join("home");
        must(fs::create_dir_all(&home), "create the agy fixture home");
        let bin = fake_agy(dir.path(), "#!/bin/sh\nsleep 2\n");
        let started = Instant::now();
        let deadline = started + Duration::from_millis(300);
        let clock = Cell::new(started);
        let outcome = run_agy_usage_stoppable_inner(
            &bin,
            &home,
            None,
            &credential_bytes(),
            300,
            stop_flag(),
            AgyWaitModel {
                try_wait: std::process::Child::try_wait,
                now: move || {
                    let current = clock.get();
                    if current < deadline {
                        clock.set(deadline + Duration::from_millis(1));
                    }
                    current
                },
                observe_drain: None,
            },
        );
        assert_eq!(outcome, AgyUsageOutcome::Timeout);
    }
}
