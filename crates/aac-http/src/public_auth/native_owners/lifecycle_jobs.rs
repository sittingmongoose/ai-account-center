use super::{NativeOwners, lifecycle_antigravity as antigravity, lifecycle_login::Flow};
use crate::{
    agent_transport::{Agents, Selector},
    public_auth::{
        DashboardAccess, DashboardEvent, DashboardSignInJob, Method, Reply, Request, SignInError,
        error, lifecycle, now, response, storage,
    },
};
use aac_agent::signin_session::process::STOP_ANSWER;
use aac_core::signin::{ErrorCode, restarted_placeholder, valid_code, valid_job_id};
use indexmap::IndexMap;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

const RETENTION_MS: i64 = 600_000;
const ISSUED_LIMIT: usize = 512;

#[derive(Clone, Copy)]
pub(super) enum Action {
    Get,
    Cancel,
    Code,
}

pub(super) fn route<'a>(method: &Method, path: &'a str) -> Option<(Action, &'a str)> {
    let tail = path.strip_prefix("/api/accounts/signin-jobs/")?;
    let (id, suffix) = tail.split_once('/').unwrap_or((tail, ""));
    if id.is_empty() {
        return None;
    }
    match (method, suffix) {
        (&Method::GET | &Method::HEAD | &Method::OPTIONS, "") => Some((Action::Get, id)),
        (&Method::POST | &Method::OPTIONS, "cancel") => Some((Action::Cancel, id)),
        (&Method::POST | &Method::OPTIONS, "code") => Some((Action::Code, id)),
        _ => None,
    }
}

struct Record {
    job: DashboardSignInJob,
    started: bool,
    code_sent: bool,
    installing: bool,
    committed: bool,
    stop_requested: bool,
    finished_at: Option<i64>,
}

#[derive(Default)]
pub(super) struct Jobs(
    Mutex<IndexMap<String, Option<Record>>>,
    Mutex<BTreeMap<String, Arc<tokio::sync::Mutex<()>>>>,
    tokio::sync::Notify,
);

impl Jobs {
    async fn turn(&self, provider: &str) -> Option<tokio::sync::OwnedMutexGuard<()>> {
        let turn = self
            .1
            .lock()
            .ok()?
            .entry(provider.to_owned())
            .or_default()
            .clone();
        Some(turn.lock_owned().await)
    }

    fn cancel_requested(&self, id: &str) -> bool {
        self.0.lock().is_ok_and(|jobs| {
            jobs.get(id)
                .and_then(Option::as_ref)
                .is_some_and(|record| record.stop_requested)
        })
    }

    pub(super) fn running(&self, secure: bool) -> Vec<DashboardSignInJob> {
        let Ok(jobs) = self.0.lock() else {
            return Vec::new();
        };
        jobs.values()
            .filter_map(|record| {
                let record = record.as_ref()?;
                if record.finished_at.is_some() {
                    return None;
                }
                let mut job = record.job.clone();
                if !secure {
                    job.redact();
                }
                Some(job)
            })
            .collect()
    }

    pub(super) fn observe(&self, job: DashboardSignInJob) {
        if !valid_job_id(&job.id) {
            return;
        }
        let Ok(mut jobs) = self.0.lock() else { return };
        let finish =
            finished(&job.state).then(|| storage::timestamp(&job.updated_at).unwrap_or_else(now));
        let id = job.id.clone();
        let previous = jobs.get(&id).and_then(Option::as_ref);
        let code_sent = previous.is_some_and(|record| record.code_sent);
        let installing = finish.is_none() && previous.is_some_and(|record| record.installing);
        let committed = previous.is_some_and(|record| record.committed);
        let stop_requested = previous.is_some_and(|record| record.stop_requested);
        let started = previous.is_some_and(|record| record.started) || job.state != "starting";
        if previous.is_some_and(|record| record.finished_at.is_some()) && finish.is_none() {
            return;
        }
        jobs.insert(
            id,
            Some(Record {
                job,
                started,
                code_sent,
                installing,
                committed,
                stop_requested,
                finished_at: finish,
            }),
        );
        while jobs.len() > ISSUED_LIMIT {
            jobs.shift_remove_index(0);
        }
        self.2.notify_waiters();
    }

    fn live(&self, id: &str) -> Option<Option<DashboardSignInJob>> {
        let mut jobs = self.0.lock().ok()?;
        let record = jobs.get_mut(id)?;
        if record
            .as_ref()
            .and_then(|r| r.finished_at)
            .is_some_and(|time| now() - time >= RETENTION_MS)
        {
            *record = None;
        }
        Some(record.as_ref().map(|r| r.job.clone()))
    }

    pub(super) async fn handle(
        self: Arc<Self>,
        native: &NativeOwners,
        action: Action,
        raw_id: &str,
        request: Request,
    ) -> Reply {
        if request.method() == Method::OPTIONS {
            return match action {
                Action::Get => lifecycle::options("GET, HEAD", "9"),
                _ => lifecycle::options("POST", "4"),
            };
        }
        let secure = request
            .extensions()
            .get::<DashboardAccess>()
            .is_some_and(|access| access.secure_transport);
        let body = if matches!(action, Action::Get) {
            if let Err(reply) = lifecycle::admit(&request) {
                return reply;
            }
            if request.uri().query().is_some() {
                return lifecycle::unexpected_query();
            }
            None
        } else {
            match lifecycle::mutation_body(request).await {
                Ok(body) => Some(body),
                Err(reply) => return reply,
            }
        };
        let Some(id) = crate::public_auth::decode_component(raw_id).filter(|id| valid_job_id(id))
        else {
            return unknown();
        };
        match action {
            Action::Get => match self.live(&id) {
                Some(Some(job)) => answer(job, secure),
                Some(None) => unknown(),
                None => match ask_journal(&native.agents, "get", &id).await {
                    JournalAnswer::Job(job) => answer(*job, secure),
                    JournalAnswer::Gone => unknown(),
                    JournalAnswer::Restarted => super::no_store(response(
                        200,
                        restarted_placeholder(&id, storage::iso(now())),
                    )),
                    JournalAnswer::Busy => unread(),
                },
            },
            Action::Cancel => {
                if body.is_none_or(|body| !body.is_empty()) {
                    return lifecycle::invalid_action_body();
                }
                self.cancel(native, id, secure).await
            }
            Action::Code => {
                if !secure {
                    return error(
                        403,
                        "secure_transport_required",
                        "Use the secure dashboard address (HTTPS or a tunnel) for keys and sign-in codes.",
                    );
                }
                let code = body
                    .filter(|body| body.len() == 1)
                    .and_then(|body| body.get("code").and_then(Value::as_str).map(str::to_owned))
                    .filter(|code| valid_code(code));
                let Some(code) = code else {
                    return lifecycle::invalid_action_body();
                };
                self.code(native, id, code)
            }
        }
    }

    async fn cancel(&self, native: &NativeOwners, id: String, secure: bool) -> Reply {
        enum Road {
            Answer(Reply),
            EndedBeforeStarting(Box<DashboardSignInJob>),
            StopThenWait(bool),
            NotHere,
        }
        let road = {
            let Ok(mut jobs) = self.0.lock() else {
                return unknown();
            };
            match jobs.get_mut(&id).and_then(Option::as_mut) {
                None => Road::NotHere,
                Some(record) if finished(&record.job.state) => {
                    Road::Answer(answer(record.job.clone(), secure))
                }
                Some(record) if !record.started => {
                    record.stop_requested = true;
                    record.job = cancelled(record.job.clone());
                    record.finished_at = Some(now());
                    Road::EndedBeforeStarting(Box::new(record.job.clone()))
                }
                Some(record) => {
                    let first = !std::mem::replace(&mut record.stop_requested, true);
                    if record.installing || record.committed {
                        Road::Answer(answer(record.job.clone(), secure))
                    } else {
                        Road::StopThenWait(first)
                    }
                }
            }
        };
        match road {
            Road::Answer(reply) => reply,
            Road::NotHere => self.cancel_elsewhere(native, &id, secure).await,
            Road::EndedBeforeStarting(job) => {
                let job = *job;
                self.2.notify_waiters();
                native.events.publish(DashboardEvent::SigninJob {
                    job: Box::new(job.clone()),
                });
                answer(job, secure)
            }
            Road::StopThenWait(first) => {
                if first {
                    let agents = native.agents.clone();
                    let id = id.clone();
                    tokio::spawn(async move {
                        if !control(&agents, &id, json!({"cancel":true}), "cancelled").await {
                            let _ = journal(&agents, json!({"action":"cancel","jobId":id})).await;
                        }
                    });
                }
                let ended = tokio::time::timeout(STOP_ANSWER, self.end_of(&id)).await;
                match ended.unwrap_or_else(|_| self.unconfirmed(native, &id)) {
                    Some(job) => answer(job, secure),
                    None => unknown(),
                }
            }
        }
    }

    async fn cancel_elsewhere(&self, native: &NativeOwners, id: &str, secure: bool) -> Reply {
        match ask_journal(&native.agents, "get", id).await {
            JournalAnswer::Job(_) | JournalAnswer::Restarted => {}
            JournalAnswer::Gone => return unknown(),
            JournalAnswer::Busy => return unread(),
        }
        let stopped = control_reply(&native.agents, id, json!({"cancel":true}))
            .await
            .filter(|reply| reply["cancelled"] == true)
            .and_then(|reply| reply.get("job").cloned())
            .and_then(|job| recovered_job(&job, id));
        let closed = match stopped {
            Some(job) => JournalAnswer::Job(Box::new(job)),
            None => match ask_journal(&native.agents, "cancel", id).await {
                JournalAnswer::Gone | JournalAnswer::Restarted => {
                    ask_journal(&native.agents, "get", id).await
                }
                told => told,
            },
        };
        match closed {
            JournalAnswer::Job(job) => {
                native
                    .events
                    .publish(DashboardEvent::SigninJob { job: job.clone() });
                answer(*job, secure)
            }
            JournalAnswer::Busy => unread(),
            JournalAnswer::Gone | JournalAnswer::Restarted => super::no_store(response(
                200,
                restarted_placeholder(id, storage::iso(now())),
            )),
        }
    }

    async fn end_of(&self, id: &str) -> Option<DashboardSignInJob> {
        loop {
            let published = self.2.notified();
            let job = self.live(id).flatten()?;
            if finished(&job.state) {
                return Some(job);
            }
            published.await;
        }
    }

    fn unconfirmed(&self, native: &NativeOwners, id: &str) -> Option<DashboardSignInJob> {
        let mut jobs = self.0.lock().ok()?;
        let record = jobs.get_mut(id)?.as_mut()?;
        if !finished(&record.job.state) && !record.committed {
            record.job = failure(record.job.clone(), ErrorCode::StillRunning);
            record.finished_at = Some(now());
            if let Some(at) = storage::iso(now()) {
                record.job.updated_at = at;
            }
            native.events.publish(DashboardEvent::SigninJob {
                job: Box::new(record.job.clone()),
            });
        }
        Some(record.job.clone())
    }

    fn code(self: Arc<Self>, native: &NativeOwners, id: String, code: String) -> Reply {
        let job = {
            let Ok(mut jobs) = self.0.lock() else {
                return unknown();
            };
            let Some(record) = jobs.get_mut(&id).and_then(Option::as_mut) else {
                return unknown();
            };
            if record.job.kind != "supervised-cli"
                || record.job.state != "awaiting_code"
                || record.code_sent
            {
                return error(
                    409,
                    "code_not_expected",
                    "This sign-in is not waiting for a code.",
                );
            }
            record.code_sent = true;
            record.job.state = "verifying".into();
            if let Some(at) = storage::iso(now()) {
                record.job.updated_at = at;
            }
            record.job.clone()
        };
        native.events.publish(DashboardEvent::SigninJob {
            job: Box::new(job.clone()),
        });
        let agents = native.agents.clone();
        let events = native.events.clone();
        tokio::spawn(async move {
            if control(&agents, &id, json!({"input":code}), "accepted").await {
                return;
            }
            let Ok(mut jobs) = self.0.lock() else { return };
            let Some(record) = jobs.get_mut(&id).and_then(Option::as_mut) else {
                return;
            };
            if record.job.state != "verifying" {
                return;
            }
            record.job.state = "failed".into();
            record.job.verification = None;
            record.finished_at = Some(now());
            if let Some(at) = storage::iso(now()) {
                record.job.updated_at = at;
            }
            let code = ErrorCode::WriteFailed;
            record.job.error = Some(SignInError {
                code: code.word().into(),
                message: code.message(),
            });
            events.publish(DashboardEvent::SigninJob {
                job: Box::new(record.job.clone()),
            });
        });
        answer(job, true)
    }
}

fn finished(state: &str) -> bool {
    matches!(state, "succeeded" | "failed" | "expired" | "cancelled")
}

fn unknown() -> Reply {
    error(
        404,
        "unknown_job",
        "That sign-in has ended and is no longer listed.",
    )
}

fn unread() -> Reply {
    error(
        503,
        "signin_busy",
        "That sign-in could not be read just now. Try again in a moment.",
    )
}

fn answer(mut job: DashboardSignInJob, secure: bool) -> Reply {
    if !secure {
        job.redact();
    }
    super::no_store(response(200, json!(job)))
}

async fn journal(agents: &Agents, mut args: Value) -> Option<Value> {
    args["ccs"] = json!(agents.root());
    agents
        .call_value(
            "signin-session",
            Selector::usage("ubuntu", None),
            args,
            5000,
            7000,
            32768,
        )
        .await
}

pub(super) enum JournalAnswer {
    Job(Box<DashboardSignInJob>),
    Gone,
    Restarted,
    Busy,
}

pub(super) async fn ask_journal(agents: &Agents, action: &str, id: &str) -> JournalAnswer {
    let reply = journal(agents, json!({ "action": action, "jobId": id })).await;
    match reply.as_ref().and_then(|reply| reply.get("job")) {
        None => JournalAnswer::Busy,
        Some(Value::Null) => JournalAnswer::Gone,
        Some(job) => recovered_job(job, id).map_or(JournalAnswer::Restarted, |job| {
            JournalAnswer::Job(Box::new(job))
        }),
    }
}

async fn control_reply(agents: &Agents, id: &str, input: Value) -> Option<Value> {
    let reply = agents.control(id, input.to_string().as_bytes()).await;
    let bytes = axum::body::to_bytes(reply.into_body(), 4096).await.ok()?;
    serde_json::from_slice::<Value>(&bytes).ok()
}

async fn control(agents: &Agents, id: &str, input: Value, field: &str) -> bool {
    control_reply(agents, id, input)
        .await
        .is_some_and(|reply| reply[field] == true)
}

fn recovered_job(value: &Value, id: &str) -> Option<DashboardSignInJob> {
    let mut job: DashboardSignInJob = serde_json::from_value(value.clone()).ok()?;
    if job.id != id
        || !matches!(job.provider.as_str(), "codex" | "muse" | "antigravity")
        || !matches!(job.kind.as_str(), "device-code" | "supervised-cli")
        || !matches!(job.mode.as_str(), "add" | "signin-again")
        || !matches!(job.platform.as_str(), "ubuntu" | "mac")
        || !(finished(&job.state)
            || matches!(
                job.state.as_str(),
                "starting" | "waiting" | "awaiting_code" | "verifying"
            ))
        || [&job.started_at, &job.updated_at, &job.expires_at]
            .iter()
            .any(|s| storage::timestamp(s).is_none())
    {
        return None;
    }
    job.redact();
    if let Some(error) = &mut job.error {
        let code = ErrorCode::from_word(&error.code)?;
        error.message = code.message();
    }
    Some(job)
}

pub(super) async fn discard_ended_signins(native: NativeOwners) {
    let Some(reply) = journal(&native.agents, json!({"action":"list"})).await else {
        return;
    };
    for job in reply["ended"].as_array().into_iter().flatten() {
        if job["provider"] == "antigravity"
            && let (Some(id), Some(name)) = (job["id"].as_str(), job["profileName"].as_str())
        {
            antigravity::SignIn::discard_on_every_computer(&native, name, id).await;
        }
    }
}

impl Jobs {
    fn begin_install(&self, id: &str) -> bool {
        let Ok(mut jobs) = self.0.lock() else {
            return false;
        };
        let Some(record) = jobs.get_mut(id).and_then(Option::as_mut) else {
            return false;
        };
        if stopped(record) {
            return false;
        }
        record.installing = true;
        true
    }

    pub(super) fn commit(&self, id: &str) -> bool {
        let Ok(mut jobs) = self.0.lock() else {
            return false;
        };
        let Some(record) = jobs.get_mut(id).and_then(Option::as_mut) else {
            return false;
        };
        if stopped(record) {
            return false;
        }
        record.committed = true;
        true
    }

    fn replaced_by_the_sign_in(&self, id: &str) {
        if let Ok(mut jobs) = self.0.lock()
            && let Some(record) = jobs.get_mut(id).and_then(Option::as_mut)
        {
            record.committed = true;
        }
    }

    fn committed(&self, id: &str) -> bool {
        self.0.lock().is_ok_and(|jobs| {
            jobs.get(id)
                .and_then(Option::as_ref)
                .is_some_and(|record| record.committed)
        })
    }

    fn begins(&self, id: &str) -> Result<(), Option<DashboardSignInJob>> {
        let Ok(mut jobs) = self.0.lock() else {
            return Err(None);
        };
        let Some(record) = jobs.get_mut(id).and_then(Option::as_mut) else {
            return Err(None);
        };
        stopped_before_starting(record)
    }

    pub(super) fn stopped(&self, id: &str) -> bool {
        self.0
            .lock()
            .ok()
            .is_none_or(|jobs| jobs.get(id).and_then(Option::as_ref).is_none_or(stopped))
    }

    pub(super) fn start(self: Arc<Self>, native: NativeOwners, flow: Flow) -> Reply {
        let Ok(random) = storage::random::<8>() else {
            return start_error();
        };
        let id = format!("job_{}", storage::hex(&random));
        let Some(job) = flow.initial(id.clone()) else {
            return start_error();
        };
        {
            let Ok(mut jobs) = self.0.lock() else {
                return start_error();
            };
            let running = jobs
                .values()
                .filter_map(Option::as_ref)
                .filter(|job| job.finished_at.is_none());
            if let Some(record) = running
                .clone()
                .find(|record| record.job.provider == job.provider)
            {
                return super::no_store(response(
                    409,
                    json!({
                        "error":"A sign-in for this provider is already running.","code":"job_running",
                        "jobId":record.job.id
                    }),
                ));
            }
            if running.count() >= 3 {
                return error(
                    409,
                    "too_many_jobs",
                    "Too many sign-ins are running. Finish one first.",
                );
            }
            while jobs.len() >= ISSUED_LIMIT {
                let Some(index) = jobs
                    .values()
                    .position(|row| row.as_ref().is_none_or(|row| row.finished_at.is_some()))
                else {
                    return start_error();
                };
                jobs.shift_remove_index(index);
            }
            jobs.insert(
                id,
                Some(Record {
                    job: job.clone(),
                    started: false,
                    code_sent: false,
                    installing: false,
                    committed: false,
                    stop_requested: false,
                    finished_at: None,
                }),
            );
        }
        let initial = job.clone();
        native.events.publish(DashboardEvent::SigninJob {
            job: Box::new(job.clone()),
        });
        tokio::spawn(async move {
            self.run_flow(&native, flow, job).await;
        });
        super::no_store(response(202, json!({"job":initial})))
    }

    fn publish(&self, native: &NativeOwners, job: DashboardSignInJob) {
        self.observe(job.clone());
        native
            .events
            .publish(DashboardEvent::SigninJob { job: Box::new(job) });
    }

    async fn run_flow(
        self: Arc<Self>,
        native: &NativeOwners,
        mut flow: Flow,
        initial: DashboardSignInJob,
    ) {
        let id = initial.id.clone();
        let _turn = self.turn(&initial.provider).await;
        match self.begins(&id) {
            Ok(()) => {}
            Err(Some(job)) => {
                self.publish(native, job);
                return;
            }
            Err(None) => return,
        }
        let command = flow.prepare(&native.agents, &id).await;
        let (mut job, install) = match command {
            Ok(command) if !self.stopped(&id) => {
                self.dispatch(native, &flow, initial, command).await
            }
            Ok(_) => (failure(initial, ErrorCode::Timeout), false),
            Err(err) => (failure(initial, err), false),
        };
        if install && flow.sign_in_replaces_the_login() {
            self.replaced_by_the_sign_in(&id);
        }
        if install && self.begin_install(&id) {
            self.publish(native, job.clone());
            job = match flow.install(native, self.clone(), &id).await {
                Ok((result, remark)) => {
                    job.result = serde_json::from_value(result).ok();
                    job.remark = remark.map(|remark| SignInError {
                        code: remark.word().into(),
                        message: remark.message_on(&flow.computer_name()),
                    });
                    job.state = "succeeded".into();
                    job.verification = None;
                    job
                }
                Err(err) => failure(job, err),
            };
        }
        let unconfirmed = job
            .error
            .as_ref()
            .is_some_and(|error| error.code == ErrorCode::StillRunning.word());
        if job.state != "succeeded"
            && !unconfirmed
            && self.cancel_requested(&id)
            && !self.committed(&id)
        {
            job = cancelled(job);
        } else if install && job.state == "verifying" {
            job = failure(job, ErrorCode::Timeout);
        }
        if let Some(error) = &mut job.error
            && let Some(code) = ErrorCode::from_word(&error.code)
        {
            error.message = code.message_on(&flow.computer_name());
        }
        if let Some(at) = storage::iso(now()) {
            job.updated_at = at;
        }
        if install {
            let recovery = job
                .result
                .as_ref()
                .map(|result| json!({"accountId":result.account_id,"email":null,"plan":null}));
            let _ = journal(
                &native.agents,
                json!({
                    "action":"settle","jobId":id,"state":job.state,"result":recovery,
                    "error":job.error.as_ref().map(|err|err.code.as_str())
                }),
            )
            .await;
        }
        let succeeded = job.state == "succeeded";
        self.publish(native, job);
        if succeeded {
            native.changed();
        }
        flow.cleanup(&native.agents, id).await;
    }

    async fn dispatch(
        &self,
        native: &NativeOwners,
        flow: &Flow,
        initial: DashboardSignInJob,
        command: Value,
    ) -> (DashboardSignInJob, bool) {
        use futures_util::StreamExt;
        let request = json!({
            "computer":{"platform":"ubuntu","sshHost":null},
            "args":{"jobId":initial.id,"frontDoorPid":std::process::id(),"provider":initial.provider,
                "kind":initial.kind,"mode":initial.mode,"accountId":initial.account_id,
                "profileName":initial.profile_name,"platform":initial.platform,
                "allowedOrigins":flow.origins(),"timeoutMs":900000,"command":command},
            "deadlineMs":960000,"timeoutMs":965000,"maxBytes":1048576,"callId":initial.id
        });
        let reply = native
            .agents
            .call("lifecycle-signin", request.to_string().as_bytes())
            .await;
        let mut stream = reply.into_body().into_data_stream();
        let mut count = 0;
        while let Some(Ok(frame)) = stream.next().await {
            count += frame.len();
            if count > 1_048_576 {
                break;
            }
            let Ok(frame) = serde_json::from_slice::<Value>(&frame) else {
                break;
            };
            if frame["protocol"] != 1 || frame["id"] != initial.id {
                break;
            }
            match frame["type"].as_str() {
                Some("progress") => {
                    if self.stopped(&initial.id) {
                        continue;
                    }
                    if let Some(job) = incoming(&frame["data"], &initial)
                        && matches!(job.state.as_str(), "waiting" | "awaiting_code")
                    {
                        if self
                            .live(&job.id)
                            .flatten()
                            .is_some_and(|current| current.state == "verifying")
                        {
                            continue;
                        }
                        self.publish(native, job);
                    }
                }
                Some("result") => {
                    if let Some(terminal) = terminal(&frame["value"], &initial) {
                        return terminal;
                    }
                    if frame["value"]["conflict"].is_object() {
                        return (failure(initial, ErrorCode::StillRunning), false);
                    }
                    break;
                }
                Some("failure") if frame["failure"]["cause"] == "cancelled" => {
                    return (failure(initial, ErrorCode::WriteFailed), false);
                }
                Some("failure") if frame["failure"]["cause"] == "busy" => {
                    return (failure(initial, ErrorCode::StillRunning), false);
                }
                _ => break,
            }
        }
        let code = if self.cancel_requested(&initial.id) {
            ErrorCode::StillRunning
        } else {
            ErrorCode::WriteFailed
        };
        (failure(initial, code), false)
    }
}

fn start_error() -> Reply {
    error(500, "write_failed", "The change could not be saved safely.")
}

fn incoming(frame: &Value, expected: &DashboardSignInJob) -> Option<DashboardSignInJob> {
    let mut job: DashboardSignInJob = serde_json::from_value(frame["job"].clone()).ok()?;
    if job.id != expected.id
        || job.provider != expected.provider
        || job.kind != expected.kind
        || job.mode != expected.mode
        || job.account_id != expected.account_id
        || job.profile_name != expected.profile_name
        || job.platform != expected.platform
    {
        return None;
    }
    job.started_at = expected.started_at.clone();
    job.expires_at = expected.expires_at.clone();
    if let Some(verification) = &mut job.verification {
        verification.expires_at = Some(expected.expires_at.clone());
    }
    Some(job)
}

fn stopped_before_starting(record: &mut Record) -> Result<(), Option<DashboardSignInJob>> {
    if record.finished_at.is_some() {
        return Err(None);
    }
    if stopped(record) {
        return Err(Some(if record.stop_requested {
            cancelled(record.job.clone())
        } else {
            failure(record.job.clone(), ErrorCode::Timeout)
        }));
    }
    record.started = true;
    Ok(())
}

fn cancelled(mut job: DashboardSignInJob) -> DashboardSignInJob {
    job.state = "cancelled".into();
    job.error = None;
    job.verification = None;
    job
}

fn stopped(record: &Record) -> bool {
    record.finished_at.is_some()
        || !record.committed
            && (record.stop_requested
                || storage::timestamp(&record.job.expires_at).is_none_or(|end| end <= now()))
}

fn terminal(frame: &Value, expected: &DashboardSignInJob) -> Option<(DashboardSignInJob, bool)> {
    let install = match frame.get("installPending") {
        Some(value) => value.as_bool()?,
        None => false,
    };
    let job = incoming(frame, expected)?;
    let admitted = if install {
        job.state == "verifying"
    } else {
        finished(&job.state)
    };
    admitted.then_some((job, install))
}
fn failure(mut job: DashboardSignInJob, code: ErrorCode) -> DashboardSignInJob {
    job.state = if code == ErrorCode::Timeout {
        "expired"
    } else {
        "failed"
    }
    .into();
    job.verification = None;
    job.result = None;
    job.error = Some(SignInError {
        code: code.word().into(),
        message: code.message(),
    });
    job
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn lifecycle_signin_uses_the_agent_job_envelope_and_rejects_a_different_target() {
        let initial = Flow::Codex {
            name: "saved".into(),
            add: false,
            cli: "fixture-codex".into(),
        }
        .initial("job_0123456789abcdef".into())
        .unwrap();
        let mut progress = initial.clone();
        progress.state = "waiting".into();
        assert_eq!(
            incoming(&json!({"job":progress}), &initial).unwrap().state,
            "waiting"
        );
        assert!(terminal(&json!({"job":progress,"installPending":true}), &initial).is_none());
        let mut done = progress;
        done.state = "verifying".into();
        let (verified, installs) =
            terminal(&json!({"job":done,"installPending":true}), &initial).unwrap();
        assert!(installs);
        assert_eq!(verified.account_id, initial.account_id);
        done.account_id = Some("codex:other".into());
        assert!(terminal(&json!({"job":done,"installPending":true}), &initial).is_none());
    }

    #[cfg(target_os = "linux")]
    mod front_door {
        use super::super::*;
        use crate::public_auth::{DashboardEvents, HubCache};
        use std::time::Duration;

        const FAKE_AGENT: &str = r#"#!/bin/sh
here=$(dirname "$0")
if [ "$1" = --version ]; then
  echo '{"name":"aac-agent","version":"test1","protocol":1,"target":"x86_64-unknown-linux-gnu"}'
  exit
fi
IFS= read -r request
case $request in
*'"verb":"codex-signin"'*|*'"verb":"antigravity-signin"'*)
  call=$(printf '%s' "$request" | sed -n 's/.*"id":"\([^"]*\)","deadlineMs".*/\1/p')
  action=$(printf '%s' "$request" | sed -n 's/.*"action":"\([a-z]*\)".*/\1/p')
  echo "$action" >> "$here/codex-calls"
  answer="$here/codex-$action"
  [ -f "$answer" ] || exit 1
  if [ "$action" = install ] && [ -p "$here/install-asked" ]; then
    echo asked > "$here/install-asked"
    read -r released < "$here/hold-install"
  fi
  if [ "$action" = discard ] && [ -p "$here/hold-discard" ]; then
    read -r released < "$here/hold-discard"
    echo released >> "$here/codex-calls"
  fi
  if grep -q '^unsupported' "$answer"; then
    printf '{"type":"failure","protocol":1,"id":"%s","failure":{"cause":"refused","reason":null,"detail":"unsupported agent verb","retry":{"kind":"never"},"at":null}}\n' "$call"
    exit 1
  fi
  printf '{"type":"result","protocol":1,"id":"%s","value":%s}\n' "$call" "$(cat "$answer")"
  exit
  ;;
*'"verb":"signin-session"'*'"action":"get"'*|*'"verb":"signin-session"'*'"action":"cancel"'*)
  call=$(printf '%s' "$request" | sed -n 's/.*"id":"\([^"]*\)","deadlineMs".*/\1/p')
  action=$(printf '%s' "$request" | sed -n 's/.*"action":"\([a-z]*\)".*/\1/p')
  printf 'signin-session %s\n' "$action" >> "$here/journal-calls"
  answer="$here/journal-$action"
  if [ -f "$answer-refused" ]; then
    printf '{"type":"failure","protocol":1,"id":"%s","failure":{"cause":"%s","reason":null,"detail":"fixture","retry":{"kind":"never"},"at":null}}\n' "$call" "$(cat "$answer-refused")"
    exit 1
  fi
  if [ -f "$answer" ]; then
    printf '{"type":"result","protocol":1,"id":"%s","value":%s}\n' "$call" "$(cat "$answer")"
  else
    printf '{"type":"result","protocol":1,"id":"%s","value":{"action":"%s","job":null}}\n' "$call" "$action"
  fi
  exit
  ;;
*'"action":"start"'*) ;;
*) exit 1 ;;
esac
id=$(printf '%s' "$request" | sed -n 's/.*"jobId":"\(job_[0-9a-f]*\)".*/\1/p')
result() { printf '{"type":"result","protocol":1,"id":"%s","value":%s}\n' "$id" "$1"; }
word() { printf '%s' "$request" | sed -n "s/.*\"$1\":\"\([^\"]*\)\".*/\1/p"; }
account=null
case $request in *'"accountId":"'*) account="\"$(word accountId)\"" ;; esac
platform=ubuntu
case $request in *'"platform":"mac"'*) platform=mac ;; esac
job() {
  printf '{"job":{"id":"%s","provider":"%s","kind":"%s","mode":"%s","accountId":%s,"profileName":"%s","platform":"%s","state":"%s","verification":null,"result":null,"error":%s,"startedAt":"2026-12-23T00:00:00.000Z","updatedAt":"2026-12-23T00:00:00.000Z","expiresAt":"2026-12-23T00:15:00.000Z"},"installPending":%s}' "$id" "$(word provider)" "$(word kind)" "$(word mode)" "$account" "$(word profileName)" "$platform" "$1" "$2" "$3"
}
if [ -f "$here/start-refused" ]; then
  printf '{"type":"failure","protocol":1,"id":"%s","failure":{"cause":"%s","reason":null,"detail":"fixture","retry":{"kind":"never"},"at":null}}\n' "$id" "$(cat "$here/start-refused")"
  exit 1
fi
if [ -f "$here/running" ] && kill -0 "$(cat "$here/running")" 2>/dev/null; then
  result '{"conflict":{"code":"job_running","jobId":null}}'
  exit
fi
echo $$ > "$here/running"
if [ -f "$here/approved" ]; then
  result "$(job verifying null true)"
  exit
fi
printf '{"type":"progress","protocol":1,"id":"%s","data":%s}\n' "$id" "$(job waiting null false)"
IFS= read -r control
if [ -f "$here/succeeds-anyway" ]; then
  result "$(job verifying null true)"
  exit
fi
if [ -f "$here/silent" ]; then
  exec sleep 100000
fi
if [ -f "$here/unconfirmed" ]; then
  result "$(job failed '{"code":"still_running","message":"fixture"}' false)"
  exit
fi
printf '{"type":"failure","protocol":1,"id":"%s","failure":{"cause":"cancelled","reason":null,"detail":"fixture","retry":{"kind":"never"},"at":null}}\n' "$id"
exit 1
"#;

        struct FrontDoor {
            package: tempfile::TempDir,
            _root: tempfile::TempDir,
            native: NativeOwners,
            jobs: Arc<Jobs>,
            _owners: super::super::super::Jobs,
            events: tokio::sync::broadcast::Receiver<DashboardEvent>,
        }

        impl FrontDoor {
            fn open() -> Self {
                use std::os::unix::fs::PermissionsExt;
                let folder = tempfile::tempdir().unwrap();
                let root = folder.path().canonicalize().unwrap();
                std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
                let package = tempfile::tempdir().unwrap();
                let computers = json!({"ubuntu":{"label":"Ubuntu","os":"linux"},
                    "mac":{"label":"Mac","os":"mac","sshAlias":"fixture-mac.invalid"}})
                .to_string();
                let ssh = json!({"agentTransportSsh":{
                    "identityFile":root.join("fixture-key"),
                    "knownHostsFile":root.join("fixture-known-hosts")}});
                std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
                    .create(root.join("run"))
                    .unwrap();
                for (name, text) in [
                    ("fixture-key", "fixture identity".to_owned()),
                    ("fixture-known-hosts", "fixture host pin".to_owned()),
                    ("config.yaml", ssh.to_string()),
                ] {
                    let file = root.join(name);
                    std::fs::write(&file, text).unwrap();
                    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))
                        .unwrap();
                }
                let agent = package.path().join("fake-agent");
                aac_test_support::write_executable(&agent, FAKE_AGENT, 0o755).unwrap();
                let catalog = json!({"artifacts":[{
                    "target":"x86_64-unknown-linux-gnu","version":"test1","file":"fake-agent",
                    "sha256":aac_core::sha256_hex(FAKE_AGENT.as_bytes())
                }]});
                for (file, text) in [
                    (root.join("computers.json"), computers.clone()),
                    (
                        package.path().join("web-dashboard/public/computers.json"),
                        computers,
                    ),
                    (
                        package.path().join("config/agent-artifacts.json"),
                        catalog.to_string(),
                    ),
                ] {
                    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                    std::fs::write(&file, text).unwrap();
                }
                let (sender, events) = tokio::sync::broadcast::channel(64);
                let agents = Agents::with_default(root.clone(), true)
                    .with_fixture_package(package.path().to_path_buf());
                let (native, owners) = NativeOwners::start(
                    root,
                    super::super::super::Groups {
                        writes: true,
                        lifecycle: true,
                        ..Default::default()
                    },
                    HubCache::default(),
                    DashboardEvents(sender),
                    Default::default(),
                    Arc::new(agents),
                )
                .unwrap();
                let jobs = native.lifecycle_jobs.clone().unwrap();
                Self {
                    package,
                    _root: folder,
                    native,
                    jobs,
                    _owners: owners,
                    events,
                }
            }

            async fn start(&self) -> String {
                self.start_flow(Flow::Codex {
                    name: "fixture".into(),
                    add: true,
                    cli: "/fixture/codex".into(),
                })
                .await
            }

            fn antigravity_flow(&self) -> Flow {
                Flow::Antigravity(Box::new(
                    super::super::super::lifecycle_antigravity::SignIn::on_this_computer(
                        "fixture",
                        self.native.agents.root(),
                    ),
                ))
            }

            async fn muse_flow(&self) -> Flow {
                use std::os::unix::fs::PermissionsExt;
                let root = self.native.agents.root().to_owned();
                let file = root.join("account-usage-sources.json");
                let sources = json!({"version":1,"sources":[
                    {"provider":"muse","platform":"mac","sshHost":"fixture-mac.invalid"}]});
                std::fs::write(&file, sources.to_string()).unwrap();
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
                let found = crate::account_usage::producer::recheck::lookup(root, "muse:usage")
                    .await
                    .unwrap()
                    .unwrap();
                Flow::Muse {
                    source: Box::new(found.source),
                    alias: "fixture-mac.invalid".into(),
                    home_id: None,
                }
            }

            fn codex_instance_flow(&self) -> Flow {
                Flow::CodexInstance(Box::new(
                    super::super::super::lifecycle_codex_instance::Instance::on_this_computer(
                        "fixture",
                        self.native.agents.root().to_owned(),
                    ),
                ))
            }

            async fn start_flow(&self, flow: Flow) -> String {
                let reply = self.jobs.clone().start(self.native.clone(), flow);
                assert_eq!(reply.status(), 202);
                let bytes = axum::body::to_bytes(reply.into_body(), 65_536)
                    .await
                    .unwrap();
                serde_json::from_slice::<Value>(&bytes).unwrap()["job"]["id"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            }

            async fn cancel(&self, id: &str) -> (String, Option<String>) {
                let reply = self.jobs.cancel(&self.native, id.to_owned(), true).await;
                assert_eq!(reply.status(), 200);
                let bytes = axum::body::to_bytes(reply.into_body(), 65_536)
                    .await
                    .unwrap();
                let job: DashboardSignInJob = serde_json::from_slice(&bytes).unwrap();
                (job.state, job.error.map(|error| error.code))
            }

            fn journal_answers(&self, action: &str, value: Value) {
                std::fs::write(
                    self.package.path().join(format!("journal-{action}")),
                    value.to_string(),
                )
                .unwrap();
            }

            fn journal_is_busy_for(&self, action: &str) {
                std::fs::write(
                    self.package
                        .path()
                        .join(format!("journal-{action}-refused")),
                    "busy",
                )
                .unwrap();
            }

            fn journal_calls(&self) -> Vec<String> {
                std::fs::read_to_string(self.package.path().join("journal-calls"))
                    .unwrap_or_default()
                    .lines()
                    .map(str::to_owned)
                    .collect()
            }

            async fn cancel_reply(&self, id: &str) -> (u16, Value) {
                let reply = self.jobs.cancel(&self.native, id.to_owned(), true).await;
                let status = reply.status().as_u16();
                let bytes = axum::body::to_bytes(reply.into_body(), 65_536)
                    .await
                    .unwrap();
                (status, serde_json::from_slice(&bytes).unwrap())
            }

            async fn cancel_and_words(&self, id: &str) -> (String, String, String) {
                let reply = self.jobs.cancel(&self.native, id.to_owned(), true).await;
                assert_eq!(reply.status(), 200);
                let bytes = axum::body::to_bytes(reply.into_body(), 65_536)
                    .await
                    .unwrap();
                let job: DashboardSignInJob = serde_json::from_slice(&bytes).unwrap();
                match job.error {
                    Some(error) => (job.state, error.code, error.message),
                    None => (job.state, String::new(), String::new()),
                }
            }

            async fn next(&mut self, id: &str) -> (String, Option<String>) {
                loop {
                    let event = tokio::time::timeout(Duration::from_secs(60), self.events.recv())
                        .await
                        .expect("sign-in event")
                        .unwrap();
                    if let DashboardEvent::SigninJob { job } = event
                        && job.id == id
                        && job.state != "starting"
                    {
                        return (job.state, job.error.map(|error| error.code));
                    }
                }
            }
        }

        struct SavedAntigravityLogin {
            root: std::path::PathBuf,
        }

        impl SavedAntigravityLogin {
            fn renewed(&self) -> String {
                let login = json!({"auth_method":"consumer","token":{"access_token":"a",
                    "refresh_token":"new","token_type":"Bearer","expiry":"2099-01-01T00:00:00Z"}});
                json!({"status":"ok","email":"fixture@example.test","subject":"1234",
                    "verifiedAt":storage::iso(now()).unwrap(),
                    "credential":base64::Engine::encode(
                        &base64::engine::general_purpose::STANDARD, login.to_string())})
                .to_string()
            }

            fn revision(&self) -> i64 {
                super::super::super::lifecycle_antigravity::current(&self.root)
                    .unwrap()
                    .0["revision"]
                    .as_i64()
                    .unwrap()
            }
        }

        impl FrontDoor {
            fn save_an_antigravity_login(&self) -> SavedAntigravityLogin {
                use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
                let root = self.native.agents.root().to_owned();
                let identity = json!({"email":"fixture@example.test","subject":"1234",
                    "verifiedAt":"2026-12-01T00:00:00.000Z","source":"provider-userinfo"});
                let key = crate::antigravity_runtime::LiveIdentity::from_value(&identity)
                    .unwrap()
                    .identity_key();
                let login = "{}";
                let fingerprint = aac_core::sha256_hex(login.as_bytes());
                let registry = json!({"version":1,"revision":1,"active":null,"transaction":null,
                    "profiles":[{"id":"fixture","email":"fixture@example.test","identityKey":key,
                        "credential":{"fingerprint":fingerprint,
                            "format":"antigravity-consumer-json","identity":identity,
                            "savedAt":"2026-12-01T00:00:00.000Z"}}]});
                for (file, text) in [
                    (
                        format!(
                            "antigravity-instances/fixture/ubuntu/credential-{fingerprint}.bin"
                        ),
                        login.to_owned(),
                    ),
                    (
                        "antigravity-profiles/registry-000000000001.json".to_owned(),
                        registry.to_string(),
                    ),
                ] {
                    let file = root.join(file);
                    std::fs::DirBuilder::new()
                        .recursive(true)
                        .mode(0o700)
                        .create(file.parent().unwrap())
                        .unwrap();
                    std::fs::write(&file, text).unwrap();
                    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))
                        .unwrap();
                }
                SavedAntigravityLogin { root }
            }

            fn run_out_of_time(&self, id: &str) {
                let mut jobs = self.jobs.0.lock().unwrap();
                let record = jobs.get_mut(id).and_then(Option::as_mut).unwrap();
                record.job.expires_at = "2000-01-01T00:00:00.000Z".into();
            }

            async fn ended(&mut self, id: &str) -> (String, Option<String>) {
                loop {
                    let job = self.next(id).await;
                    if job.0 != "verifying" {
                        return job;
                    }
                }
            }
        }

        const STILL_RUNNING: (&str, Option<&str>) = ("failed", Some("still_running"));
        const CANCELLED: (&str, Option<&str>) = ("cancelled", None);

        fn state(job: &(String, Option<String>)) -> (&str, Option<&str>) {
            (&job.0, job.1.as_deref())
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn a_sign_in_started_right_after_a_cancel_waits_for_the_first_end() {
            let mut door = FrontDoor::open();
            std::fs::write(door.package.path().join("silent"), "").unwrap();
            let first = door.start().await;
            assert_eq!(door.next(&first).await, ("waiting".into(), None));
            assert_eq!(state(&door.cancel(&first).await), STILL_RUNNING);
            std::fs::remove_file(door.package.path().join("silent")).unwrap();
            let second = door.start().await;
            assert_eq!(door.next(&second).await, ("waiting".into(), None));
            door.cancel(&second).await;
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn a_sign_in_cancelled_before_its_turn_is_ended_at_once_and_never_prepares() {
            let door = FrontDoor::open();
            let package = door.package.path().to_owned();
            let turn = door.jobs.turn("codex").await.expect("the provider turn");
            let id = door.start_flow(door.codex_instance_flow()).await;

            let answer = door.cancel(&id).await;

            assert_eq!(
                state(&answer),
                CANCELLED,
                "a cancel of a waiting sign-in is answered at once"
            );
            drop(turn);
            drop(
                door.jobs
                    .turn("codex")
                    .await
                    .expect("the turn is given back"),
            );
            assert!(
                !package.join("codex-calls").exists(),
                "a sign-in ended before its turn never starts a program"
            );
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn a_sign_in_first_heard_of_as_waiting_is_asked_to_stop_not_called_cancelled() {
            let door = FrontDoor::open();
            std::fs::write(door.package.path().join("silent"), "").unwrap();
            let id = "job_0000000000000000".to_string();
            let mut job = door
                .codex_instance_flow()
                .initial(id.clone())
                .expect("a starting job");
            job.state = "waiting".into();
            door.jobs.observe(job);

            let answer = door.cancel(&id).await;

            assert_eq!(
                state(&answer),
                STILL_RUNNING,
                "a sign-in past starting has a program to stop, so it is not ended here"
            );
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn a_cancel_answers_what_the_stop_has_shown() {
            for (tool, expected) in [
                ("confirmed", CANCELLED),
                ("unconfirmed", STILL_RUNNING),
                ("silent", STILL_RUNNING),
            ] {
                let mut door = FrontDoor::open();
                std::fs::write(door.package.path().join(tool), "").unwrap();
                let id = door.start().await;
                assert_eq!(door.next(&id).await, ("waiting".into(), None));
                let (one, two) = tokio::join!(door.cancel(&id), door.cancel(&id));
                assert_eq!(state(&one), expected, "{tool}");
                assert_eq!(state(&two), expected, "{tool}, a second cancel");
                assert_eq!(state(&door.next(&id).await), expected, "{tool}, the event");
            }
        }

        fn journal_job(id: &str, state: &str) -> Value {
            json!({
                "id": id, "provider": "antigravity", "kind": "supervised-cli",
                "mode": "signin-again", "accountId": null, "profileName": "fixture",
                "platform": "ubuntu", "state": state, "verification": null, "result": null,
                "error": null, "startedAt": "2026-12-23T00:00:00.000Z",
                "updatedAt": "2026-12-23T00:00:00.000Z", "expiresAt": "2026-12-23T00:15:00.000Z"
            })
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn a_cancel_of_a_sign_in_this_dashboard_does_not_hold_is_asked_of_the_journal() {
            let door = FrontDoor::open();
            let id = "job_0000000000000001";
            door.journal_answers(
                "get",
                json!({"action":"get","job":journal_job(id, "waiting")}),
            );
            door.journal_answers(
                "cancel",
                json!({"action":"cancel","job":journal_job(id, "cancelled")}),
            );

            let (status, job) = door.cancel_reply(id).await;

            assert_eq!(status, 200, "{job}");
            assert_eq!(job["state"], "cancelled", "{job}");
            assert_eq!(job["id"], id, "{job}");
            assert_eq!(
                door.journal_calls(),
                ["signin-session get", "signin-session cancel"],
                "the cancel's own answer is used, so no third read is needed"
            );
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn a_cancel_the_journal_is_too_busy_for_asks_to_try_again() {
            for action in ["get", "cancel"] {
                let door = FrontDoor::open();
                let id = "job_0000000000000001";
                door.journal_answers("get", json!({"job": journal_job(id, "waiting")}));
                door.journal_is_busy_for(action);

                let (status, body) = door.cancel_reply(id).await;

                assert_eq!(status, 503, "{action}: {body}");
                assert_eq!(body["code"], "signin_busy", "{action}: {body}");
            }
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn a_cancel_of_a_sign_in_the_journal_does_not_know_is_unknown() {
            let door = FrontDoor::open();

            let (status, body) = door.cancel_reply("job_0000000000000002").await;

            assert_eq!(status, 404, "{body}");
            assert_eq!(body["code"], "unknown_job", "{body}");
            assert_eq!(door.journal_calls(), ["signin-session get"], "{body}");
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn a_cancel_of_a_sign_in_this_dashboard_holds_never_asks_the_journal() {
            let mut door = FrontDoor::open();
            std::fs::write(door.package.path().join("confirmed"), "").unwrap();
            let id = door.start().await;
            assert_eq!(door.next(&id).await, ("waiting".into(), None));

            assert_eq!(state(&door.cancel(&id).await), CANCELLED);
            assert!(
                door.journal_calls().is_empty(),
                "a sign-in held here is stopped here"
            );
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn a_cancel_of_a_sign_in_that_has_ended_answers_its_end() {
            let door = FrontDoor::open();
            let id = "job_0000000000000003";
            let mut ended = door
                .codex_instance_flow()
                .initial(id.to_owned())
                .expect("a starting job");
            ended.state = "cancelled".into();
            door.jobs.observe(ended);

            assert_eq!(state(&door.cancel(id).await), CANCELLED);
            assert!(
                door.journal_calls().is_empty(),
                "an ended sign-in has nothing to ask"
            );
        }

        const PREPARED: &str = r#"{"status":"ok","argv":["/bin/sh","-c","true"]}"#;

        #[tokio::test(flavor = "multi_thread")]
        async fn a_login_on_its_own_computer_is_installed_and_then_read_again() {
            let mut door = FrontDoor::open();
            let package = door.package.path().to_owned();
            std::fs::write(package.join("approved"), "").unwrap();
            std::fs::write(package.join("codex-prepare"), PREPARED).unwrap();
            std::fs::write(
                package.join("codex-install"),
                r#"{"status":"ok","email":"fixture@example.test","plan":"pro"}"#,
            )
            .unwrap();
            std::fs::write(package.join("codex-discard"), r#"{"status":"ok"}"#).unwrap();

            let id = door.start_flow(door.codex_instance_flow()).await;

            assert_eq!(door.next(&id).await, ("verifying".into(), None));
            assert_eq!(door.ended(&id).await, ("succeeded".into(), None));
            assert!(matches!(
                door.events.recv().await.unwrap(),
                DashboardEvent::AccountsChanged {}
            ));
            drop(door.jobs.turn("codex").await);
            assert_eq!(
                std::fs::read_to_string(package.join("codex-calls")).unwrap(),
                "prepare\ninstall\ndiscard\n"
            );
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn a_cancel_is_answered_while_the_staged_login_is_still_being_discarded() {
            for (held, expected_calls) in [
                (true, "prepare\ndiscard\nreleased\n"),
                (false, "prepare\ndiscard\n"),
            ] {
                let mut door = FrontDoor::open();
                let package = door.package.path().to_owned();
                std::fs::write(package.join("confirmed"), "").unwrap();
                std::fs::write(package.join("codex-prepare"), PREPARED).unwrap();
                std::fs::write(package.join("codex-discard"), r#"{"status":"ok"}"#).unwrap();
                let hold = package.join("hold-discard");
                if held {
                    let made = std::process::Command::new("/usr/bin/mkfifo")
                        .arg(&hold)
                        .status()
                        .unwrap();
                    assert!(made.success());
                }
                let id = door.start_flow(door.codex_instance_flow()).await;
                assert_eq!(door.next(&id).await, ("waiting".into(), None));

                let answer = door.cancel(&id).await;

                assert_eq!(state(&answer), CANCELLED, "held {held}");
                if held {
                    tokio::task::spawn_blocking(move || std::fs::write(hold, "go\n"))
                        .await
                        .unwrap()
                        .unwrap();
                }
                drop(door.jobs.turn("codex").await);
                assert_eq!(
                    std::fs::read_to_string(package.join("codex-calls")).unwrap(),
                    expected_calls
                );
            }
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn a_login_computer_that_cannot_take_the_sign_in_is_named() {
            for (step, answer, expected) in [
                ("prepare", None, "computer_unreachable"),
                ("prepare", Some("unsupported"), "agent_outdated"),
                (
                    "prepare",
                    Some(r#"{"status":"refused","code":"codex_missing"}"#),
                    "codex_missing",
                ),
                (
                    "install",
                    Some(r#"{"status":"refused","code":"identity_mismatch"}"#),
                    "identity_mismatch",
                ),
                ("install", None, "install_unconfirmed"),
            ] {
                let mut door = FrontDoor::open();
                let package = door.package.path().to_owned();
                std::fs::write(package.join("approved"), "").unwrap();
                std::fs::write(package.join("codex-prepare"), PREPARED).unwrap();
                let file = package.join(format!("codex-{step}"));
                match answer {
                    Some(answer) => std::fs::write(file, answer).unwrap(),
                    None => {
                        let _ = std::fs::remove_file(file);
                    }
                }

                let id = door.start_flow(door.codex_instance_flow()).await;

                assert_eq!(
                    door.ended(&id).await,
                    ("failed".into(), Some(expected.into())),
                    "{step} {answer:?}"
                );
            }
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn a_cancel_as_muses_own_tool_finishes_says_what_the_tool_holds() {
            let mut door = FrontDoor::open();
            std::fs::write(door.package.path().join("succeeds-anyway"), "").unwrap();
            let flow = door.muse_flow().await;
            let id = door.start_flow(flow).await;
            assert_eq!(door.next(&id).await, ("waiting".into(), None));

            let (state, code, message) = door.cancel_and_words(&id).await;

            assert_eq!(
                (state.as_str(), code.as_str()),
                ("failed", "sign_in_unconfirmed"),
                "{message}"
            );
            assert!(
                message.contains("has replaced the login on fixture-mac.invalid"),
                "the tool holds the new login: {message}"
            );
            assert!(
                message.contains("could not confirm whose it is"),
                "AAC could not confirm whose it is: {message}"
            );
            assert!(
                !message.contains("Nothing was changed"),
                "nothing was changed is untrue here: {message}"
            );
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn time_running_out_while_saving_keeps_a_renewal() {
            let mut door = FrontDoor::open();
            let package = door.package.path().to_owned();
            let saved = door.save_an_antigravity_login();
            std::fs::write(package.join("approved"), "").unwrap();
            std::fs::write(package.join("codex-prepare"), PREPARED).unwrap();
            std::fs::write(package.join("codex-install"), saved.renewed()).unwrap();
            std::fs::write(package.join("codex-discard"), r#"{"status":"ok"}"#).unwrap();
            for name in ["install-asked", "hold-install"] {
                let made = std::process::Command::new("/usr/bin/mkfifo")
                    .arg(package.join(name))
                    .status()
                    .unwrap();
                assert!(made.success());
            }
            let id = door.start_flow(door.antigravity_flow()).await;
            let asked = tokio::net::unix::pipe::OpenOptions::new()
                .read_write(true)
                .open_receiver(package.join("install-asked"))
                .unwrap();
            assert_eq!(door.next(&id).await, ("verifying".into(), None));
            tokio::time::timeout(Duration::from_secs(60), asked.readable())
                .await
                .expect("the install request")
                .unwrap();

            door.run_out_of_time(&id);
            let release = package.join("hold-install");
            tokio::task::spawn_blocking(move || std::fs::write(release, "go\n"))
                .await
                .unwrap()
                .unwrap();

            assert_eq!(door.ended(&id).await, ("succeeded".into(), None));
            assert_eq!(saved.revision(), 2);
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn an_antigravity_computer_that_cannot_take_the_sign_in_is_named() {
            for (answer, expected) in [
                (None, "computer_unreachable"),
                (Some("unsupported"), "agent_outdated"),
                (
                    Some(r#"{"status":"refused","code":"agy_missing"}"#),
                    "agy_missing",
                ),
            ] {
                let mut door = FrontDoor::open();
                if let Some(answer) = answer {
                    std::fs::write(door.package.path().join("codex-prepare"), answer).unwrap();
                }

                let id = door.start_flow(door.antigravity_flow()).await;

                assert_eq!(
                    door.ended(&id).await,
                    ("failed".into(), Some(expected.into())),
                    "{answer:?}"
                );
            }
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn a_second_codex_sign_in_is_refused_while_one_waits() {
            let mut door = FrontDoor::open();
            std::fs::write(door.package.path().join("codex-prepare"), PREPARED).unwrap();
            let first = door.start_flow(door.codex_instance_flow()).await;
            assert_eq!(door.next(&first).await, ("waiting".into(), None));

            let second = door
                .jobs
                .clone()
                .start(door.native.clone(), door.codex_instance_flow());

            assert_eq!(second.status(), 409);
            door.cancel(&first).await;
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn a_tool_of_an_earlier_dashboard_is_named_as_still_running() {
            let mut door = FrontDoor::open();
            std::fs::write(
                door.package.path().join("running"),
                std::process::id().to_string(),
            )
            .unwrap();
            let id = door.start().await;
            assert_eq!(
                door.next(&id).await,
                ("failed".into(), Some("still_running".into()))
            );
        }

        async fn r3_start_refused_as(cause: &str) -> Option<String> {
            let mut door = FrontDoor::open();
            std::fs::write(door.package.path().join("start-refused"), cause).unwrap();
            let id = door.start().await;
            let (state, code) = door.next(&id).await;
            assert_eq!(state, "failed");
            code
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn r3_a_start_beside_a_held_job_asks_to_try_again() {
            assert_eq!(
                r3_start_refused_as("busy").await.as_deref(),
                Some("still_running")
            );
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn r3_neighbour_a_start_that_could_not_be_written_says_so() {
            assert_eq!(
                r3_start_refused_as("not_writable").await.as_deref(),
                Some("write_failed")
            );
        }

        async fn r3_get(prepare: impl FnOnce(&FrontDoor)) -> (u16, Value) {
            let door = FrontDoor::open();
            prepare(&door);
            let mut request = Request::builder()
                .method(Method::GET)
                .body(axum::body::Body::empty())
                .unwrap();
            request
                .extensions_mut()
                .insert(DashboardAccess::test_browser());
            let reply = door
                .jobs
                .clone()
                .handle(&door.native, Action::Get, "job_0123456789abcdef", request)
                .await;
            let status = reply.status().as_u16();
            let bytes = axum::body::to_bytes(reply.into_body(), 65_536)
                .await
                .unwrap();
            let value: Value = serde_json::from_slice(&bytes).unwrap();
            println!(
                "R3DATA front door get: {status} {} {}",
                value["state"], value["error"]
            );
            (status, value)
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn r3_a_job_the_journal_calls_busy_is_not_shown_as_restarted() {
            let (status, value) = r3_get(|door| door.journal_is_busy_for("get")).await;
            assert_eq!((status, value["code"].as_str()), (503, Some("signin_busy")));
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn r3_neighbour_a_job_the_journal_answers_is_shown_as_it_is() {
            let (status, value) = r3_get(|door| {
                door.journal_answers(
                    "get",
                    json!({"job": journal_job("job_0123456789abcdef", "succeeded")}),
                );
            })
            .await;
            assert_eq!((status, value["state"].as_str()), (200, Some("succeeded")));
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn r3_neighbour_a_job_the_journal_no_longer_holds_is_unknown() {
            let (status, value) =
                r3_get(|door| door.journal_answers("get", json!({"job": null}))).await;
            assert_eq!((status, value["code"].as_str()), (404, Some("unknown_job")));
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn r3_neighbour_a_job_the_journal_never_had_is_restarted() {
            let placeholder = restarted_placeholder("job_0123456789abcdef", None);
            let (status, value) =
                r3_get(|door| door.journal_answers("get", json!({"job": placeholder}))).await;
            assert_eq!(
                (status, value["error"]["code"].as_str()),
                (200, Some("server_restarted"))
            );
        }
    }
}
