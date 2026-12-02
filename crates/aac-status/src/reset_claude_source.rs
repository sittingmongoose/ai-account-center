//! Private credential-host capture and read. Capture/ticket commit precedes provider I/O.
use crate::reset::{Identity, Result, Snapshot, Store};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};
const MAX_BYTES: u64 = 2 * 1024 * 1024;
// Real pinned SSH argv reaches 50 arguments; reserve 14 slots.
const MAX_HELPER_ARGS: usize = 64;

/// Constructed only from the package's existing verified helper transport, never browser input.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HelperCommand {
    pub executable: String,
    pub args: Vec<String>,
    pub payload: Value,
}
struct OwnedChild(Child);
impl Drop for OwnedChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
/// One bounded helper run: `request` replaces the payload's request, stdout must be one JSON
/// value from a zero exit inside `timeout`. The private service's Claude claim (lane K, G11)
/// uses the same runner as the capture and read phases.
pub fn run(command: &HelperCommand, request: Value, timeout: Duration) -> Result<Value> {
    helper(command, request, timeout, false)
}

/// Bounded helper run for a hash-pinned remote launcher (`|| exit 87; exec "$f" ...`): returns
/// `Err("agent-hash-refused")` ONLY when the launcher exits 87 with empty stdout (proving the
/// pinned agent never exec'd), keeping every other failure/disconnect/timeout opaque.
pub fn run_pinned(command: &HelperCommand, request: Value, timeout: Duration) -> Result<Value> {
    helper(command, request, timeout, true)
}

fn helper(command: &HelperCommand, request: Value, timeout: Duration, detect_hash_refusal: bool) -> Result<Value> {
    if command.executable.is_empty() || command.executable.len() > 4096 || command.args.len() > MAX_HELPER_ARGS {
        return Err("credential-host-unavailable");
    }
    let mut payload = command.payload.clone();
    payload["request"] = request;
    let input = serde_json::to_vec(&payload).map_err(|_| "shape")?;
    if input.len() as u64 > MAX_BYTES {
        return Err("credential-host-unavailable");
    }
    let deadline = Instant::now() + timeout;
    let mut process = Command::new(&command.executable);
    if Path::new(&command.executable)
        .file_name()
        .is_some_and(|name| name == "ssh" || name == "ssh.exe")
    {
        process.env_clear();
        for (name, value) in std::env::vars_os() {
            let key = name.to_string_lossy();
            let key = if cfg!(windows) {
                key.to_ascii_uppercase()
            } else {
                key.into_owned()
            };
            if ["PATH", "HOME", "USER", "LOGNAME", "LANG", "SSH_AUTH_SOCK"].contains(&key.as_str())
                || (cfg!(windows) && ["SYSTEMROOT", "USERPROFILE", "WINDIR"].contains(&key.as_str()))
            {
                process.env(name, value);
            }
        }
    }
    let mut child = OwnedChild(
        process
            .args(&command.args)
            .env("PYTHONIOENCODING", "utf-8")
            .env("PYTHONUTF8", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "credential-host-unavailable")?,
    );
    let mut stdin = child.0.stdin.take().ok_or("credential-host-unavailable")?;
    // A host that never consumes stdin cannot hold the capture transaction indefinitely.
    std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let stdout = child.0.stdout.take().ok_or("credential-host-unavailable")?;
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut bytes = vec![];
        let result = stdout.take(MAX_BYTES + 1).read_to_end(&mut bytes);
        let _ = tx.send(result.map(|_| bytes));
    });
    let bytes = rx
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|_| "credential-host-unavailable")?
        .map_err(|_| "credential-host-unavailable")?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("credential-host-unavailable");
    }
    loop {
        if let Some(status) = child.0.try_wait().map_err(|_| "credential-host-unavailable")? {
            if !status.success() {
                if detect_hash_refusal && status.code() == Some(87) && bytes.is_empty() {
                    return Err("agent-hash-refused");
                }
                return Err("credential-host-unavailable");
            }
            break;
        }
        if Instant::now() >= deadline {
            return Err("credential-host-unavailable");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    serde_json::from_slice(&bytes).map_err(|_| "credential-host-unavailable")
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Capture {
    account: String,
    organization: String,
    saved_login_binding: String,
    observed_at_ms: i64,
}

fn login_reason(raw: &Value) -> Option<&'static str> {
    if raw["unavailable"] != true {
        return None;
    }
    match raw["reason"].as_str()? {
        "identity-unconfirmed" => Some("identity-unconfirmed"),
        "no-matching-code-login" => Some("no-matching-code-login"),
        "ambiguous-code-login" => Some("ambiguous-code-login"),
        "signed-out" => Some("signed-out"),
        _ => None,
    }
}

/// The account and organization proven by a successful capture phase.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapturedIdentity {
    pub account: String,
    pub organization: String,
}

/// Failure from a Claude source read, carrying the identity captured in this read when
/// capture succeeded before the pinned read failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadFailure {
    pub code: &'static str,
    pub captured: Option<CapturedIdentity>,
}

pub fn read(db_path: &Path, account: &str, command: &HelperCommand) -> Result<Value> {
    read_target(db_path, account, command, false, None).map_err(|err| err.code)
}

pub fn read_target(
    db_path: &Path,
    account: &str,
    command: &HelperCommand,
    fallback: bool,
    expected: Option<&CapturedIdentity>,
) -> std::result::Result<Value, ReadFailure> {
    let before_capture = |code: &'static str| ReadFailure { code, captured: None };
    let request = command.payload["request"].clone();
    if !request.is_object() {
        return Err(before_capture("shape"));
    }
    let mut store = Store::open(db_path).map_err(before_capture)?;
    let capture_fn = || {
        let mut capture_request = request.clone();
        capture_request["action"] = json!("capture");
        capture_request
            .as_object_mut()
            .ok_or("shape")?
            .remove("expectedSavedBinding");
        capture_request
            .as_object_mut()
            .ok_or("shape")?
            .remove("expectedSavedOrganization");
        let raw = helper(command, capture_request, Duration::from_secs(4), false)?;
        if let Some(reason) = login_reason(&raw) {
            return Err(reason);
        }
        let captured: Capture = serde_json::from_value(raw).map_err(|_| "credential-host-unavailable")?;
        if captured.account.is_empty()
            || captured.account.len() > 256
            || captured.organization.is_empty()
            || captured.organization.len() > 256
            || captured.saved_login_binding.len() != 64
            || !captured.saved_login_binding.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err("identity-unconfirmed");
        }
        let identity = Identity {
            provider: "claude".into(),
            account: captured.account.clone(),
            organization: captured.organization.clone(),
            profile: request["profile"].as_str().ok_or("shape")?.into(),
            host: request["host"].as_str().ok_or("shape")?.into(),
        };
        Ok((captured, identity))
    };
    let (capture, ticket) = if fallback {
        let expected_pair = expected.map(|id| (id.account.as_str(), id.organization.as_str()));
        store.capture_fallback_identity_read(account, expected_pair, capture_fn)
    } else {
        store.capture_identity_read(account, capture_fn)
    }
    .map_err(before_capture)?;
    let after_capture = |code: &'static str| ReadFailure {
        code,
        captured: Some(CapturedIdentity {
            account: capture.account.clone(),
            organization: capture.organization.clone(),
        }),
    };
    // The helper pins its second process to the captured login before any OAuth request,
    // then rechecks it after usage and immediately before returning its snapshot.
    let mut read_request = request.clone();
    read_request["action"] = json!("read");
    read_request["expectedSavedBinding"] = json!(capture.saved_login_binding);
    read_request["expectedSavedOrganization"] = json!(capture.organization);
    let mut raw = helper(command, read_request, Duration::from_secs(12), false).map_err(after_capture)?;
    if let Some(reason) = login_reason(&raw) {
        return Err(after_capture(reason));
    }
    if raw["unavailable"] == true && raw["reason"].as_str() == Some("rate-limited") {
        return Err(after_capture("rate-limited"));
    }
    // After capture succeeds on this host, a plain unavailable envelope on the pinned
    // read can come from a rotated or changed saved login binding (`{"unavailable":true}`).
    // Fail closed as `stale-inventory` so the reader never falls over to another computer
    // and shows another organization's grants.
    if raw["unavailable"] == true {
        return Err(after_capture("stale-inventory"));
    }
    if raw["savedLoginBinding"] != capture.saved_login_binding
        || raw["identity"]["account"] != capture.account
        || raw["identity"]["organization"] != capture.organization
        || raw["identity"]["provider"] != "claude"
        || raw["identity"]["profile"] != request["profile"]
        || raw["identity"]["host"] != request["host"]
    {
        return Err(after_capture("stale-inventory"));
    }
    raw.as_object_mut()
        .ok_or_else(|| after_capture("shape"))?
        .remove("savedLoginBinding");
    let mut snapshot: Snapshot =
        serde_json::from_value(crate::reset_inventory::normalize_claude(&raw.to_string()).map_err(after_capture)?)
            .map_err(|_| after_capture("shape"))?;
    snapshot.read_ticket = Some(ticket);
    snapshot.observed_at_ms = capture.observed_at_ms;
    Ok(json!(snapshot))
}

pub fn dispatch(args: &str) -> Result<Value> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Input {
        db_path: String,
        route_account: String,
        command: HelperCommand,
    }
    let input: Input = serde_json::from_str(args).map_err(|_| "shape")?;
    read(Path::new(&input.db_path), &input.route_account, &input.command)
}
