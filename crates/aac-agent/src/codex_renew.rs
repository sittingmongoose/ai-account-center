//! Codex login renewal: asks Codex itself to refresh a pinned T3 login before it ends.
//!
//! The login is Codex's own file, and only Codex may change it. This module never talks to
//! OpenAI's token service: it starts Codex's app-server on a private temporary `CODEX_HOME` whose
//! `auth.json` is a link to the instance's file, and Codex resolves that link and replaces the
//! instance's file with an atomic rename. Success is what the file says afterwards, never what the
//! program printed.
#[cfg(unix)]
use crate::codex_reset::SANITIZED_HOME_PREFIX;
use crate::{
    codex_reset::{
        is_executable_file, jwt_payload, now_ms, reclaim_orphaned_codex_homes_live_safe,
        resolve_codex_binary, sanitized_codex_parent,
    },
    failover::{ToolCodexLogin, ToolLogin, codex_tool_login},
};
use serde_json::{Value, json};
use std::{
    ffi::OsStr,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// Less than three days of access token left is due.
pub const RENEW_DUE_MS: i64 = 3 * 24 * 60 * 60 * 1000;
/// The longest a single renewal may take, however much of its budget the caller left.
pub const RENEW_LIMIT: Duration = Duration::from_secs(60);
const MAX_AUTH_BYTES: u64 = 1024 * 1024;
const MAX_FRAME_BYTES: usize = 2 * 1024 * 1024;
const CLIENT_NAME: &str = "ai_account_center";
const BACKOFF_FIRST_MS: i64 = 30 * 60 * 1000;
const BACKOFF_MAX_MS: i64 = 6 * 60 * 60 * 1000;
const MAX_STATE_BYTES: u64 = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
struct AuthFile {
    account: String,
    email: String,
    expires: i64,
    last_refresh: Option<String>,
    has_refresh: bool,
    api_key: bool,
    digest: String,
}

impl AuthFile {
    fn snapshot(path: &Path, base: &Path) -> Option<Self> {
        use aac_files::read::{Ancestors, Mode, Owner, Read, ReadPolicy};
        let policy = ReadPolicy::capped(MAX_AUTH_BYTES)
            .ancestors(Ancestors::NoLinkBelow(base))
            .owner(Owner::Mine)
            .mode(Mode::Any);
        let Read::Bytes(bytes, _) = aac_files::read::read(path, &policy) else {
            return None;
        };
        let raw: Value = serde_json::from_slice(&bytes).ok()?;
        let tokens = &raw["tokens"];
        let claims = jwt_payload(tokens["id_token"].as_str()?)?;
        let account = claims["https://api.openai.com/auth"]["chatgpt_account_id"]
            .as_str()?
            .to_owned();
        let email = claims["email"]
            .as_str()
            .or_else(|| claims["https://api.openai.com/profile"]["email"].as_str())?
            .to_owned();
        let expires = jwt_payload(tokens["access_token"].as_str()?)?
            .get("exp")
            .and_then(Value::as_i64)
            .and_then(|seconds| seconds.checked_mul(1000))?;
        let has_refresh = tokens["refresh_token"]
            .as_str()
            .is_some_and(|token| !token.is_empty());
        Some(Self {
            account,
            email,
            expires,
            last_refresh: raw["last_refresh"].as_str().map(str::to_owned),
            has_refresh,
            api_key: raw["auth_mode"] == "apiKey",
            digest: aac_core::sha256_hex(&bytes),
        })
    }

    fn same_identity(&self, other: &Self) -> bool {
        self.account == other.account && self.email == other.email
    }

    fn renewed_from(&self, before: &Self) -> bool {
        self.digest != before.digest && self.same_identity(before) && self.expires > before.expires
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct RenewState {
    next_attempt: i64,
    failures: i32,
    refused_end: Option<i64>,
    refused_login: Option<String>,
}

impl RenewState {
    fn read(path: &Path) -> Self {
        let aac_files::read::Read::Bytes(bytes, _) =
            aac_files::read::private_store(path, MAX_STATE_BYTES)
        else {
            return Self::default();
        };
        let Ok(raw) = serde_json::from_slice::<Value>(&bytes) else {
            return Self::default();
        };
        if raw["version"] != 1 {
            return Self::default();
        }
        Self {
            next_attempt: raw["nextAttempt"].as_i64().unwrap_or(0),
            failures: raw["failures"].as_i64().unwrap_or(0).clamp(0, 64) as i32,
            refused_end: raw["refusedEnd"].as_i64(),
            refused_login: raw["refusedLogin"].as_str().map(str::to_owned),
        }
    }

    fn write(&self, parent: &Path, name: &str) {
        let body = json!({
            "version": 1,
            "nextAttempt": self.next_attempt,
            "failures": self.failures,
            "refusedEnd": self.refused_end,
            "refusedLogin": self.refused_login,
        });
        let text = format!("{body}\n");
        let _ = aac_files::share::write_atomically(parent, name, &text, 0o600);
    }

    fn refused(&self, before: &AuthFile) -> bool {
        self.refused_end == Some(before.expires)
            && self.refused_login.as_deref() == before.last_refresh.as_deref()
    }

    fn waited(&mut self, now: i64) {
        self.failures = self.failures.saturating_add(1);
        let step = u32::try_from(self.failures.saturating_sub(1)).unwrap_or(u32::MAX);
        let delay = BACKOFF_FIRST_MS
            .saturating_mul(1_i64.checked_shl(step.min(8)).unwrap_or(i64::MAX))
            .min(BACKOFF_MAX_MS);
        self.next_attempt = now.saturating_add(delay);
    }
}

fn failed(reason: &'static str) -> Value {
    json!({"outcome": "failed", "reason": reason})
}

fn answer(outcome: &'static str, ends: Option<i64>) -> Value {
    json!({"outcome": outcome, "endsAt": ends})
}

struct Home {
    dir: tempfile::TempDir,
}

impl Home {
    fn path(&self) -> &Path {
        self.dir.path()
    }

    #[cfg(unix)]
    fn create(ccs: &Path, home: &Path, runtime_dir: Option<&Path>, auth: &Path) -> Option<Self> {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let parent = sanitized_codex_parent(ccs, Some(home), runtime_dir).ok()?;
        let prefix = format!("{SANITIZED_HOME_PREFIX}{}-", std::process::id());
        let dir = tempfile::Builder::new()
            .prefix(&prefix)
            .tempdir_in(&parent)
            .ok()?;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).ok()?;
        symlink(auth, dir.path().join("auth.json")).ok()?;
        aac_files::share::write_atomically(
            dir.path(),
            "config.toml",
            "cli_auth_credentials_store = \"file\"\n",
            0o600,
        )
        .ok()?;
        Some(Self { dir })
    }

    #[cfg(not(unix))]
    fn create(_: &Path, _: &Path, _: Option<&Path>, _: &Path) -> Option<Self> {
        None
    }
}

struct Server {
    child: std::process::Child,
    #[cfg(windows)]
    job: crate::windows_job::Job,
    stopped: bool,
}

impl Server {
    fn start(home: &Path, binary: &Path) -> Option<Self> {
        let mut cmd = Command::new(binary);
        cmd.arg("app-server");
        cmd.env_clear();
        for name in ALLOWED_ENVIRONMENT {
            if let Some(value) = std::env::var_os(name) {
                cmd.env(name, value);
            }
        }
        cmd.env("HOME", home).env("CODEX_HOME", home);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        #[cfg(windows)]
        let job = crate::windows_job::Job::create()?;
        let child = cmd.spawn().ok()?;
        #[cfg(windows)]
        if !job.assign(&child) {
            return None;
        }
        Some(Self {
            child,
            #[cfg(windows)]
            job,
            stopped: false,
        })
    }

    fn stop(&mut self) {
        if self.stopped {
            return;
        }
        self.stopped = true;
        #[cfg(unix)]
        if let Ok(group) = i32::try_from(self.child.id()) {
            let _ = nix::sys::signal::killpg(
                nix::unistd::Pid::from_raw(group),
                nix::sys::signal::Signal::SIGKILL,
            );
        }
        #[cfg(windows)]
        self.job.close();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(unix)]
const ALLOWED_ENVIRONMENT: &[&str] = &[
    "PATH",
    "USER",
    "LOGNAME",
    "LANG",
    "LC_ALL",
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
];

#[cfg(windows)]
const ALLOWED_ENVIRONMENT: &[&str] = &[
    "PATH",
    "USER",
    "LOGNAME",
    "LANG",
    "LC_ALL",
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
    "SYSTEMROOT",
    "WINDIR",
];

fn reader(stream: impl Read + Send + 'static) -> std::sync::mpsc::Receiver<Value> {
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut lines = BufReader::new(stream);
        loop {
            let mut line = Vec::new();
            let read = lines
                .by_ref()
                .take(MAX_FRAME_BYTES as u64 + 1)
                .read_until(b'\n', &mut line);
            if !matches!(read, Ok(read) if read > 0) || line.len() > MAX_FRAME_BYTES {
                return;
            }
            if let Ok(value) = serde_json::from_slice::<Value>(&line)
                && send.send(value).is_err()
            {
                return;
            }
        }
    });
    receive
}

fn frame(frames: &std::sync::mpsc::Receiver<Value>, want: u64, deadline: Instant) -> Option<Value> {
    loop {
        let left = deadline.checked_duration_since(Instant::now())?;
        let value = frames.recv_timeout(left).ok()?;
        if value["id"].as_u64() == Some(want) {
            return Some(value);
        }
    }
}

fn say(stdin: &mut impl Write, frame: Value) -> Option<()> {
    let mut out = serde_json::to_vec(&frame).ok()?;
    out.push(b'\n');
    stdin.write_all(&out).ok()?;
    stdin.flush().ok()
}

fn converse(server: &mut Server, deadline: Instant) -> Option<bool> {
    let mut stdin = server.child.stdin.take()?;
    let frames = reader(server.child.stdout.take()?);
    say(
        &mut stdin,
        json!({"id":1,"method":"initialize","params":{
            "clientInfo":{"name":CLIENT_NAME,"version":env!("CARGO_PKG_VERSION")},
            "capabilities":{"experimentalApi":true}
        }}),
    )?;
    say(&mut stdin, json!({"method":"initialized"}))?;
    frame(&frames, 1, deadline)?;
    say(
        &mut stdin,
        json!({"id":2,"method":"getAuthStatus","params":{
            "includeToken":true,"refreshToken":true
        }}),
    )?;
    let reply = frame(&frames, 2, deadline)?;
    if reply.get("error").is_some_and(|error| !error.is_null()) {
        return None;
    }
    Some(
        reply["result"]["authToken"]
            .as_str()
            .is_some_and(|token| !token.is_empty()),
    )
}

fn lock_path(runtime_dir: Option<&Path>, parent: &Path, tag: &str) -> PathBuf {
    match runtime_dir.filter(|dir| dir.is_absolute() && aac_files::read::private_directory(dir)) {
        Some(shared) => shared.join(format!("aac-codex-renew-{tag}.lock")),
        None => parent.join(format!("codex-renew-{tag}.lock")),
    }
}

fn due(before: &AuthFile, now: i64, refused: bool) -> bool {
    before.has_refresh && (refused || before.expires <= now.saturating_add(RENEW_DUE_MS))
}

fn settle(before: &AuthFile, latest: &AuthFile, renewed: bool) -> Value {
    if !latest.same_identity(before) {
        return failed("identity-changed");
    }
    if latest.renewed_from(before) {
        return answer("renewed", Some(latest.expires));
    }
    if latest.digest != before.digest {
        return failed("changed");
    }
    if renewed {
        return failed("unchanged");
    }
    answer("signed-out", Some(latest.expires))
}

fn tag_of(auth: &Path) -> String {
    let resolved = std::fs::canonicalize(auth).unwrap_or_else(|_| auth.to_path_buf());
    #[cfg(unix)]
    let bytes = {
        use std::os::unix::ffi::OsStrExt;
        resolved.as_os_str().as_bytes().to_vec()
    };
    #[cfg(not(unix))]
    let bytes = resolved.to_string_lossy().as_bytes().to_vec();
    let tag = aac_core::sha256_hex(&bytes);
    tag[..32].to_owned()
}

struct Terms<'a> {
    home: &'a Path,
    runtime_dir: Option<&'a Path>,
    path_env: Option<&'a OsStr>,
    now: i64,
    refused: bool,
    limit: Duration,
}

fn renew(login: &ToolCodexLogin, ccs: &Path, terms: &Terms<'_>) -> Value {
    let auth = login.folder.join("auth.json");
    let tag = tag_of(&auth);
    let Ok(parent) = sanitized_codex_parent(ccs, Some(terms.home), terms.runtime_dir) else {
        return failed("unsafe-profile");
    };
    let lease = aac_files::try_lock_file(&lock_path(terms.runtime_dir, &parent, &tag)).ok();
    let Some(lease) = lease else {
        return failed("busy");
    };
    let state_name = format!("codex-renew-{tag}.json");
    let mut state = RenewState::read(&parent.join(&state_name));
    let Some(before) = AuthFile::snapshot(&auth, &login.folder) else {
        return failed("unreadable");
    };
    if before.account != login.account || !before.email.eq_ignore_ascii_case(&login.email) {
        return failed("identity-changed");
    }
    if before.api_key || !before.has_refresh {
        return answer("not-due", Some(before.expires));
    }
    if state.refused(&before) {
        return answer("signed-out", Some(before.expires));
    }
    if !due(&before, terms.now, terms.refused) {
        return answer("not-due", Some(before.expires));
    }
    if terms.now < state.next_attempt {
        return failed("waiting");
    }
    let binary = resolve_codex_binary(terms.home, terms.path_env);
    if !is_executable_file(&binary) {
        state.waited(terms.now);
        state.write(&parent, &state_name);
        return failed("tool-missing");
    }
    reclaim_orphaned_codex_homes_live_safe(ccs, Some(terms.home), terms.runtime_dir);
    let Some(temp) = Home::create(ccs, terms.home, terms.runtime_dir, &auth) else {
        state.waited(terms.now);
        state.write(&parent, &state_name);
        return failed("unsafe-profile");
    };
    let renewed = match Server::start(temp.path(), &binary) {
        Some(mut server) => {
            let renewed = converse(&mut server, Instant::now() + terms.limit);
            server.stop();
            renewed
        }
        None => None,
    };
    drop(temp);
    let Some(after) = AuthFile::snapshot(&auth, &login.folder) else {
        state.waited(terms.now);
        state.write(&parent, &state_name);
        return failed("unreadable");
    };
    let verdict = match renewed {
        None => {
            if after.renewed_from(&before) {
                answer("renewed", Some(after.expires))
            } else if after.same_identity(&before) {
                failed("no-answer")
            } else {
                failed("identity-changed")
            }
        }
        Some(true) => settle(&before, &after, true),
        Some(false) => {
            let settled = AuthFile::snapshot(&auth, &login.folder).unwrap_or_else(|| after.clone());
            if settled == after {
                settle(&before, &after, false)
            } else {
                settle(&before, &settled, false)
            }
        }
    };
    match verdict["outcome"].as_str() {
        Some("renewed") => {
            state = RenewState::default();
            state.write(&parent, &state_name);
        }
        Some("signed-out") => {
            state.failures = 0;
            state.next_attempt = 0;
            state.refused_end = Some(before.expires);
            state.refused_login = before.last_refresh.clone();
            state.write(&parent, &state_name);
        }
        _ => {
            state.waited(terms.now);
            state.write(&parent, &state_name);
        }
    }
    drop(lease);
    verdict
}

/// Renew one pinned Codex login when it is due, against an explicit home, runtime directory,
/// environment and clock (used by [`run`] and offline fixtures).
pub fn handle_at(
    request: &Value,
    home: &Path,
    runtime_dir: Option<&Path>,
    path_env: Option<&OsStr>,
    now: i64,
    limit: Duration,
) -> Value {
    let Some(object) = request.as_object() else {
        return failed("shape");
    };
    if object
        .keys()
        .any(|key| !matches!(key.as_str(), "pinIdentity" | "pinEmail" | "refused"))
    {
        return failed("shape");
    }
    if object
        .get("refused")
        .is_some_and(|refused| refused != true && refused != false)
    {
        return failed("shape");
    }
    let refused = object.get("refused") == Some(&json!(true));
    let Some(identity) = object
        .get("pinIdentity")
        .and_then(Value::as_str)
        .filter(|value| {
            value.len() == 64
                && value
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
    else {
        return failed("shape");
    };
    let Some(email) = object.get("pinEmail").and_then(Value::as_str) else {
        return failed("shape");
    };
    if !home.is_absolute() {
        return failed("no-home");
    }
    let ccs = home.join(".ccs");
    let login = match codex_tool_login(home, &ccs, identity) {
        ToolLogin::Found(login) => login,
        ToolLogin::Absent => return answer("no-login", None),
        ToolLogin::NotListed => return failed("not-listed"),
    };
    if !login.email.eq_ignore_ascii_case(email) {
        return failed("identity-changed");
    }
    renew(
        &login,
        &ccs,
        &Terms {
            home,
            runtime_dir,
            path_env,
            now,
            refused,
            limit,
        },
    )
}

/// The `codex-renew` agent verb: this process's `HOME`, `XDG_RUNTIME_DIR`, `PATH`, clock, and the
/// deadline the caller gave the request.
pub fn run(args: &Value, deadline_ms: u64) -> Result<Value, aac_core::Failure> {
    let Some(home) = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
    else {
        return Ok(failed("no-home"));
    };
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute());
    let path_env = std::env::var_os("PATH");
    let limit = Duration::from_millis(deadline_ms).min(RENEW_LIMIT);
    Ok(handle_at(
        args,
        &home,
        runtime_dir.as_deref(),
        path_env.as_deref(),
        now_ms(),
        limit,
    ))
}
