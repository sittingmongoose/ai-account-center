#[cfg(unix)]
use crate::codex_reset::SANITIZED_HOME_PREFIX;
use crate::{
    codex_reset::{
        is_executable_file, jwt_payload, now_ms, reclaim_orphaned_codex_homes_live_safe,
        resolve_codex_binary, sanitized_codex_parent,
    },
    failover::{ToolCodexLogin, ToolLogin, codex_tool_login, codex_tool_logins},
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
/// How long Codex may take to start and answer its handshake.
pub const START_LIMIT_MS: u64 = 20_000;
/// How long its own token request may then take; Codex allows that request forty-five seconds.
pub const REFRESH_LIMIT_MS: u64 = 50_000;
/// The whole renewal of one login, however much of the caller's budget is left.
pub const RENEW_LIMIT_MS: u64 = START_LIMIT_MS + REFRESH_LIMIT_MS;
/// The longest a single renewal may take.
pub const RENEW_LIMIT: Duration = Duration::from_millis(RENEW_LIMIT_MS);
/// A login Codex already renewed for a refusal waits this long before it is asked again.
pub const REFUSED_RENEWAL_WAIT_MS: i64 = 24 * 60 * 60 * 1000;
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
    refresh_digest: String,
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
        let refresh = tokens["refresh_token"].as_str().unwrap_or_default();
        let has_refresh = !refresh.is_empty();
        Some(Self {
            account,
            email,
            expires,
            last_refresh: raw["last_refresh"].as_str().map(str::to_owned),
            has_refresh,
            api_key: raw["auth_mode"] == "apiKey",
            digest: aac_core::sha256_hex(&bytes),
            refresh_digest: aac_core::sha256_hex(refresh.as_bytes()),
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
    renewed_end: Option<i64>,
    renewed_login: Option<String>,
    renewed_at: Option<i64>,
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
            renewed_end: raw["renewedEnd"].as_i64(),
            renewed_login: raw["renewedLogin"].as_str().map(str::to_owned),
            renewed_at: raw["renewedAt"].as_i64(),
        }
    }

    fn write(&self, parent: &Path, name: &str) {
        let body = json!({
            "version": 1,
            "nextAttempt": self.next_attempt,
            "failures": self.failures,
            "refusedEnd": self.refused_end,
            "refusedLogin": self.refused_login,
            "renewedEnd": self.renewed_end,
            "renewedLogin": self.renewed_login,
            "renewedAt": self.renewed_at,
        });
        let text = format!("{body}\n");
        let _ = aac_files::share::write_atomically(parent, name, &text, 0o600);
    }

    fn refused(&self, expires: i64, last_refresh: Option<&str>) -> bool {
        self.refused_end == Some(expires) && self.refused_login.as_deref() == last_refresh
    }

    fn renewed_for_refusal(&self, before: &AuthFile, now: i64) -> bool {
        self.renewed_end == Some(before.expires)
            && self.renewed_login.as_deref() == before.last_refresh.as_deref()
            && self
                .renewed_at
                .is_some_and(|at| now.saturating_sub(at) < REFUSED_RENEWAL_WAIT_MS)
    }

    fn remembered(&mut self, after: &AuthFile, now: i64) {
        self.failures = 0;
        self.next_attempt = 0;
        self.renewed_end = Some(after.expires);
        self.renewed_login = after.last_refresh.clone();
        self.renewed_at = Some(now);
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

enum Answer {
    Token,
    Refused,
    Unreadable,
}

fn converse(server: &mut Server, overall: Instant) -> Option<Answer> {
    let mut stdin = server.child.stdin.take()?;
    let frames = reader(server.child.stdout.take()?);
    let start = overall.min(Instant::now() + Duration::from_millis(START_LIMIT_MS));
    say(
        &mut stdin,
        json!({"id":1,"method":"initialize","params":{
            "clientInfo":{"name":CLIENT_NAME,"version":env!("CARGO_PKG_VERSION")},
            "capabilities":{"experimentalApi":true}
        }}),
    )?;
    say(&mut stdin, json!({"method":"initialized"}))?;
    frame(&frames, 1, start)?;
    let refresh = overall.min(Instant::now() + Duration::from_millis(REFRESH_LIMIT_MS));
    say(
        &mut stdin,
        json!({"id":2,"method":"getAuthStatus","params":{
            "includeToken":true,"refreshToken":true
        }}),
    )?;
    let reply = frame(&frames, 2, refresh)?;
    if reply.get("error").is_some_and(|error| !error.is_null()) {
        return None;
    }
    let result = &reply["result"];
    if result["authToken"]
        .as_str()
        .is_some_and(|token| !token.is_empty())
    {
        return Some(Answer::Token);
    }
    if result["authMethod"]
        .as_str()
        .is_some_and(|method| !method.is_empty())
    {
        return Some(Answer::Refused);
    }
    Some(Answer::Unreadable)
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

pub(crate) fn tag_of(auth: &Path) -> String {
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

/// A login the reading has seen in a home: who it was, and where that home is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SeenHome {
    pub(crate) folder: PathBuf,
    pub(crate) identity: String,
    pub(crate) address: String,
}

const SEEN_HOMES: &str = "codex-homes.json";

/// The homes of this computer the reading has seen a login in, by home tag.
pub(crate) fn seen_homes(data: &Path) -> std::collections::BTreeMap<String, SeenHome> {
    let aac_files::read::Read::Bytes(bytes, _) =
        aac_files::read::private_store(&data.join(SEEN_HOMES), MAX_STATE_BYTES)
    else {
        return std::collections::BTreeMap::new();
    };
    let Ok(raw) = serde_json::from_slice::<Value>(&bytes) else {
        return std::collections::BTreeMap::new();
    };
    if raw["version"] != 1 {
        return std::collections::BTreeMap::new();
    }
    raw["homes"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(tag, home)| {
            let seen = SeenHome {
                folder: PathBuf::from(home["folder"].as_str()?),
                identity: home["identity"].as_str()?.to_owned(),
                address: home["address"].as_str()?.to_lowercase(),
            };
            (!seen.identity.is_empty() && !seen.address.is_empty()).then_some((tag.clone(), seen))
        })
        .collect()
}

/// Writes what the reading sees now, and only when it is not what the file says: a home that is
/// gone from disk drops out, and a write that fails is no reading's failure.
pub(crate) fn remember_seen_homes(data: &Path, homes: &[SeenHome]) -> bool {
    let data = &state_root(data);
    let mut picture: std::collections::BTreeMap<String, SeenHome> = seen_homes(data)
        .into_iter()
        .filter(|(_, seen)| std::fs::metadata(&seen.folder).is_ok_and(|meta| meta.is_dir()))
        .collect();
    let before = picture.clone();
    for seen in homes {
        let tag = tag_of(&seen.folder.join("auth.json"));
        picture.insert(tag, seen.clone());
    }
    if picture == before {
        return false;
    }
    let homes: serde_json::Map<String, Value> = picture
        .iter()
        .map(|(tag, seen)| {
            (
                tag.clone(),
                json!({
                    "folder": seen.folder.to_string_lossy(),
                    "identity": seen.identity,
                    "address": seen.address,
                }),
            )
        })
        .collect();
    let body = json!({"version": 1, "homes": homes});
    aac_files::share::write_atomically(data, SEEN_HOMES, &format!("{body}\n"), 0o600).is_ok()
}

pub(crate) fn the_memory_refused_this_login(
    ccs: &Path,
    folder: &Path,
    expires: i64,
    last_refresh: Option<&str>,
) -> bool {
    let auth = folder.join("auth.json");
    let state = RenewState::read(&ccs.join(format!("codex-renew-{}.json", tag_of(&auth))));
    state.refused(expires, last_refresh)
}

struct Terms<'a> {
    home: &'a Path,
    runtime_dir: Option<&'a Path>,
    state_dir: &'a Path,
    path_env: Option<&'a OsStr>,
    now: i64,
    refused: bool,
    limit: Duration,
}

fn state_root(ccs: &Path) -> PathBuf {
    if !ccs.is_dir() {
        let _ = std::fs::create_dir_all(ccs);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(ccs, std::fs::Permissions::from_mode(0o700));
        }
    }
    ccs.to_path_buf()
}

fn renew(login: &ToolCodexLogin, ccs: &Path, terms: &Terms<'_>, others: &[String]) -> Value {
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
    let mut state = RenewState::read(&terms.state_dir.join(&state_name));
    let Some(before) = AuthFile::snapshot(&auth, &login.folder) else {
        return failed("unreadable");
    };
    if before.account != login.account || !before.email.eq_ignore_ascii_case(&login.email) {
        return failed("identity-changed");
    }
    if before.api_key || !before.has_refresh {
        return answer("not-due", Some(before.expires));
    }
    if terms.refused && state.renewed_for_refusal(&before, terms.now) {
        return failed("renewed-before");
    }
    if state.refused(before.expires, before.last_refresh.as_deref()) {
        return answer("signed-out", Some(before.expires));
    }
    if !due(&before, terms.now, terms.refused) {
        return answer("not-due", Some(before.expires));
    }
    if terms.now < state.next_attempt {
        return failed("waiting");
    }
    if others.contains(&before.refresh_digest) {
        return failed("shared");
    }
    let binary = resolve_codex_binary(terms.home, terms.path_env);
    if !is_executable_file(&binary) {
        state.waited(terms.now);
        state.write(terms.state_dir, &state_name);
        return failed("tool-missing");
    }
    reclaim_orphaned_codex_homes_live_safe(ccs, Some(terms.home), terms.runtime_dir);
    let Some(temp) = Home::create(ccs, terms.home, terms.runtime_dir, &auth) else {
        state.waited(terms.now);
        state.write(terms.state_dir, &state_name);
        return failed("unsafe-profile");
    };
    let overall = Instant::now() + terms.limit;
    let answered = match Server::start(temp.path(), &binary) {
        Some(mut server) => {
            let answered = converse(&mut server, overall);
            server.stop();
            answered
        }
        None => None,
    };
    drop(temp);
    let Some(after) = AuthFile::snapshot(&auth, &login.folder) else {
        state.waited(terms.now);
        state.write(terms.state_dir, &state_name);
        return failed("unreadable");
    };
    let verdict = match answered {
        None => {
            if after.renewed_from(&before) {
                answer("renewed", Some(after.expires))
            } else if after.same_identity(&before) {
                failed("no-answer")
            } else {
                failed("identity-changed")
            }
        }
        Some(Answer::Token) => settle(&before, &after, true),
        Some(Answer::Refused) => {
            let settled = AuthFile::snapshot(&auth, &login.folder).unwrap_or_else(|| after.clone());
            if settled == after {
                settle(&before, &after, false)
            } else {
                settle(&before, &settled, false)
            }
        }
        Some(Answer::Unreadable) => {
            state.waited(terms.now);
            state.write(terms.state_dir, &state_name);
            return failed("unreadable-answer");
        }
    };
    match verdict["outcome"].as_str() {
        Some("renewed") if terms.refused => {
            state.remembered(&after, terms.now);
            state.write(terms.state_dir, &state_name);
        }
        Some("renewed") => {
            state = RenewState::default();
            state.write(terms.state_dir, &state_name);
        }
        Some("signed-out") => {
            state.failures = 0;
            state.next_attempt = 0;
            state.refused_end = Some(before.expires);
            state.refused_login = before.last_refresh.clone();
            state.write(terms.state_dir, &state_name);
        }
        _ => {
            state.waited(terms.now);
            state.write(terms.state_dir, &state_name);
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
    let read = match codex_tool_login(home, &ccs, identity) {
        ToolLogin::Found(login) => login,
        ToolLogin::Absent => return answer("no-login", None),
        ToolLogin::NotListed => return failed("not-listed"),
    };
    if !read.email.eq_ignore_ascii_case(email) {
        return failed("identity-changed");
    }
    remember_seen_homes(
        &ccs,
        &[SeenHome {
            folder: read.folder.clone(),
            identity: read.identity.clone(),
            address: read.email.to_lowercase(),
        }],
    );
    let state_dir = state_root(&ccs);
    let overall = Instant::now() + limit;
    let logins = {
        let mut listed = codex_tool_logins(home, &ccs, identity);
        if listed.is_empty() {
            listed.push(read.clone());
        }
        listed
    };
    let digests: Vec<Option<String>> = logins
        .iter()
        .map(|login| {
            AuthFile::snapshot(&login.folder.join("auth.json"), &login.folder)
                .map(|file| file.refresh_digest)
        })
        .collect();
    let mut rows = Vec::new();
    let mut verdict: Option<Value> = None;
    for (index, login) in logins.iter().enumerate() {
        let left = overall.saturating_duration_since(Instant::now());
        let per = left.min(RENEW_LIMIT);
        if per.is_zero() {
            break;
        }
        let others: Vec<String> = digests
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != index)
            .filter_map(|(_, digest)| digest.clone())
            .collect();
        let answered = renew(
            login,
            &ccs,
            &Terms {
                home,
                runtime_dir,
                state_dir: &state_dir,
                path_env,
                now,
                refused: refused && index == 0,
                limit: per,
            },
            &others,
        );
        let mut row = serde_json::Map::new();
        row.insert(
            "login".to_owned(),
            json!(tag_of(&login.folder.join("auth.json"))),
        );
        for key in ["outcome", "endsAt", "reason"] {
            if let Some(value) = answered.get(key) {
                row.insert(key.to_owned(), value.clone());
            }
        }
        rows.push(Value::Object(row));
        if index == 0 {
            verdict = Some(answered);
        }
    }
    let mut shape = match verdict {
        Some(verdict) => verdict,
        None => failed("deadline"),
    };
    if let Some(fields) = shape.as_object_mut() {
        fields.insert("logins".to_owned(), Value::Array(rows));
    }
    shape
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
