//! The interactive `signin-session` verb (M4c): one agent process runs one sign-in CLI
//! session, emits every job state change as a progress event, takes the authorization code
//! on `{"input":...}` controls and stops on `{"cancel":true}`. One-shot actions read and
//! settle the journal, so a second call can verify a cancel and a TypeScript restart can
//! still read the journaled job states.
//!
//! The install commit stays with the TypeScript front door until M5: on CLI exit 0 the
//! session reports `verifying` with `installPending`, the front door runs the unchanged
//! `complete` under its identity guards and registry lock, then settles the journal.

use crate::signin_session::jobs::{self, ErrorCode, Kind, SessionEvent, Spec, State, valid_job_id};
use crate::signin_session::journal::{Begun, Entry, Journal};
use crate::signin_session::process::{self, Command};
use aac_core::{Cause, Failure, UtcMs};
use aac_files::profile_writes::ProcessMark;
use aac_files::profile_writes::Whereabouts;
use aac_protocol::{Control, Event, PROTOCOL_VERSION, Request};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufRead, AsyncWrite, AsyncWriteExt};

/// The longest sign-in window: the CLI's own 15 minutes (`ANTIGRAVITY_SIGNIN_TIMEOUT_MS`).
pub const MAX_SESSION_TIMEOUT_MS: u64 = 900_000;

/// One parsed verb action.
pub enum Action {
    /// Run one interactive session.
    Start {
        /// The flow metadata and prepared command.
        spec: Box<Spec>,
        /// The CCS root whose journal holds the job.
        ccs: PathBuf,
        /// The front door's reserved id, when it mirrors the job synchronously.
        job_id: Option<String>,
        /// The front-door process that will install the login (its pid).
        front_door_pid: Option<u32>,
    },
    /// Read one journaled job.
    Get {
        /// The job id.
        job_id: String,
        /// The CCS root.
        ccs: PathBuf,
    },
    /// List the running jobs.
    List {
        /// The CCS root.
        ccs: PathBuf,
    },
    /// Cancel a running job from a second call and kill its CLI.
    Cancel {
        /// The job id.
        job_id: String,
        /// The CCS root.
        ccs: PathBuf,
    },
    /// Record the front door's install outcome.
    Settle {
        /// The job id.
        job_id: String,
        /// The CCS root.
        ccs: PathBuf,
        /// The terminal state.
        state: State,
        /// The installed identity, on success.
        result: Option<Value>,
        /// The classified error, on failure.
        error: Option<ErrorCode>,
    },
}

fn refused(reason: &'static str) -> Failure {
    Failure::new(Cause::Refused, reason)
}

fn ascii_text(value: &Value, max: usize) -> Option<String> {
    let text = value.as_str()?;
    if text.is_empty() || text.len() > max {
        return None;
    }
    if !text.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
        return None;
    }
    Some(text.to_string())
}

fn word(value: &Value, allowed: &[&str]) -> Option<String> {
    let text = ascii_text(value, 80)?;
    allowed.contains(&text.as_str()).then_some(text)
}

fn sign_in_provider(value: &Value) -> Option<String> {
    let text = ascii_text(value, 80)?;
    aac_providers::sign_in_session_providers()
        .any(|row| row.id.as_str() == text)
        .then_some(text)
}

fn optional_id(value: &Value) -> Result<Option<String>, Failure> {
    if value.is_null() {
        return Ok(None);
    }
    let text = ascii_text(value, 128).ok_or_else(|| refused("invalid sign-in identity"))?;
    if !text
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
    {
        return Err(refused("invalid sign-in identity"));
    }
    Ok(Some(text))
}

fn ccs_root(args: &Value) -> Result<PathBuf, Failure> {
    let text = ascii_text(&args["ccs"], 1024).ok_or_else(|| refused("invalid sign-in root"))?;
    let path = PathBuf::from(&text);
    if !path.is_absolute() {
        return Err(refused("invalid sign-in root"));
    }
    Ok(path)
}

fn parse_command(value: &Value) -> Result<Command, Failure> {
    let object = value
        .as_object()
        .ok_or_else(|| refused("invalid sign-in command"))?;
    if object
        .keys()
        .any(|key| !["file", "args", "env", "pty"].contains(&key.as_str()))
    {
        return Err(refused("invalid sign-in command"));
    }
    let file = ascii_text(&value["file"], 1024).ok_or_else(|| refused("invalid sign-in tool"))?;
    if !PathBuf::from(&file).is_absolute() {
        return Err(refused("invalid sign-in tool"));
    }
    let args = value["args"]
        .as_array()
        .ok_or_else(|| refused("invalid sign-in argv"))?;
    if args.len() > 64 {
        return Err(refused("invalid sign-in argv"));
    }
    let mut argv = Vec::new();
    for arg in args {
        let text = arg
            .as_str()
            .filter(|text| aac_core::signin::command_argument(text))
            .ok_or_else(|| refused("invalid sign-in argv"))?;
        argv.push(text.to_owned());
    }
    let env = value["env"]
        .as_object()
        .ok_or_else(|| refused("invalid sign-in environment"))?;
    if env.len() > 64 {
        return Err(refused("invalid sign-in environment"));
    }
    let mut environment = BTreeMap::new();
    for (key, value) in env {
        let key = ascii_text(&Value::String(key.clone()), 128)
            .ok_or_else(|| refused("invalid sign-in environment"))?;
        let value =
            ascii_text(value, 8192).ok_or_else(|| refused("invalid sign-in environment"))?;
        environment.insert(key, value);
    }
    let pty = value["pty"]
        .as_bool()
        .ok_or_else(|| refused("invalid sign-in pty"))?;
    Ok(Command {
        file,
        args: argv,
        env: environment,
        pty,
    })
}

fn parse_start(args: &Value) -> Result<Action, Failure> {
    let provider =
        sign_in_provider(&args["provider"]).ok_or_else(|| refused("invalid sign-in provider"))?;
    let kind = match word(&args["kind"], &["device-code", "supervised-cli"])
        .ok_or_else(|| refused("invalid sign-in kind"))?
        .as_str()
    {
        "device-code" => Kind::DeviceCode,
        _ => Kind::SupervisedCli,
    };
    let mode = word(&args["mode"], &["add", "signin-again"])
        .ok_or_else(|| refused("invalid sign-in mode"))?;
    let platform = word(&args["platform"], &["ubuntu", "mac"])
        .ok_or_else(|| refused("invalid sign-in platform"))?;
    let account_id = optional_id(&args["accountId"])?;
    let profile_name = optional_id(&args["profileName"])?;
    let origins = args["allowedOrigins"]
        .as_array()
        .ok_or_else(|| refused("invalid sign-in origins"))?;
    if origins.is_empty() || origins.len() > 8 {
        return Err(refused("invalid sign-in origins"));
    }
    let mut allowed_origins = Vec::new();
    for origin in origins {
        let text = ascii_text(origin, 256).ok_or_else(|| refused("invalid sign-in origins"))?;
        if !text.starts_with("https://") || text[8..].contains('/') {
            return Err(refused("invalid sign-in origins"));
        }
        allowed_origins.push(text);
    }
    let timeout_ms = args["timeoutMs"]
        .as_u64()
        .filter(|ms| (100..=MAX_SESSION_TIMEOUT_MS).contains(ms))
        .ok_or_else(|| refused("invalid sign-in timeout"))?;
    let first_output_timeout_ms = match &args["firstOutputTimeoutMs"] {
        Value::Null => jobs::FIRST_OUTPUT_TIMEOUT_MS,
        value => value
            .as_u64()
            .filter(|ms| (100..=300_000).contains(ms))
            .ok_or_else(|| refused("invalid sign-in timeout"))?,
    };
    let command = parse_command(&args["command"])?;
    let job_id = match &args["jobId"] {
        Value::Null => None,
        value => Some(
            ascii_text(value, 20)
                .filter(|id| valid_job_id(id))
                .ok_or_else(|| refused("invalid sign-in job id"))?,
        ),
    };
    let front_door_pid = match &args["frontDoorPid"] {
        Value::Null => None,
        value => Some(
            value
                .as_u64()
                .and_then(|pid| u32::try_from(pid).ok())
                .filter(|pid| *pid > 0)
                .ok_or_else(|| refused("invalid sign-in front door"))?,
        ),
    };
    Ok(Action::Start {
        spec: Box::new(Spec {
            provider,
            kind,
            mode,
            account_id,
            profile_name,
            platform,
            allowed_origins,
            timeout_ms,
            first_output_timeout_ms,
            command,
        }),
        ccs: ccs_root(args)?,
        job_id,
        front_door_pid,
    })
}

fn parse_state(value: &Value) -> Option<State> {
    match value.as_str()? {
        "succeeded" => Some(State::Succeeded),
        "failed" => Some(State::Failed),
        "expired" => Some(State::Expired),
        "cancelled" => Some(State::Cancelled),
        _ => None,
    }
}

fn parse_error(value: &Value) -> Result<Option<ErrorCode>, Failure> {
    if value.is_null() {
        return Ok(None);
    }
    value
        .as_str()
        .and_then(ErrorCode::from_word)
        .map(Some)
        .ok_or_else(|| refused("invalid sign-in error"))
}

fn parse_result(value: &Value) -> Result<Option<Value>, Failure> {
    if value.is_null() {
        return Ok(None);
    }
    let object = value
        .as_object()
        .ok_or_else(|| refused("invalid sign-in result"))?;
    if object
        .keys()
        .any(|key| !["accountId", "email", "plan"].contains(&key.as_str()))
    {
        return Err(refused("invalid sign-in result"));
    }
    let account_id =
        ascii_text(&value["accountId"], 128).ok_or_else(|| refused("invalid sign-in result"))?;
    let email = optional_id(&value["email"])?;
    let plan = optional_id(&value["plan"])?;
    Ok(Some(
        json!({"accountId": account_id, "email": email, "plan": plan}),
    ))
}

/// Parse and validate the verb arguments.
pub fn parse(args: &Value) -> Result<Action, Failure> {
    let object = args
        .as_object()
        .ok_or_else(|| refused("invalid sign-in args"))?;
    let action = word(
        &args["action"],
        &["start", "get", "list", "cancel", "settle"],
    )
    .ok_or_else(|| refused("invalid sign-in action"))?;
    let known = [
        "action",
        "ccs",
        "provider",
        "kind",
        "mode",
        "accountId",
        "profileName",
        "platform",
        "allowedOrigins",
        "timeoutMs",
        "firstOutputTimeoutMs",
        "command",
        "jobId",
        "frontDoorPid",
        "state",
        "result",
        "error",
    ];
    if object.keys().any(|key| !known.contains(&key.as_str())) {
        return Err(refused("invalid sign-in args"));
    }
    match action.as_str() {
        "start" => parse_start(args),
        "get" | "cancel" => {
            let job_id = ascii_text(&args["jobId"], 20)
                .filter(|id| valid_job_id(id))
                .ok_or_else(|| refused("invalid sign-in job id"))?;
            let ccs = ccs_root(args)?;
            if action == "get" {
                Ok(Action::Get { job_id, ccs })
            } else {
                Ok(Action::Cancel { job_id, ccs })
            }
        }
        "list" => Ok(Action::List {
            ccs: ccs_root(args)?,
        }),
        _ => {
            let job_id = ascii_text(&args["jobId"], 20)
                .filter(|id| valid_job_id(id))
                .ok_or_else(|| refused("invalid sign-in job id"))?;
            let state =
                parse_state(&args["state"]).ok_or_else(|| refused("invalid sign-in state"))?;
            Ok(Action::Settle {
                job_id,
                ccs: ccs_root(args)?,
                state,
                result: parse_result(&args["result"])?,
                error: parse_error(&args["error"])?,
            })
        }
    }
}

fn new_job_id() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let now = UtcMs::now().map(|t| t.get()).unwrap_or(0);
    let pid = std::process::id();
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u64(now);
    hasher.write_u64(u64::from(pid));
    format!("job_{:016x}", hasher.finish())
}

pub(super) fn now_ms() -> i64 {
    UtcMs::now().map(|t| t.get() as i64).unwrap_or(0)
}

/// The one-shot actions: journal reads, the second call's cancel, and the install settle.
pub fn one_shot(action: Action) -> Result<Value, Failure> {
    match action {
        Action::Get { job_id, ccs } => {
            let journal = Journal::open(&ccs)?;
            journal.get(&job_id, now_ms())
        }
        Action::List { ccs } => {
            let journal = Journal::open(&ccs)?;
            journal.list(now_ms())
        }
        Action::Cancel { job_id, ccs } => {
            let journal = Journal::open(&ccs)?;
            cancel(&journal, &job_id)
        }
        Action::Settle {
            job_id,
            ccs,
            state,
            result,
            error,
        } => {
            let journal = Journal::open(&ccs)?;
            journal.settle(&job_id, state, result, error, now_ms())
        }
        Action::Start { .. } => Err(refused("start is interactive")),
    }
}

fn cancel(journal: &Journal, job_id: &str) -> Result<Value, Failure> {
    let Some(entry) = journal.request_cancel(job_id)? else {
        return Ok(json!({"cancelled": false, "job": Value::Null}));
    };
    if entry.finished() {
        return Ok(json!({"cancelled": false, "job": entry.job}));
    }
    if entry.holder() == Whereabouts::CannotTell {
        return journal.close_unended(job_id, now_ms());
    }
    #[cfg(unix)]
    {
        kill_and_verify(journal, &entry);
    }
    Ok(json!({"cancelled": true, "job": entry.job}))
}

#[cfg(unix)]
fn kill_and_verify(journal: &Journal, entry: &Entry) {
    use crate::signin_session::process::{
        STOP_ANSWER, group_alive, group_names_the_job, signal_group,
    };
    use aac_files::profile_writes::Whereabouts;
    let mut current = entry.clone();
    let wait_until = std::time::Instant::now() + std::time::Duration::from_millis(1_000);
    while current.relay.is_none() && std::time::Instant::now() < wait_until {
        std::thread::sleep(std::time::Duration::from_millis(50));
        if let Some(fresh) = entry.job["id"]
            .as_str()
            .and_then(|id| journal.glance(id).ok().flatten())
        {
            current = fresh;
        }
    }
    let Some(relay) = current.relay.clone() else {
        return;
    };
    let ours = |pid: u32| {
        super::journal::job_of(&current)
            .is_some_and(|job| group_names_the_job(pid, journal.root(), &job))
    };
    let ours_relay = ours(relay.pid) || relay.whereabouts() == Whereabouts::TheProgram;
    let cli = current.cli.clone().or_else(|| {
        ours_relay
            .then(|| linux_children(relay.pid).into_iter().next())
            .flatten()
            .map(ProcessMark::of)
    });
    if ours_relay {
        signal_group(relay.pid, nix::sys::signal::Signal::SIGTERM);
        let deadline = std::time::Instant::now() + STOP_ANSWER;
        while group_alive(relay.pid) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        if !current.has_relay() && group_alive(relay.pid) {
            signal_group(relay.pid, nix::sys::signal::Signal::SIGKILL);
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(1_000);
            while group_alive(relay.pid) && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }
    if let Some(cli) = cli {
        if ours(cli.pid) || cli.whereabouts() == Whereabouts::TheProgram {
            signal_group(cli.pid, nix::sys::signal::Signal::SIGKILL);
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
            while cli.whereabouts() != Whereabouts::NotTheProgram
                && std::time::Instant::now() < deadline
            {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
        if let Some(id) = entry.job["id"].as_str() {
            let _ = journal.name_cli(id, &cli);
        }
    }
}

#[cfg(target_os = "linux")]
fn linux_children(pid: u32) -> Vec<u32> {
    let path = format!("/proc/{pid}/task/{pid}/children");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    text.split_whitespace()
        .filter_map(|word| word.parse::<u32>().ok())
        .collect()
}

#[cfg(not(target_os = "linux"))]
fn linux_children(_pid: u32) -> Vec<u32> {
    Vec::new()
}

async fn write_down(journal: &Arc<Journal>, entry: &Entry) {
    let (journal, entry) = (journal.clone(), entry.clone());
    let _ = crate::blocking(move || journal.record(&entry)).await;
}

/// Run one interactive session, journaling every state change and forwarding each job
/// snapshot on `progress`. Returns the terminal value and whether a cancel/transport stop
/// ended it (the protocol then emits `cancelled`).
pub async fn run_session(
    spec: Spec,
    ccs: PathBuf,
    job_id: Option<String>,
    front_door_pid: Option<u32>,
    controls: &mut tokio::sync::mpsc::UnboundedReceiver<Control>,
    progress: tokio::sync::mpsc::UnboundedSender<Value>,
) -> Result<(Value, bool), Failure> {
    let journal = Arc::new(Journal::open(&ccs)?);
    let now = now_ms();
    let id = job_id.unwrap_or_else(new_job_id);
    let mut entry = Entry {
        job: json!({
            "id": id,
            "provider": spec.provider,
            "kind": spec.kind.word(),
            "mode": spec.mode,
            "accountId": spec.account_id,
            "profileName": spec.profile_name,
            "platform": spec.platform,
            "state": "starting",
            "verification": Value::Null,
            "result": Value::Null,
            "error": Value::Null,
            "startedAt": jobs::iso(now),
            "updatedAt": jobs::iso(now),
            "expiresAt": jobs::iso(now + spec.timeout_ms as i64),
        }),
        relay: None,
        cli: None,
        owner: ProcessMark::of(std::process::id()),
        front_door: front_door_pid.map(ProcessMark::of),
        install_pending: false,
        cancel_requested: false,
        finished_at: None,
    };
    let begun = {
        let (journal, first) = (journal.clone(), entry.clone());
        crate::blocking(move || journal.begin(&first, now)).await?
    };
    let conflict = match begun {
        Begun::Started => None,
        Begun::SameProvider(job_id) => Some(json!({"code": "job_running", "jobId": job_id})),
        Begun::TooMany => Some(json!({"code": "too_many_jobs", "jobId": Value::Null})),
    };
    if let Some(conflict) = conflict {
        return Ok((json!({ "conflict": conflict }), false));
    }

    let pid_slot: Arc<Mutex<Option<u32>>> = Arc::new(Mutex::new(None));
    let spawner: jobs::Spawner = {
        let slot = pid_slot.clone();
        Arc::new(move |command: &Command| {
            let handle = process::spawn(command);
            if let Ok(mut slot) = slot.lock() {
                *slot = handle.pid();
            }
            handle
        })
    };
    let external_stop: jobs::StopRequest = {
        let (journal, id) = (journal.clone(), id.clone());
        Arc::new(move || {
            let (journal, id) = (journal.clone(), id.clone());
            Box::pin(async move {
                crate::blocking(move || journal.read(&id))
                    .await
                    .ok()
                    .flatten()
                    .filter(|entry| entry.cancel_requested && !entry.finished())
                    .map(|_| (State::Cancelled, None))
            })
        })
    };

    let relayed = spec.command.starts_a_relay();
    let (handle, mut events) =
        jobs::start(id, spec, jobs::system_clock(), spawner, Some(external_stop));

    let mut last_job = entry.job.clone();
    let mut stopped = false;
    let mut terminal: Option<Value> = None;
    let mut controls_open = true;
    loop {
        tokio::select! {
            control = controls.recv(), if controls_open => {
                match control {
                    Some(Control::Cancel { cancel: true }) => {
                        handle.request_stop(State::Cancelled, None);
                    }
                    Some(Control::Input { input }) => {
                        handle.submit_code(&input);
                    }
                    Some(Control::Cancel { cancel: false }) => {}
                    None => {
                        controls_open = false;
                        handle.request_stop(State::Failed, Some(ErrorCode::ServerRestarted));
                    }
                }
            }
            _ = tokio::time::sleep(std::time::Duration::from_millis(100)) => {
                let mut changed = false;
                if entry.relay.is_none()
                    && let Ok(slot) = pid_slot.lock()
                    && let Some(pid) = *slot
                {
                    entry.relay = Some(ProcessMark::of(pid));
                    changed = true;
                }
                if entry.cli.is_none() && let Some(relay) = &entry.relay {
                    let cli = if relayed {
                        linux_children(relay.pid).into_iter().next().map(ProcessMark::of)
                    } else {
                        Some(relay.clone())
                    };
                    if cli.is_some() {
                        entry.cli = cli;
                        changed = true;
                    }
                }
                if changed {
                    write_down(&journal, &entry).await;
                }
            }
            event = events.recv() => {
                let Some(event) = event else { break };
                match event {
                    SessionEvent::Job(job) => {
                        entry.job = job.clone();
                        last_job = job.clone();
                        write_down(&journal, &entry).await;
                        let _ = progress.send(job);
                    }
                    SessionEvent::Result(value) => {
                        let install_pending = value["installPending"].as_bool().unwrap_or(false);
                        entry.install_pending = install_pending;
                        if !install_pending {
                            entry.finished_at = Some(now_ms());
                        }
                        entry.job = value["job"].clone();
                        last_job = value["job"].clone();
                        write_down(&journal, &entry).await;
                        terminal = Some(value);
                        break;
                    }
                    SessionEvent::Stopped => {
                        stopped = true;
                        entry.finished_at = Some(now_ms());
                        entry.job = last_job.clone();
                        write_down(&journal, &entry).await;
                        break;
                    }
                }
            }
        }
    }
    drop(handle);
    match terminal {
        Some(value) => Ok((value, stopped)),
        None => Ok((json!({"job": last_job}), true)),
    }
}

async fn write_event(
    writer: &mut (impl AsyncWrite + Unpin),
    event: &Event,
    cap: usize,
) -> Result<(), Failure> {
    let mut bytes =
        serde_json::to_vec(event).map_err(|_| Failure::new(Cause::Bug, "event encoding failed"))?;
    if bytes.len() >= cap {
        return Err(Failure::new(Cause::OutputTooLarge, "event cap exceeded"));
    }
    bytes.push(b'\n');
    writer.write_all(&bytes).await?;
    writer.flush().await?;
    Ok(())
}

/// The interactive entry point: one request, progress events, controls, one terminal event.
pub async fn interactive(
    request: Request,
    reader: &mut (impl AsyncBufRead + Unpin),
    writer: &mut (impl AsyncWrite + Unpin),
) -> Result<i32, Failure> {
    let cap = aac_protocol::frame_cap(&request.verb);
    let action = match parse(&request.args) {
        Ok(action) => action,
        Err(failure) => {
            let event = Event::Failure {
                protocol: PROTOCOL_VERSION,
                id: request.id.clone(),
                failure,
            };
            write_event(writer, &event, cap).await?;
            return Ok(1);
        }
    };
    if !matches!(action, Action::Start { .. }) {
        let work = crate::blocking(move || one_shot(action)).await;
        let (event, code) = match work {
            Ok(value) => (
                Event::Result {
                    protocol: PROTOCOL_VERSION,
                    id: request.id.clone(),
                    value,
                },
                0,
            ),
            Err(failure) => (
                Event::Failure {
                    protocol: PROTOCOL_VERSION,
                    id: request.id.clone(),
                    failure,
                },
                1,
            ),
        };
        write_event(writer, &event, cap).await?;
        return Ok(code);
    }
    let Action::Start {
        spec,
        ccs,
        job_id,
        front_door_pid,
    } = action
    else {
        return Err(refused("start is interactive"));
    };

    #[cfg(target_os = "linux")]
    let _ = nix::sys::prctl::set_child_subreaper(true);

    let (control_tx, mut controls) = tokio::sync::mpsc::unbounded_channel();
    let mut control_tx = Some(control_tx);
    let (progress_tx, mut progress_rx) = tokio::sync::mpsc::unbounded_channel();
    let session = run_session(
        *spec,
        ccs,
        job_id,
        front_door_pid,
        &mut controls,
        progress_tx,
    );
    tokio::pin!(session);
    let deadline = tokio::time::sleep(std::time::Duration::from_millis(request.deadline_ms));
    tokio::pin!(deadline);
    let mut eof = false;
    let mut outcome: Result<(Value, bool), Failure> =
        Err(Failure::new(Cause::Bug, "session ended without a result"));
    let mut deadline_hit = false;

    loop {
        tokio::select! {
            biased;
            result = &mut session => {
                outcome = result;
                break;
            }
            _ = &mut deadline => {
                deadline_hit = true;
                break;
            }
            job = progress_rx.recv() => {
                if let Some(job) = job {
                    let event = Event::Progress {
                        protocol: PROTOCOL_VERSION,
                        id: request.id.clone(),
                        data: json!({"job": job}),
                    };
                    write_event(writer, &event, cap).await?;
                }
            }
            line = crate::read_line(reader, aac_protocol::MAX_FRAME_BYTES), if !eof => {
                match line {
                    Ok(Some(bytes)) => match serde_json::from_slice::<Control>(&bytes) {
                        Ok(control) => {
                            if let Some(tx) = &control_tx {
                                let _ = tx.send(control);
                            }
                        }
                        Err(_) => {
                            let event = Event::Failure {
                                protocol: PROTOCOL_VERSION,
                                id: request.id.clone(),
                                failure: refused("invalid agent control"),
                            };
                            write_event(writer, &event, cap).await?;
                            return Ok(1);
                        }
                    },
                    Ok(None) => {
                        eof = true;
                        control_tx = None;
                    }
                    Err(failure) => {
                        let event = Event::Failure {
                            protocol: PROTOCOL_VERSION,
                            id: request.id.clone(),
                            failure,
                        };
                        write_event(writer, &event, cap).await?;
                        return Ok(1);
                    }
                }
            }
        }
    }

    while let Ok(job) = progress_rx.try_recv() {
        let event = Event::Progress {
            protocol: PROTOCOL_VERSION,
            id: request.id.clone(),
            data: json!({"job": job}),
        };
        write_event(writer, &event, cap).await?;
    }

    if deadline_hit {
        drop(control_tx);
        let _ = tokio::time::timeout(std::time::Duration::from_secs(5), &mut session).await;
        let event = Event::Failure {
            protocol: PROTOCOL_VERSION,
            id: request.id.clone(),
            failure: Failure::new(Cause::Timeout, "agent deadline exceeded"),
        };
        write_event(writer, &event, cap).await?;
        return Ok(1);
    }

    match outcome {
        Ok((value, stopped)) => {
            if stopped {
                let event = Event::Failure {
                    protocol: PROTOCOL_VERSION,
                    id: request.id.clone(),
                    failure: Failure::new(Cause::Cancelled, "agent request cancelled"),
                };
                write_event(writer, &event, cap).await?;
                Ok(1)
            } else {
                let event = Event::Result {
                    protocol: PROTOCOL_VERSION,
                    id: request.id.clone(),
                    value,
                };
                write_event(writer, &event, cap).await?;
                Ok(0)
            }
        }
        Err(failure) => {
            let event = Event::Failure {
                protocol: PROTOCOL_VERSION,
                id: request.id.clone(),
                failure,
            };
            write_event(writer, &event, cap).await?;
            Ok(1)
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[cfg(unix)]
    fn private_dir() -> tempfile::TempDir {
        tempfile::tempdir_in(aac_test_support::temp_root_without_links()).unwrap()
    }

    #[cfg(unix)]
    fn record(journal: &Journal, id: &str, owner: aac_files::profile_writes::ProcessMark) {
        record_as(journal, id, "codex", owner);
    }

    #[cfg(unix)]
    fn record_as(
        journal: &Journal,
        id: &str,
        provider: &str,
        owner: aac_files::profile_writes::ProcessMark,
    ) {
        let entry = Entry {
            job: json!({
                "id": id,
                "provider": provider,
                "kind": "device-code",
                "mode": "add",
                "accountId": Value::Null,
                "profileName": "work",
                "platform": "ubuntu",
                "state": "waiting",
                "verification": Value::Null,
                "result": Value::Null,
                "error": Value::Null,
                "startedAt": "2026-11-18T00:00:00.000Z",
                "updatedAt": "2026-11-18T00:00:00.000Z",
                "expiresAt": "2026-11-18T00:15:00.000Z",
            }),
            relay: None,
            cli: None,
            owner,
            front_door: None,
            install_pending: false,
            cancel_requested: false,
            finished_at: None,
        };
        journal.record(&entry).unwrap();
    }

    #[cfg(target_os = "linux")]
    fn surely_running(journal: &Journal) -> usize {
        journal.list(now_ms()).unwrap()["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|job| {
                let id = job["id"].as_str().unwrap();
                journal.read(id).unwrap().unwrap().surely_runs()
            })
            .count()
    }

    #[cfg(unix)]
    fn spec() -> Spec {
        Spec {
            provider: "codex".into(),
            kind: Kind::DeviceCode,
            mode: "add".into(),
            account_id: None,
            profile_name: Some("work".into()),
            platform: "ubuntu".into(),
            allowed_origins: Vec::new(),
            timeout_ms: 1_000,
            first_output_timeout_ms: 1_000,
            command: Command {
                file: "/nonexistent/aac-signin-test".into(),
                args: Vec::new(),
                env: BTreeMap::new(),
                pty: false,
            },
        }
    }

    #[test]
    #[cfg(unix)]
    fn an_old_record_before_a_running_one_does_not_hide_it() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let old = aac_files::profile_writes::ProcessMark {
                process_start: None,
                ..aac_files::profile_writes::ProcessMark::of(std::process::id())
            };
            let running = aac_files::profile_writes::ProcessMark::of(std::process::id());
            for (first, second) in [
                ("job_0000000000000001", "job_0000000000000002"),
                ("job_0000000000000002", "job_0000000000000001"),
            ] {
                let dir = private_dir();
                let journal = Journal::open(dir.path()).unwrap();
                let (old_id, running_id) = if first == "job_0000000000000001" {
                    (first, second)
                } else {
                    (second, first)
                };
                record(&journal, old_id, old.clone());
                record(&journal, running_id, running.clone());
                let (_stop, mut controls) = tokio::sync::mpsc::unbounded_channel();
                let (progress, _events) = tokio::sync::mpsc::unbounded_channel();
                let answer = run_session(
                    spec(),
                    dir.path().to_path_buf(),
                    None,
                    None,
                    &mut controls,
                    progress,
                )
                .await
                .unwrap();
                assert_eq!(
                    answer.0["conflict"]["code"], "job_running",
                    "a sign-in that surely runs is not hidden by an old record first: {answer:?}"
                );
                assert_eq!(
                    answer.0["conflict"]["jobId"], running_id,
                    "the answer names the job that runs: {answer:?}"
                );
            }
        });
    }

    #[cfg(target_os = "linux")]
    fn a_record_that_names_no_start_time() -> aac_files::profile_writes::ProcessMark {
        aac_files::profile_writes::ProcessMark {
            process_start: None,
            ..aac_files::profile_writes::ProcessMark::of(std::process::id())
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn records_that_cannot_be_told_apart_refuse_no_sign_in() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let dir = private_dir();
            let journal = Journal::open(dir.path()).unwrap();
            for (id, provider) in [
                ("job_0000000000000001", "muse"),
                ("job_0000000000000002", "opencode-go"),
                ("job_0000000000000003", "antigravity"),
            ] {
                record_as(&journal, id, provider, a_record_that_names_no_start_time());
            }
            assert_eq!(
                surely_running(&journal),
                0,
                "a record nobody can tell apart is no job that runs"
            );
            assert_eq!(
                journal.get("job_0000000000000001", now_ms()).unwrap()["job"]["state"],
                "waiting",
                "a record nobody can tell apart is no record to end"
            );
            let (_stop, mut controls) = tokio::sync::mpsc::unbounded_channel();
            let (progress, _events) = tokio::sync::mpsc::unbounded_channel();
            let answer = run_session(
                spec(),
                dir.path().to_path_buf(),
                None,
                None,
                &mut controls,
                progress,
            )
            .await
            .unwrap();
            assert_ne!(
                answer.0["conflict"]["code"], "too_many_jobs",
                "three records nobody can tell apart refuse no sign-in: {:?}",
                answer.0
            );
        });
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn sign_ins_that_surely_run_refuse_the_fourth() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let dir = private_dir();
            let journal = Journal::open(dir.path()).unwrap();
            let running = aac_files::profile_writes::ProcessMark::of(std::process::id());
            for (id, provider) in [
                ("job_0000000000000001", "muse"),
                ("job_0000000000000002", "opencode-go"),
                ("job_0000000000000003", "antigravity"),
            ] {
                record_as(&journal, id, provider, running.clone());
            }
            assert_eq!(
                surely_running(&journal),
                3,
                "three records that surely run are three jobs"
            );
            let (_stop, mut controls) = tokio::sync::mpsc::unbounded_channel();
            let (progress, _events) = tokio::sync::mpsc::unbounded_channel();
            let answer = run_session(
                spec(),
                dir.path().to_path_buf(),
                None,
                None,
                &mut controls,
                progress,
            )
            .await
            .unwrap();
            assert_eq!(
                answer.0["conflict"]["code"], "too_many_jobs",
                "three sign-ins that surely run refuse the fourth: {:?}",
                answer.0
            );
        });
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn cancel_closes_a_record_it_cannot_tell_apart_and_ends_no_program() {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        record(
            &journal,
            "job_0000000000000001",
            a_record_that_names_no_start_time(),
        );

        let answer = one_shot(Action::Cancel {
            job_id: "job_0000000000000001".into(),
            ccs: dir.path().to_path_buf(),
        })
        .unwrap();

        assert_eq!(answer["cancelled"], true, "{answer}");
        assert_eq!(answer["job"]["state"], "cancelled", "{answer}");
        assert_eq!(
            answer["job"]["error"]["code"], "end_unconfirmed",
            "{answer}"
        );
        assert_eq!(
            answer["job"]["error"]["message"],
            "AAC can't tell whether it still runs; it was not ended.",
            "{answer}"
        );
        let listed = journal.list(now_ms()).unwrap();
        assert!(
            listed["jobs"].as_array().is_some_and(Vec::is_empty),
            "the page stops saying it waits: {listed}"
        );
        assert_eq!(
            listed["ended"].as_array().map(Vec::len),
            Some(1),
            "the record is closed: {listed}"
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn cancel_leaves_a_record_that_surely_runs_to_its_owner() {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        record(
            &journal,
            "job_0000000000000001",
            aac_files::profile_writes::ProcessMark::of(std::process::id()),
        );

        let answer = one_shot(Action::Cancel {
            job_id: "job_0000000000000001".into(),
            ccs: dir.path().to_path_buf(),
        })
        .unwrap();

        assert_eq!(answer["cancelled"], true, "{answer}");
        assert_eq!(
            answer["job"]["state"], "waiting",
            "a record that surely runs is ended by the owner that holds it: {answer}"
        );
        assert_eq!(answer["job"]["error"], Value::Null, "{answer}");
    }

    #[test]
    #[cfg(unix)]
    fn an_old_record_alone_holds_no_sign_in() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let dir = private_dir();
            let journal = Journal::open(dir.path()).unwrap();
            let old = aac_files::profile_writes::ProcessMark {
                process_start: None,
                ..aac_files::profile_writes::ProcessMark::of(std::process::id())
            };
            record(&journal, "job_0000000000000001", old);
            let (_stop, mut controls) = tokio::sync::mpsc::unbounded_channel();
            let (progress, _events) = tokio::sync::mpsc::unbounded_channel();
            let answer = run_session(
                spec(),
                dir.path().to_path_buf(),
                None,
                None,
                &mut controls,
                progress,
            )
            .await
            .unwrap();
            assert_ne!(
                answer.0["conflict"]["code"], "job_running",
                "a record that names no program refuses no sign-in: {answer:?}"
            );
        });
    }
}
