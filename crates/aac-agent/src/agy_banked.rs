//! Reading Antigravity banked quota resets from agy's own local CLI server.
//!
//! One read starts the server in a private staged home built the way `run_staged` builds one,
//! asks `LanguageServerService/RetrieveUserQuotaSummary` with the token that server publishes,
//! and stops the whole process group afterwards. Nothing the server prints is kept: its answer is
//! the only thing that leaves this module, and the account's address the server prints on startup
//! is never read at all.
use crate::agy_usage::{
    DEFAULT_TIMEOUT_MS, StagedAgyHome, default_agy_binary, group_windows, staged_command,
    staged_parent_dir, validate_agy_binary,
};
use aac_core::{Cause, Failure};
use aac_files::antigravity_store::parse_credential;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Map, Value, json};
use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

/// The agent verb that reads the list once.
pub const VERB: &str = "agy-banked";
/// The quota method recorded for rows that came from this read.
pub const METHOD: &str = "agy-banked";
/// The Connect method agy's own server answers with the account's quota summary.
pub const SUMMARY_METHOD: &str = "RetrieveUserQuotaSummary";
/// The most entries one answer may carry.
pub const MAX_RESETS: usize = 32;
const MAX_SERVER_FILE_BYTES: usize = 64 * 1024;
const MAX_ACCESS_TOKEN_BYTES: usize = 16_384;
const SERVER_FILE: &str = "cli-server.json";
const SERVER_DIR: [&str; 3] = [".gemini", "antigravity-cli", "daemon"];
const MAX_COUNT: u64 = 1_000;
const WAIT_POLL: Duration = Duration::from_millis(25);
const LOCK_FILE: &str = "agy-banked.lock";
const START_BUDGET: Duration = Duration::from_secs(15);
const CALL_BUDGET: Duration = Duration::from_secs(10);
/// The longest a read or a claim waits for the one that holds the computer's server slot.
pub const SLOT_WAIT: Duration = Duration::from_secs(8);
const VERB_BUDGET: Duration = Duration::from_secs(30);

/// What one read of the list answered.
#[derive(Clone, Debug, PartialEq)]
pub enum BankedOutcome {
    /// The list, as rows kept for the dashboard, and the clock this read happened on.
    Ok {
        /// The entries, each in the shape the dashboard saves.
        resets: Vec<Value>,
        /// The account's limits in the same answer, as `agy usage` windows.
        windows: Vec<Value>,
        /// When this read happened, epoch milliseconds.
        read_at_ms: i64,
    },
    /// The answer carried no list, or an empty one: there is nothing to show.
    NoList {
        /// When this read happened, epoch milliseconds.
        read_at_ms: i64,
    },
    /// The read did not happen or could not be understood.
    Failed {
        /// The fixed word naming why the read did not happen.
        code: &'static str,
    },
}

fn words(text: &str) -> Option<String> {
    aac_status::reset_inventory::provider_words(text)
}

fn reset_id(value: &Value) -> Option<String> {
    let text = value.as_str()?;
    (1..=256)
        .contains(&text.len())
        .then_some(text)
        .filter(|text| {
            text.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        })
        .map(str::to_owned)
}

fn bucket_ids(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .take(8)
        .filter_map(|id| {
            let text = id.as_str()?;
            ((1..=80).contains(&text.len())
                && text
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
            .then(|| text.to_owned())
        })
        .collect()
}

fn reason(value: &Value) -> Option<String> {
    let text = value.as_str()?.trim();
    if text.is_empty() {
        return None;
    }
    let lowered = text.to_ascii_lowercase();
    if lowered.ends_with("usage_below_threshold") {
        return Some("usage-below-threshold".to_owned());
    }
    if lowered.ends_with("plan_manager_only") {
        return Some("plan-manager-only".to_owned());
    }
    if lowered.ends_with("unspecified") {
        return None;
    }
    words(text)
}

fn millis(value: &Value) -> Option<i64> {
    let text = value.as_str()?;
    chrono::DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|at| at.timestamp_millis())
}

fn one_reset(raw: &Value, read_at_ms: i64) -> Result<Option<Value>, ()> {
    let row = raw.as_object().ok_or(())?;
    let id = row
        .get("resetId")
        .or_else(|| row.get("reset_id"))
        .and_then(reset_id)
        .ok_or(())?;
    let expires_at_ms = match row.get("expireTime").or_else(|| row.get("expire_time")) {
        None | Some(Value::Null) => None,
        Some(word) => Some(millis(word).ok_or(())?),
    };
    if expires_at_ms.is_some_and(|at| at <= read_at_ms) {
        return Ok(None);
    }
    let claimable = row
        .get("claimable")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let remaining = match row
        .get("remainingCount")
        .or_else(|| row.get("remaining_count"))
    {
        None | Some(Value::Null) => 0,
        Some(Value::Number(count)) => count
            .as_u64()
            .filter(|count| *count <= MAX_COUNT)
            .ok_or(())?,
        Some(_) => return Err(()),
    };
    let mut kept = Map::new();
    kept.insert("resetId".into(), Value::String(id));
    kept.insert("remaining".into(), Value::from(remaining));
    kept.insert("claimable".into(), Value::Bool(claimable));
    kept.insert(
        "buckets".into(),
        Value::Array(
            bucket_ids(
                row.get("bucketIds")
                    .or_else(|| row.get("bucket_ids"))
                    .unwrap_or(&Value::Null),
            )
            .into_iter()
            .map(Value::String)
            .collect(),
        ),
    );
    if let Some(label) = row
        .get("displayLabel")
        .or_else(|| row.get("display_label"))
        .and_then(Value::as_str)
        .and_then(words)
    {
        kept.insert("label".into(), Value::String(label));
    }
    if let Some(expires_at_ms) = expires_at_ms {
        kept.insert("expiresAtMs".into(), Value::from(expires_at_ms));
    }
    if !claimable
        && let Some(reason) = row
            .get("ineligibleReason")
            .or_else(|| row.get("ineligible_reason"))
            .and_then(reason)
    {
        kept.insert("reason".into(), Value::String(reason));
    }
    Ok(Some(Value::Object(kept)))
}

/// Whether an answer has the summary's own shape. Google leaves its empty parts out, so an empty
/// summary has one too; an answer that only carries other parts is not a summary without a list.
fn is_summary(body: &Value) -> bool {
    const PARTS: [&str; 4] = ["groups", "description", "bankedResets", "banked_resets"];
    body.as_object()
        .is_some_and(|parts| parts.is_empty() || PARTS.iter().any(|part| parts.contains_key(*part)))
}

/// Read the list out of one quota summary answer. An entry whose expiry has passed is dropped; an
/// entry with a part that cannot be read makes the whole answer `shape`.
pub fn parse_summary(summary: &Value, read_at_ms: i64) -> BankedOutcome {
    let body = summary.get("response").unwrap_or(summary);
    if !is_summary(body) {
        return BankedOutcome::Failed { code: "shape" };
    }
    let raw = body
        .get("bankedResets")
        .or_else(|| body.get("banked_resets"));
    let Some(raw) = raw.filter(|value| !value.is_null()) else {
        return BankedOutcome::NoList { read_at_ms };
    };
    let Some(rows) = raw.as_array() else {
        return BankedOutcome::Failed { code: "shape" };
    };
    if rows.len() > MAX_RESETS {
        return BankedOutcome::Failed { code: "shape" };
    }
    if rows.is_empty() {
        return BankedOutcome::NoList { read_at_ms };
    }
    let mut resets = Vec::with_capacity(rows.len());
    for raw in rows {
        match one_reset(raw, read_at_ms) {
            Ok(Some(reset)) => resets.push(reset),
            Ok(None) => {}
            Err(()) => return BankedOutcome::Failed { code: "shape" },
        }
    }
    if resets.is_empty() {
        return BankedOutcome::NoList { read_at_ms };
    }
    BankedOutcome::Ok {
        resets,
        windows: group_windows(body.get("groups")),
        read_at_ms,
    }
}

/// The computer's one server slot: whoever holds it may run agy's server, everybody else waits.
pub(crate) struct Slot {
    _lease: aac_files::FileLease,
}

/// Take the computer's one server slot, waiting for a read or a claim that holds it until `until`.
/// The wait ends when the holder lets go, so nobody has to look again and again; a slot that comes
/// too late is given back at once.
async fn slot(parent: &Path, until: Instant) -> Result<Slot, BankedOutcome> {
    let lock = parent.join(LOCK_FILE);
    let (sender, taken) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let _ = sender.send(aac_files::lock_file(&lock));
    });
    match tokio::time::timeout_at(until.into(), taken).await {
        Ok(Ok(Ok(lease))) => Ok(Slot { _lease: lease }),
        Ok(_) => Err(BankedOutcome::Failed { code: "lock" }),
        Err(_) => Err(BankedOutcome::Failed { code: "busy" }),
    }
}

/// The slot and a private home with this login in it, for one server. Dropped together, home first.
pub(crate) async fn staged_alone(
    home: &Path,
    runtime_dir: Option<&Path>,
    token_bytes: &[u8],
    deadline: Instant,
) -> Result<(Slot, StagedAgyHome), BankedOutcome> {
    let staging = || BankedOutcome::Failed { code: "staging" };
    let parent = staged_parent_dir(home, runtime_dir).map_err(|()| staging())?;
    let slot = slot(&parent, deadline.min(Instant::now() + SLOT_WAIT)).await?;
    if crate::agy_usage::stop_requested() {
        return Err(BankedOutcome::Failed { code: "stopped" });
    }
    let (home, runtime_dir, token) = (
        home.to_path_buf(),
        runtime_dir.map(Path::to_path_buf),
        token_bytes.to_vec(),
    );
    tokio::task::spawn_blocking(move || {
        StagedAgyHome::create(&home, runtime_dir.as_deref(), &token)
            .map(|staged| (slot, staged))
            .map_err(|()| staging())
    })
    .await
    .map_err(|_| staging())?
}

struct Server {
    child: Child,
}

impl Server {
    fn group(&self) -> Option<i32> {
        i32::try_from(self.child.id()).ok()
    }

    fn stop(&mut self) {
        #[cfg(unix)]
        if let Some(group) = self.group() {
            let _ = nix::sys::signal::killpg(
                nix::unistd::Pid::from_raw(group),
                nix::sys::signal::Signal::SIGKILL,
            );
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The server file a staged home holds, read through the bounded owner and never past its cap.
fn server_file_bytes(path: &Path) -> Option<Vec<u8>> {
    let aac_files::read::Read::Bytes(bytes, _) = aac_files::read::read(
        path,
        &aac_files::read::ReadPolicy::capped(MAX_SERVER_FILE_BYTES as u64),
    ) else {
        return None;
    };
    if bytes.is_empty() {
        return None;
    }
    Some(bytes)
}

/// One place a server publishes its loopback port and its CSRF token.
struct Published {
    port: u16,
    csrf: String,
}

fn published(path: &Path) -> Option<Published> {
    let bytes = server_file_bytes(path)?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    let port = u16::try_from(value.get("port")?.as_u64()?).ok()?;
    let csrf = value.get("csrfToken")?.as_str()?.to_owned();
    if port == 0 || !(16..=128).contains(&csrf.len()) {
        return None;
    }
    (!csrf.chars().any(|c| c.is_control())).then_some(Published { port, csrf })
}

/// The one place agy's own server publishes its port and its CSRF token inside a staged home.
fn published_path(home: &Path) -> PathBuf {
    let mut path = home.to_path_buf();
    for part in SERVER_DIR {
        path.push(part);
    }
    path.push(SERVER_FILE);
    path
}

/// The program id the server file names, when it names one.
fn pid_at(path: &Path) -> Option<u32> {
    let bytes = server_file_bytes(path)?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    value
        .get("pid")?
        .as_u64()
        .and_then(|pid| u32::try_from(pid).ok())
        .filter(|pid| *pid > 1)
}

/// End the server a staged home was left with, before that home goes: its file is the only place
/// that names it. Only a program whose own environment or command line names a home below `parent`
/// is touched: every staged read of ours lives there.
pub(crate) fn end_left_server(home: &Path, parent: &Path) {
    let Some(pid) = pid_at(&published_path(home)) else {
        return;
    };
    if !aac_files::process::names_path_below(pid, parent) {
        return;
    }
    end_group(pid);
    let deadline = Instant::now() + Duration::from_secs(2);
    while aac_files::process::group_members(pid).is_some_and(|members| !members.is_empty())
        && Instant::now() < deadline
    {
        std::thread::sleep(WAIT_POLL);
    }
}

#[cfg(unix)]
fn end_group(pid: u32) {
    crate::signin_session::process::signal_group(pid, nix::sys::signal::Signal::SIGKILL);
}

#[cfg(not(unix))]
fn end_group(_pid: u32) {}

/// Wait for the server to say on its own output that it runs, then read the file at its one known
/// path. Nothing of what it prints is kept, and an output that closes at once means it died.
fn wait_published(
    home: &Path,
    stdout: Option<std::process::ChildStdout>,
    deadline: Instant,
) -> Option<Published> {
    let mut out = stdout?;
    let (sender, started) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buffer = [0u8; 1024];
        let mut first = true;
        loop {
            match out.read(&mut buffer) {
                Ok(0) => return,
                Ok(_) if first => {
                    first = false;
                    if sender.send(()).is_err() {
                        return;
                    }
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return,
            }
        }
    });
    let left = deadline.saturating_duration_since(Instant::now());
    started.recv_timeout(left).ok()?;
    let file = published_path(home);
    loop {
        if let Some(found) = published(&file) {
            return Some(found);
        }
        if crate::agy_usage::stop_requested() || Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(WAIT_POLL);
    }
}

fn spawn_server(staged: &StagedAgyHome, binary: &Path) -> Option<Server> {
    let mut cmd: Command = staged_command(staged, binary);
    cmd.args(["server", "run"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        cmd.process_group(0);
    }
    cmd.spawn().ok().map(|child| Server { child })
}

fn url(port: u16, method: &str) -> String {
    format!("http://127.0.0.1:{port}/exa.language_server_pb.LanguageServerService/{method}")
}

/// What a call that brought no answer says about the request: never handed over, or handed over and
/// then unknown.
pub(crate) enum CallFailure {
    /// The server never took the request.
    NotHandedOver(&'static str),
    /// The request was handed over and its answer never came or cannot be read.
    Unanswered(&'static str),
}

impl CallFailure {
    fn code(&self) -> &'static str {
        match self {
            Self::NotHandedOver(code) | Self::Unanswered(code) => code,
        }
    }
}

async fn send(
    port: u16,
    csrf: &str,
    method: &str,
    body: &Value,
    budget: Duration,
) -> Result<(u16, Vec<u8>), CallFailure> {
    let client = reqwest::Client::builder()
        .timeout(budget)
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .no_proxy()
        .build()
        .map_err(|_| CallFailure::NotHandedOver("client"))?;
    let mut answer = client
        .post(url(port, method))
        .header("Content-Type", "application/json")
        .header("Connect-Protocol-Version", "1")
        .header("x-codeium-csrf-token", csrf)
        .body(body.to_string())
        .send()
        .await
        .map_err(|error| {
            if error.is_connect() {
                CallFailure::NotHandedOver("call")
            } else if error.is_timeout() {
                CallFailure::Unanswered("timeout")
            } else {
                CallFailure::Unanswered("call")
            }
        })?;
    let status = answer.status().as_u16();
    let mut body = Vec::new();
    while let Some(chunk) = answer
        .chunk()
        .await
        .map_err(|_| CallFailure::Unanswered("call"))?
    {
        if body.len() + chunk.len() > crate::agy_usage::OUTPUT_LIMIT {
            return Err(CallFailure::Unanswered("oversized"));
        }
        body.extend_from_slice(&chunk);
    }
    Ok((status, body))
}

/// One live server: its port and token, its own deadline, and one stop that ends its group.
pub(crate) struct Live {
    server: Server,
    port: u16,
    csrf: String,
    deadline: Instant,
}

impl Live {
    pub(crate) fn stop(mut self) {
        self.server.stop();
    }

    /// One call. A server with no time left is not called at all.
    pub(crate) async fn call(
        &self,
        method: &str,
        body: &Value,
        budget: Duration,
    ) -> Result<(u16, Vec<u8>), CallFailure> {
        let left = self
            .deadline
            .saturating_duration_since(Instant::now())
            .min(budget);
        if left.is_zero() {
            return Err(CallFailure::NotHandedOver("timeout"));
        }
        send(self.port, &self.csrf, method, body, left).await
    }

    pub(crate) async fn summary(&self) -> Result<Value, BankedOutcome> {
        let (status, body) = self
            .call(SUMMARY_METHOD, &json!({}), CALL_BUDGET)
            .await
            .map_err(|failure| BankedOutcome::Failed {
                code: failure.code(),
            })?;
        if !(200..300).contains(&status) {
            return Err(BankedOutcome::Failed { code: "status" });
        }
        serde_json::from_slice(&body).map_err(|_| BankedOutcome::Failed { code: "shape" })
    }
}

/// Start one server in a staged home and wait until it says on its own output that it runs.
pub(crate) async fn live(
    binary: &Path,
    staged: &StagedAgyHome,
    deadline: Instant,
) -> Result<Live, BankedOutcome> {
    let Some(mut server) = spawn_server(staged, binary) else {
        return Err(BankedOutcome::Failed { code: "spawn" });
    };
    let start_deadline = (Instant::now() + START_BUDGET).min(deadline);
    let stdout = server.child.stdout.take();
    let staged_home = staged.path().to_path_buf();
    let waiting =
        tokio::task::spawn_blocking(move || wait_published(&staged_home, stdout, start_deadline));
    let found = waiting.await.ok().flatten();
    let Some(found) = found.filter(|_| !crate::agy_usage::stop_requested()) else {
        server.stop();
        return Err(BankedOutcome::Failed { code: "start" });
    };
    Ok(Live {
        server,
        port: found.port,
        csrf: found.csrf,
        deadline,
    })
}

/// One read of the account's banked resets: one server, one call, one stop.
pub async fn read_once(
    binary: &Path,
    home: &Path,
    runtime_dir: Option<&Path>,
    token_bytes: &[u8],
    read_at_ms: i64,
) -> BankedOutcome {
    read_once_within(
        binary,
        home,
        runtime_dir,
        token_bytes,
        read_at_ms,
        VERB_BUDGET,
    )
    .await
}

/// One read with an explicit budget, so a caller's deadline bounds the whole server lifetime.
pub async fn read_once_within(
    binary: &Path,
    home: &Path,
    runtime_dir: Option<&Path>,
    token_bytes: &[u8],
    read_at_ms: i64,
    budget: Duration,
) -> BankedOutcome {
    if !validate_agy_binary(binary) {
        return BankedOutcome::Failed {
            code: "unsafe-binary",
        };
    }
    let deadline = Instant::now() + budget;
    let (_slot, staged) = match staged_alone(home, runtime_dir, token_bytes, deadline).await {
        Ok(taken) => taken,
        Err(failed) => return failed,
    };
    let server = match live(binary, &staged, deadline).await {
        Ok(server) => server,
        Err(failed) => return failed,
    };
    let read = server.summary().await;
    server.stop();
    match read {
        Ok(summary) => parse_summary(&summary, read_at_ms),
        Err(failed) => failed,
    }
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn reply(outcome: BankedOutcome) -> Value {
    match outcome {
        BankedOutcome::Ok {
            resets,
            windows,
            read_at_ms,
        } => json!({
            "status": "ok",
            "windows": windows,
            "quotaMethod": METHOD,
            "readAtMs": read_at_ms,
            "resets": resets,
        }),
        BankedOutcome::NoList { read_at_ms } => json!({
            "status": "no_list",
            "quotaMethod": METHOD,
            "readAtMs": read_at_ms,
            "resets": [],
        }),
        BankedOutcome::Failed { code } => json!({
            "status": "unavailable",
            "reason": code,
            "resets": [],
        }),
    }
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

/// What a banked request names: whose login, and which program on which computer's home.
pub struct Asked {
    /// The `agy` program that runs the server.
    pub binary: PathBuf,
    /// The home the private staged homes belong to.
    pub home: PathBuf,
    /// The computer's private runtime directory, when it has one.
    pub runtime_dir: Option<PathBuf>,
    /// The saved login, as agy keeps it.
    pub token: Vec<u8>,
}

/// Read a banked request that may carry `own` fields besides the common ones. The inner error is
/// the fixed word for a computer that cannot serve it.
pub(crate) fn asked(args: &Value, own: &[&str]) -> Result<Result<Asked, &'static str>, Failure> {
    let refused = |reason: &'static str| Failure::new(Cause::Refused, reason);
    let Some(obj) = args.as_object() else {
        return Err(refused("invalid banked args"));
    };
    if obj.keys().any(|key| {
        !matches!(
            key.as_str(),
            "profileId" | "credentialBase64" | "home" | "agyBinary"
        ) && !own.contains(&key.as_str())
    }) {
        return Err(refused("unexpected banked field"));
    }
    let Some(encoded) = obj.get("credentialBase64").and_then(Value::as_str) else {
        return Err(refused("missing credential"));
    };
    if encoded.is_empty() || encoded.len() > 24_000 {
        return Err(refused("invalid credential size"));
    }
    let Ok(token) = STANDARD.decode(encoded) else {
        return Err(refused("invalid credential encoding"));
    };
    if token.is_empty() || token.len() > MAX_ACCESS_TOKEN_BYTES || parse_credential(&token).is_err()
    {
        return Err(refused("invalid credential"));
    }
    let Some(home) = verb_home(obj) else {
        return Ok(Err("home"));
    };
    let binary = match obj.get("agyBinary") {
        Some(value) => value
            .as_str()
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or_else(|| refused("invalid agy binary path"))?,
        None => match default_agy_binary(&home) {
            Some(path) => path,
            None => return Ok(Err("no-agy")),
        },
    };
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute());
    Ok(Ok(Asked {
        binary,
        home,
        runtime_dir,
        token,
    }))
}

/// Run one `agy-banked` agent verb request inside the request's own deadline.
pub async fn run_verb(args: &Value, deadline_ms: u64) -> Result<Value, Failure> {
    let asked = match asked(args, &[])? {
        Ok(asked) => asked,
        Err(code) => return Ok(reply(BankedOutcome::Failed { code })),
    };
    let outcome = read_once_within(
        &asked.binary,
        &asked.home,
        asked.runtime_dir.as_deref(),
        &asked.token,
        now_ms(),
        Duration::from_millis(deadline_ms.clamp(1_000, DEFAULT_TIMEOUT_MS)),
    )
    .await;
    Ok(reply(outcome))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(rows: Value) -> Value {
        json!({"response": {"groups": [], "bankedResets": rows}})
    }

    fn one() -> Value {
        json!({"resetId": "reset-one", "displayLabel": "Weekly reset", "remainingCount": 2,
               "claimable": true, "expireTime": "2027-01-05T00:00:00Z", "bucketIds": ["weekly"]})
    }

    #[test]
    fn a_summary_with_a_list_becomes_rows_with_their_own_time() {
        let read = 1_798_900_000_000;
        let BankedOutcome::Ok {
            resets, read_at_ms, ..
        } = parse_summary(&summary(json!([one()])), read)
        else {
            panic!("a list was not kept");
        };
        assert_eq!(read_at_ms, read);
        assert_eq!(resets.len(), 1);
        assert_eq!(resets[0]["resetId"], "reset-one");
        assert_eq!(resets[0]["remaining"], 2);
        assert_eq!(resets[0]["claimable"], true);
        assert_eq!(resets[0]["buckets"], json!(["weekly"]));
        assert_eq!(resets[0]["label"], "Weekly reset");
        assert_eq!(resets[0]["expiresAtMs"], 1_799_107_200_000i64);
        assert_eq!(resets[0].get("reason"), None);
    }

    #[test]
    fn an_answer_without_a_key_is_no_list_not_zero() {
        for body in [
            json!({"response": {"groups": []}}),
            json!({"response": {"bankedResets": null}}),
            json!({"response": {"bankedResets": []}}),
            json!({"groups": []}),
            json!({"response": {}}),
        ] {
            assert_eq!(
                parse_summary(&body, 5),
                BankedOutcome::NoList { read_at_ms: 5 },
                "{body}"
            );
        }
    }

    const RECORDED: &str = r#"{"response":{"groups":[{"displayName":"Weekly","description":"Invented weekly group","buckets":[{"bucketId":"weekly","displayName":"Weekly","window":"168h0m0s","remainingFraction":0.25,"resetTime":"2027-01-02T00:00:00Z"}]},{"displayName":"Daily","description":"Invented daily group","buckets":[{"bucketId":"daily","displayName":"Daily","window":"24h0m0s","remainingFraction":0.5,"resetTime":"2026-12-27T00:00:00Z"}]}],"description":"Invented quota summary","bankedResets":[{"resetId":"reset-invented-one","displayLabel":"Invented weekly reset","expireTime":"2027-01-05T00:00:00Z","claimable":true,"remainingCount":2,"bucketIds":["weekly"]},{"resetId":"reset-invented-two","displayLabel":"Invented daily reset","expireTime":"2027-01-02T12:00:00Z","ineligibleReason":"QUOTA_SUMMARY_BANKED_RESET_INELIGIBLE_REASON_USAGE_BELOW_THRESHOLD","remainingCount":1,"bucketIds":["daily"]}]}}"#;

    #[test]
    fn the_recorded_answer_gives_its_two_resets_and_its_two_limits() {
        let recorded = serde_json::from_str(RECORDED).expect("recorded");
        let BankedOutcome::Ok {
            resets, windows, ..
        } = parse_summary(&recorded, 1_798_300_000_000)
        else {
            panic!("the recorded answer was not read");
        };
        let ids: Vec<_> = resets.iter().map(|reset| &reset["resetId"]).collect();
        assert_eq!(ids, ["reset-invented-one", "reset-invented-two"]);
        assert_eq!(resets[1]["reason"], "usage-below-threshold");
        let used: Vec<_> = windows
            .iter()
            .map(|window| (window["key"].as_str(), window["usedPercent"].as_f64()))
            .collect();
        assert_eq!(
            used,
            [(Some("weekly"), Some(75.0)), (Some("daily"), Some(50.0))]
        );
    }

    #[test]
    fn the_shape_of_a_claims_answer_is_unreadable_as_a_list() {
        let recorded: Value = serde_json::from_str(RECORDED).expect("recorded");
        let claims = json!({"response": {"quotaSummary": recorded["response"]}});
        assert_eq!(
            parse_summary(&claims, 5),
            BankedOutcome::Failed { code: "shape" }
        );
    }

    #[test]
    fn a_list_that_is_not_a_list_is_a_shape_failure() {
        assert_eq!(
            parse_summary(&json!({"response": {"bankedResets": "two"}}), 5),
            BankedOutcome::Failed { code: "shape" }
        );
        assert_eq!(
            parse_summary(&summary(json!([{"displayLabel": "no id"}])), 5),
            BankedOutcome::Failed { code: "shape" }
        );
    }

    #[test]
    fn more_entries_than_a_list_can_hold_is_unreadable_not_empty() {
        let many: Vec<Value> = (0..=MAX_RESETS)
            .map(|n| json!({"resetId": format!("r{n}"), "remainingCount": 1, "claimable": true}))
            .collect();
        assert_eq!(
            parse_summary(&summary(Value::Array(many)), 5),
            BankedOutcome::Failed { code: "shape" },
            "a list longer than this read can carry is unreadable, never an empty answer"
        );
    }

    #[test]
    fn a_count_above_a_thousand_or_below_zero_makes_the_answer_unreadable() {
        for count in [json!(1_001), json!(-1), json!(1.5), json!("two")] {
            let rows = json!([{"resetId": "a", "remainingCount": count, "claimable": true}]);
            assert_eq!(
                parse_summary(&summary(rows), 5),
                BankedOutcome::Failed { code: "shape" },
                "a count of {count} became a number instead of an unreadable answer"
            );
        }
        let rows = json!([{"resetId": "a", "remainingCount": 1_000, "claimable": true}]);
        assert!(
            matches!(parse_summary(&summary(rows), 5), BankedOutcome::Ok { .. }),
            "a thousand resets is a count this read can carry"
        );
    }

    #[test]
    fn an_expiry_that_cannot_be_read_makes_the_answer_unreadable() {
        for expiry in [json!("soon"), json!(""), json!(1_799_107_200)] {
            let rows = json!([{"resetId": "a", "remainingCount": 1, "expireTime": expiry}]);
            assert_eq!(
                parse_summary(&summary(rows), 5),
                BankedOutcome::Failed { code: "shape" },
                "an expiry of {expiry} became a reset without an end"
            );
        }
        let rows = json!([{"resetId": "a", "remainingCount": 1}]);
        assert!(matches!(
            parse_summary(&summary(rows), 5),
            BankedOutcome::Ok { .. }
        ));
    }

    #[test]
    fn a_reset_without_a_count_or_a_claimable_word_is_zero_and_not_claimable() {
        let rows = json!([{"resetId": "a"}]);
        let BankedOutcome::Ok { resets, .. } = parse_summary(&summary(rows), 5) else {
            panic!("a reset Google left its zero values out of was dropped");
        };
        assert_eq!(resets[0]["remaining"], 0);
        assert_eq!(resets[0]["claimable"], false);
    }

    #[test]
    fn an_expired_entry_is_not_shown_and_the_rest_still_is() {
        let read = 1_798_900_000_000i64;
        let rows = json!([
            {"resetId": "reset-old", "remainingCount": 2, "claimable": true,
             "expireTime": "2027-01-01T00:00:00Z"},
            {"resetId": "reset-two", "remainingCount": 1, "claimable": true}
        ]);
        let BankedOutcome::Ok { resets, .. } = parse_summary(&summary(rows), read) else {
            panic!("the unexpired entry was dropped");
        };
        assert_eq!(resets.len(), 1);
        assert_eq!(resets[0]["resetId"], "reset-two");
    }

    #[test]
    fn a_reason_becomes_a_fixed_word_and_unspecified_disappears() {
        let rows = json!([
            {"resetId": "a", "claimable": false, "remainingCount": 1,
             "ineligibleReason": "QUOTA_SUMMARY_BANKED_RESET_INELIGIBLE_REASON_USAGE_BELOW_THRESHOLD"},
            {"resetId": "b", "claimable": false, "remainingCount": 1,
             "ineligibleReason": "QUOTA_SUMMARY_BANKED_RESET_INELIGIBLE_REASON_PLAN_MANAGER_ONLY"},
            {"resetId": "c", "claimable": false, "remainingCount": 1,
             "ineligibleReason": "QUOTA_SUMMARY_BANKED_RESET_INELIGIBLE_REASON_UNSPECIFIED"},
            {"resetId": "d", "claimable": false, "remainingCount": 1,
             "ineligibleReason": "SOMETHING NEW"}
        ]);
        let BankedOutcome::Ok { resets, .. } = parse_summary(&summary(rows), 5) else {
            panic!("the list was dropped");
        };
        assert_eq!(resets[0]["reason"], "usage-below-threshold");
        assert_eq!(resets[1]["reason"], "plan-manager-only");
        assert_eq!(resets[2].get("reason"), None);
        assert_eq!(resets[3]["reason"], "SOMETHING NEW");
    }

    #[test]
    fn two_entries_on_one_bucket_both_stay() {
        let rows = json!([
            {"resetId": "a", "claimable": true, "remainingCount": 1, "bucketIds": ["weekly"]},
            {"resetId": "b", "claimable": true, "remainingCount": 3, "bucketIds": ["weekly"]}
        ]);
        let BankedOutcome::Ok { resets, .. } = parse_summary(&summary(rows), 5) else {
            panic!("both entries were kept");
        };
        assert_eq!(resets.len(), 2);
        assert_eq!(resets[1]["buckets"], json!(["weekly"]));
    }

    #[test]
    fn a_label_and_ids_are_sanitised_and_bounded() {
        let rows = json!([{
            "resetId": "reset_ok-1",
            "displayLabel": "Weekly\u{7f}reset\nnow",
            "remainingCount": 1,
            "claimable": true,
            "bucketIds": ["week ly", "daily", "../../etc", "ok_id"]
        }]);
        let BankedOutcome::Ok { resets, .. } = parse_summary(&summary(rows), 5) else {
            panic!("kept");
        };
        assert_eq!(resets[0]["label"], "Weeklyresetnow");
        assert_eq!(resets[0]["buckets"], json!(["daily", "ok_id"]));
    }

    #[test]
    fn the_verb_answer_keeps_no_address_and_no_server_words() {
        let answer = reply(BankedOutcome::Ok {
            resets: vec![one()],
            windows: Vec::new(),
            read_at_ms: 7,
        });
        let text = answer.to_string();
        assert!(!text.contains('@'), "an address reached the answer: {text}");
        assert!(!text.to_ascii_lowercase().contains("authenticated"));
        assert_eq!(answer["quotaMethod"], METHOD);
    }
}
