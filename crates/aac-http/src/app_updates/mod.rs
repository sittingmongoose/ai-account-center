//! App-update job API for the guarded HTTP routes. One job fans out over L5.
mod lease;
mod rows;
mod storage;

use crate::agent_transport::Selector;
#[cfg(unix)]
use crate::feed::Feeds;
use crate::public_auth::{AppUpdateHostProgress, AppUpdateProgress, DashboardEvent};
use aac_core::Cause;
use aac_protocol::{
    APP_UPDATE_ADMISSION, APP_UPDATE_ADMIT, APP_UPDATE_HOST_TIMEOUT_MS, Event, MAX_FRAME_BYTES,
};
use aac_transport::{CallOptions, CancellationToken};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{Arc, LazyLock},
    time::Duration,
};
use tokio::{
    sync::{Mutex, mpsc},
    task::JoinSet,
    time::Instant,
};

use aac_providers::RETIRED_APP_UPDATE;

#[derive(Clone, Copy)]
struct Host {
    id: &'static str,
    os: &'static str,
    alias: Option<&'static str>,
    legacy: bool,
}

static TABLE: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../../web-dashboard/public/computers.json"
    ))
    .expect("packaged computer table")
});
static LEGACY: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../../config/tables/hosts.json"))
        .expect("packaged legacy hosts")
});

fn hosts() -> impl Iterator<Item = Host> {
    hosts_at(crate::dashboard_host::this_computer())
}

fn hosts_at(here: Option<&'static str>) -> impl Iterator<Item = Host> {
    TABLE
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(move |(id, row)| {
            let native = row["os"].as_str()?;
            Some(Host {
                id,
                os: if native == "linux" { "ubuntu" } else { native },
                alias: crate::dashboard_host::route_from(here, id, row["sshAlias"].as_str()),
                legacy: LEGACY["legacyStorageHosts"]
                    .as_array()
                    .is_some_and(|rows| rows.iter().any(|row| row == id)),
            })
        })
}

fn expected_results() -> usize {
    hosts().count() * rows::app_ids().count()
}

fn start_failed() -> AppUpdateReply {
    reply(500, json!({"error":"App updates could not start safely."}))
}

fn retry_scope(job: &Job) -> Option<Map<String, Value>> {
    let mut scope = Map::new();
    for host in hosts() {
        let apps: Vec<&str> = rows::app_ids()
            .filter(|app| {
                job.results.iter().any(|row| {
                    row["platform"] == host.id
                        && row["appId"] == *app
                        && matches!(
                            row["status"].as_str(),
                            Some("failed" | "restart_failed" | "unknown")
                        )
                })
            })
            .collect();
        if !apps.is_empty() {
            scope.insert(host.id.to_owned(), json!(apps));
        }
    }
    (!scope.is_empty()).then_some(scope)
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Job {
    id: String,
    state: String,
    started_at: String,
    finished_at: Option<String>,
    active_platform: Option<String>,
    hosts: Option<Map<String, Value>>,
    cancel_requested: bool,
    results: Vec<Value>,
    expected_results: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scope: Option<Map<String, Value>>,
    #[serde(skip)]
    newer_agents: HashSet<&'static str>,
    #[serde(skip)]
    vibe_agents: HashSet<&'static str>,
}

const SINCE_RELEASE_77: [&str; 1] = ["grok-build"];
const SINCE_RELEASE_80: [&str; 1] = ["mistral-vibe"];
const RETIRED_SINCE_RELEASE_77: [&str; 1] = ["cursor-cli"];
const ANTIGRAVITY_CLI: &str = "antigravity-cli";

impl Job {
    fn new(id: String, now: String) -> Self {
        Self {
            id,
            state: "running".into(),
            started_at: now,
            finished_at: None,
            active_platform: None,
            hosts: Some(
                hosts()
                    .map(|host| (host.id.to_owned(), host_progress("waiting")))
                    .collect(),
            ),
            cancel_requested: false,
            results: vec![],
            expected_results: Some(expected_results()),
            scope: None,
            newer_agents: HashSet::new(),
            vibe_agents: HashSet::new(),
        }
    }

    fn retry(id: String, now: String, scope: Map<String, Value>) -> Self {
        let expected = scope
            .values()
            .filter_map(Value::as_array)
            .map(Vec::len)
            .sum();
        Self {
            id,
            state: "running".into(),
            started_at: now,
            finished_at: None,
            active_platform: None,
            hosts: Some(
                scope
                    .keys()
                    .map(|host| (host.clone(), host_progress("waiting")))
                    .collect(),
            ),
            cancel_requested: false,
            results: vec![],
            expected_results: Some(expected),
            scope: Some(scope),
            newer_agents: HashSet::new(),
            vibe_agents: HashSet::new(),
        }
    }

    fn apps(&self, host: Host) -> Vec<&'static str> {
        rows::app_ids().filter(|app| self.owns(host, app)).collect()
    }

    fn owns(&self, host: Host, app: &str) -> bool {
        let Some(scope) = &self.scope else {
            return true;
        };
        scope
            .get(host.id)
            .and_then(Value::as_array)
            .is_some_and(|apps| apps.iter().any(|saved| saved.as_str() == Some(app)))
    }

    fn in_scope(&self, host: Host) -> bool {
        self.scope
            .as_ref()
            .is_none_or(|scope| scope.contains_key(host.id))
    }

    fn running(&self) -> bool {
        self.state == "running"
    }

    fn owned_host(&mut self, host: Host) -> Option<&mut Value> {
        self.hosts.as_mut()?.get_mut(host.id)
    }

    fn refresh_active(&mut self) {
        self.active_platform = hosts()
            .find(|host| {
                self.hosts
                    .as_ref()
                    .and_then(|map| map.get(host.id))
                    .is_some_and(|state| state["state"] == "running")
            })
            .map(|host| host.id.to_owned());
    }

    fn has(&self, host: Host, app: &str) -> Option<usize> {
        self.results
            .iter()
            .position(|row| row["platform"] == host.id && row["appId"] == app)
    }

    fn fill(&mut self, host: Host, status: &str, code: &str) {
        for app in self.apps(host) {
            if self.has(host, app).is_none() {
                self.results.push(rows::blank(host, app, status, code));
            }
        }
    }

    fn event(&mut self, host: Host, data: &Value) {
        match data["event"].as_str() {
            Some("app") => {
                let id = &data["appId"];
                let phase = data["phase"].as_str();
                if !(id.is_null()
                    || id
                        .as_str()
                        .is_some_and(|app| rows::app_known(app) && self.owns(host, app)))
                    || !matches!(phase, Some("checking" | "updating" | "downloading"))
                {
                    return;
                }
                if id
                    .as_str()
                    .is_some_and(|app| SINCE_RELEASE_77.contains(&app))
                {
                    self.newer_agents.insert(host.id);
                }
                if id
                    .as_str()
                    .is_some_and(|app| SINCE_RELEASE_80.contains(&app))
                {
                    self.newer_agents.insert(host.id);
                    self.vibe_agents.insert(host.id);
                }
                if let Some(state) = self.owned_host(host) {
                    if state["currentApp"] != *id || state["phase"] != data["phase"] {
                        state["phaseSince"] = json!(clock());
                    }
                    state["currentApp"] = id.clone();
                    state["phase"] = data["phase"].clone();
                }
            }
            Some("result") => {
                let row = &data["result"];
                let Some(app) = row["appId"]
                    .as_str()
                    .filter(|app| rows::recorded_app(app))
                    .filter(|app| {
                        self.owns(host, app) || (*app == RETIRED_APP_UPDATE && self.in_scope(host))
                    })
                else {
                    return;
                };
                if self.has(host, app).is_none() {
                    let normalized = rows::normalize(host, app, row);
                    if app == RETIRED_APP_UPDATE && normalized.is_none() {
                        return;
                    }
                    self.results.push(
                        normalized
                            .unwrap_or_else(|| rows::blank(host, app, "failed", "helper_invalid")),
                    );
                    if let Some(state) = self.owned_host(host)
                        && state["currentApp"] == app
                    {
                        state["currentApp"] = Value::Null;
                    }
                }
            }
            _ => {}
        }
    }

    fn has_newer_agent(&self, host: Host, terminal: Option<&Event>) -> bool {
        self.newer_agents.contains(host.id)
            || matches!(terminal, Some(Event::Result { value, .. }) if value["supportsGrokBuild"] == true || value["supportsMistralVibe"] == true)
    }

    fn has_vibe_agent(&self, host: Host, terminal: Option<&Event>) -> bool {
        self.vibe_agents.contains(host.id)
            || matches!(terminal, Some(Event::Result { value, .. }) if value["supportsMistralVibe"] == true)
    }

    fn finish_host(
        &mut self,
        host: Host,
        terminal: Option<&Event>,
        timeout: bool,
        older_grok: bool,
        older_vibe: bool,
    ) {
        let older_grok = older_grok && !self.has_newer_agent(host, terminal);
        let older_vibe = older_vibe && !self.has_vibe_agent(host, terminal);
        match terminal {
            Some(Event::Result { value, .. }) if value["fallback"] == "python" => {
                self.fill(host, "failed", "host_unavailable")
            }
            Some(Event::Result { value, .. }) => {
                let legacy = self.in_scope(host).then_some(RETIRED_APP_UPDATE);
                for app in self.apps(host).into_iter().chain(legacy) {
                    let mut candidates = value["results"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|row| row["appId"] == app);
                    let row = candidates.next().filter(|_| candidates.next().is_none());
                    let valid = row.and_then(|row| rows::normalize(host, app, row));
                    if let Some(index) = self.has(host, app) {
                        if let Some(valid) = valid
                            && !row.is_some_and(|row| {
                                row["status"] == "unknown"
                                    && matches!(
                                        row["messageCode"].as_str(),
                                        Some("host_timeout" | "task_failed")
                                    )
                            })
                        {
                            self.results[index] = valid;
                        }
                    } else if app == RETIRED_APP_UPDATE {
                        self.results.extend(valid);
                    } else {
                        let code = if (older_grok && SINCE_RELEASE_77.contains(&app))
                            || (older_vibe && SINCE_RELEASE_80.contains(&app))
                        {
                            "agent_update_required"
                        } else {
                            "helper_invalid"
                        };
                        self.results
                            .push(valid.unwrap_or_else(|| rows::blank(host, app, "failed", code)));
                    }
                }
            }
            Some(Event::Failure { failure, .. }) if failure.cause == aac_core::Cause::Busy => {
                self.fill(host, "failed", "busy")
            }
            Some(Event::Failure { failure, .. }) if failure.cause == aac_core::Cause::Timeout => {
                self.fill(host, "unknown", "host_timeout")
            }
            _ => self.fill(
                host,
                "unknown",
                if timeout {
                    "host_timeout"
                } else {
                    "host_unknown"
                },
            ),
        }
        self.host_done(host);
    }

    fn finish_call(&mut self, host: Host, call: &HostCall, older_grok: bool, older_vibe: bool) {
        let newer = self.has_newer_agent(host, call.event());
        let vibe_ready = self.has_vibe_agent(host, call.event());
        let older_grok = older_grok && !newer;
        let older_vibe = older_vibe && !vibe_ready;
        if older_grok || older_vibe {
            self.owe_agent_update(host, older_grok, older_vibe);
        }
        if let Some(message) = call.setup_message() {
            let message = if newer && call.refused("invalid app update request") {
                "helper_invalid"
            } else {
                message
            };
            self.fill(host, "failed", message);
            self.host_done(host);
        } else {
            self.finish_host(
                host,
                call.event(),
                call.timed_out(),
                older_grok,
                older_vibe,
            );
        }
    }

    fn owe_agent_update(&mut self, host: Host, older_grok: bool, older_vibe: bool) {
        for app in self.apps(host) {
            if (older_grok && SINCE_RELEASE_77.contains(&app))
                || (older_vibe && SINCE_RELEASE_80.contains(&app))
            {
                self.owe_app_agent_update(host, app);
            }
        }
    }

    fn owe_app_agent_update(&mut self, host: Host, app: &str) {
        if self.has(host, app).is_none() {
            self.results
                .push(rows::blank(host, app, "failed", "agent_update_required"));
        }
    }

    fn record_cli_probe_failure(&mut self, host: Host, cause: Cause) {
        let (status, code) = match cause {
            Cause::Busy => ("failed", "busy"),
            Cause::Timeout => ("unknown", "host_timeout"),
            Cause::AgentMissing | Cause::AgentMismatch => ("failed", "agent_setup_required"),
            _ => ("unknown", "host_unknown"),
        };
        if self.has(host, ANTIGRAVITY_CLI).is_none() {
            self.results
                .push(rows::blank(host, ANTIGRAVITY_CLI, status, code));
        }
    }

    fn host_done(&mut self, host: Host) {
        if let Some(state) = self.owned_host(host) {
            *state = host_progress("done");
        }
        self.refresh_active();
    }

    fn finish(&mut self) {
        let failed = self.results.iter().any(|row| {
            row["appId"] != RETIRED_APP_UPDATE
                && matches!(
                    row["status"].as_str(),
                    Some("failed" | "restart_failed" | "unknown")
                )
        });
        self.state = if failed { "failed" } else { "completed" }.into();
        self.cancel_requested &= self
            .results
            .iter()
            .any(|row| row["appId"] != RETIRED_APP_UPDATE && row["status"] == "skipped");
        self.active_platform = None;
        self.finished_at = Some(clock());
    }
}

fn host_progress(state: &str) -> Value {
    json!({"state":state,"currentApp":null,"phase":null})
}

fn clock() -> String {
    chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now())
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn job_id() -> Result<(String, String), aac_core::Failure> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|_| aac_core::Failure::new(aac_core::Cause::Bug, "job randomness unavailable"))?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let id = bytes
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    Ok((
        format!(
            "{}-{}-{}-{}-{}",
            &id[..8],
            &id[8..12],
            &id[12..16],
            &id[16..20],
            &id[20..]
        ),
        id,
    ))
}

/// Status code and body matching the existing dashboard route contract.
pub struct AppUpdateReply {
    /// HTTP status to use after the route's session and request guards.
    pub status: u16,
    /// Public job envelope. Contains only normalized rows and progress.
    pub body: Value,
}

fn reply(status: u16, body: Value) -> AppUpdateReply {
    AppUpdateReply { status, body }
}

struct HostCall {
    admitted: bool,
    terminal: Result<Vec<Event>, aac_core::Failure>,
    until: Instant,
}

impl HostCall {
    fn event(&self) -> Option<&Event> {
        self.terminal.as_ref().ok()?.last()
    }

    fn refused(&self, detail: &str) -> bool {
        matches!(
            self.event(),
            Some(Event::Failure { failure, .. })
                if failure.cause == aac_core::Cause::Refused
                    && failure.detail.as_str() == detail
        )
    }

    fn setup_message(&self) -> Option<&'static str> {
        if self.refused("invalid app update request") {
            Some("agent_update_required")
        } else if self.admitted {
            None
        } else if self.terminal.as_ref().is_err_and(|error| {
            matches!(
                error.cause,
                aac_core::Cause::AgentMissing | aac_core::Cause::AgentMismatch
            )
        }) {
            Some("agent_setup_required")
        } else if self.refused("invalid apps action") {
            Some("agent_update_required")
        } else {
            None
        }
    }

    fn timed_out(&self) -> bool {
        Instant::now() >= self.until
            || self
                .terminal
                .as_ref()
                .is_err_and(|err| err.cause == aac_core::Cause::Timeout)
            || matches!(self.event(), Some(Event::Failure { failure, .. })
                if failure.cause == aac_core::Cause::Timeout)
    }
}

struct Active {
    job: Job,
    published: Job,
    cancel: CancellationToken,
    lease: storage::Writer,
}

impl Active {
    fn save_checkpoint(&mut self) -> bool {
        if let Err(error) = self.lease.save(&self.job) {
            tracing::warn!(cause=?error.cause, "app update checkpoint could not be saved");
            return false;
        }
        self.published = self.job.clone();
        true
    }
}

/// One dashboard's application update service. Route callers own authorization.
pub struct AppUpdates {
    directory: PathBuf,
    agents: Arc<crate::agent_transport::Agents>,
    active: Mutex<Option<Active>>,
    events: Option<Box<dyn Fn(DashboardEvent) + Send + Sync>>,
}

impl AppUpdates {
    /// Construct one service for the resolved configuration root. Keep the Arc
    /// for the service lifetime so status and cancel see the same job owner.
    pub fn new(root: PathBuf) -> Arc<Self> {
        let agents = Arc::new(crate::agent_transport::Agents::with_default(
            root.clone(),
            true,
        ));
        Self::with_events(root, agents, None)
    }

    #[cfg(unix)]
    pub(crate) fn with_pool(
        root: PathBuf,
        agents: Arc<crate::agent_transport::Agents>,
        events: Option<Feeds>,
    ) -> Arc<Self> {
        Self::with_events(
            root,
            agents,
            events.map(|feeds| {
                Box::new(move |event| {
                    if let Ok(value) = serde_json::to_value(event) {
                        feeds.publish_event(value);
                    }
                }) as Box<dyn Fn(DashboardEvent) + Send + Sync>
            }),
        )
    }

    pub(crate) fn with_events(
        root: PathBuf,
        agents: Arc<crate::agent_transport::Agents>,
        events: Option<Box<dyn Fn(DashboardEvent) + Send + Sync>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            directory: root.join("app-updates"),
            agents,
            active: Mutex::new(None),
            events,
        })
    }

    fn publish(&self, job: &Job) {
        let Some(events) = &self.events else {
            return;
        };
        let hosts = job
            .hosts
            .iter()
            .flatten()
            .map(|(host, progress)| AppUpdateHostProgress {
                host: host.clone(),
                state: progress["state"].as_str().unwrap_or("waiting").to_owned(),
                current_app: progress["currentApp"].as_str().map(str::to_owned),
                phase: progress["phase"].as_str().map(str::to_owned),
                phase_since: progress["phaseSince"].as_str().map(str::to_owned),
            })
            .collect();
        let event = DashboardEvent::AppUpdateJob {
            job: AppUpdateProgress {
                id: job.id.clone(),
                state: job.state.clone(),
                cancel_requested: job.cancel_requested,
                completed_results: u32::try_from(
                    job.results
                        .iter()
                        .filter(|row| row["appId"] != RETIRED_APP_UPDATE)
                        .count(),
                )
                .unwrap_or(u32::MAX),
                expected_results: job
                    .expected_results
                    .and_then(|total| u32::try_from(total).ok()),
                hosts,
            },
        };
        events(event);
    }

    /// Read a job without launching or reconciling any host process.
    pub async fn status(&self) -> AppUpdateReply {
        let active = self.active.lock().await;
        let job = active
            .as_ref()
            .map(|state| state.published.clone())
            .or_else(|| storage::load(&self.directory));
        reply(200, json!({"job":public_job(job.as_ref())}))
    }

    /// Save the new job and launch its fixed host tasks. Call only after the
    /// explicit authenticated start route accepts the request.
    pub async fn start(self: &Arc<Self>) -> AppUpdateReply {
        let mut active = self.active.lock().await;
        if let Some(state) = active.as_ref() {
            return busy(Some(&state.published));
        }
        let (public_id, id, lease) = match self.claim() {
            Ok(values) => values,
            Err(reply) => return reply,
        };
        let job = Job::new(public_id, clock());
        if lease.save(&job).is_err() {
            return start_failed();
        }
        let cancel = CancellationToken::new();
        self.publish(&job);
        let result = reply(202, json!({"job":public_job(Some(&job))}));
        *active = Some(Active {
            published: job.clone(),
            job,
            cancel: cancel.clone(),
            lease,
        });
        let this = self.clone();
        tokio::spawn(async move {
            this.execute(id, cancel, None).await;
        });
        result
    }

    /// Save a job that reruns only the last finished job's failed and unknown rows.
    /// The stored job is the last one; a running job refuses instead.
    pub async fn retry(self: &Arc<Self>) -> AppUpdateReply {
        let mut active = self.active.lock().await;
        if let Some(state) = active.as_ref() {
            return busy(Some(&state.published));
        }
        let (public_id, id, lease) = match self.claim() {
            Ok(values) => values,
            Err(reply) => return reply,
        };
        let Some(last) = storage::load(&self.directory) else {
            return reply(
                409,
                json!({"error":"There is nothing to retry.","job":null}),
            );
        };
        if last.running() {
            return busy(Some(&last));
        }
        let Some(scope) = retry_scope(&last) else {
            return reply(
                409,
                json!({"error":"There is nothing to retry.","job":public_job(Some(&last))}),
            );
        };
        let job = Job::retry(public_id, clock(), scope);
        if lease.save(&job).is_err() {
            return start_failed();
        }
        let cancel = CancellationToken::new();
        self.publish(&job);
        let result = reply(202, json!({"job":public_job(Some(&job))}));
        let scope = job.scope.clone();
        *active = Some(Active {
            published: job.clone(),
            job,
            cancel: cancel.clone(),
            lease,
        });
        let this = self.clone();
        tokio::spawn(async move {
            this.execute(id, cancel, scope).await;
        });
        result
    }

    fn claim(&self) -> Result<(String, String, storage::Writer), AppUpdateReply> {
        let (public_id, id) = job_id().map_err(|_| start_failed())?;
        let writer = storage::Writer::claim(&self.directory, &public_id).map_err(|error| {
            if error.cause == aac_core::Cause::Busy {
                busy(storage::load(&self.directory).as_ref())
            } else {
                start_failed()
            }
        })?;
        Ok((public_id, id, writer))
    }

    /// Acknowledge cancellation of this service's job and signal each active host.
    pub async fn cancel(&self) -> AppUpdateReply {
        let mut active = self.active.lock().await;
        if let Some(state) = active.as_mut() {
            state.job.cancel_requested = true;
            state.cancel.cancel();
            if state.save_checkpoint() {
                self.publish(&state.published);
            }
            return reply(
                202,
                json!({"job":public_job(Some(&state.published)),"cancelling":true}),
            );
        }
        let job = storage::load(&self.directory);
        if job.as_ref().is_some_and(Job::running) {
            reply(
                409,
                json!({
                    "error":"This update is run by another dashboard process, so it cannot be cancelled here.",
                    "code":"not_owner","job":public_job(job.as_ref()),"cancelling":false
                }),
            )
        } else {
            reply(
                200,
                json!({"job":public_job(job.as_ref()),"cancelling":false}),
            )
        }
    }

    async fn change(&self, update: impl FnOnce(&mut Job)) {
        if let Some(active) = self.active.lock().await.as_mut() {
            update(&mut active.job);
            if active.save_checkpoint() {
                self.publish(&active.published);
            }
        }
    }

    async fn execute(
        self: Arc<Self>,
        id: String,
        cancel: CancellationToken,
        scope: Option<Map<String, Value>>,
    ) {
        let mut work = JoinSet::new();
        for host in hosts() {
            let apps = scope.as_ref().and_then(|scope| scope.get(host.id));
            if scope.is_some() && apps.is_none() {
                continue;
            }
            let apps = apps.and_then(Value::as_array).map(|apps| {
                apps.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            });
            let this = self.clone();
            let id = id.clone();
            let cancel = cancel.clone();
            work.spawn(async move {
                this.host_job(host, id, cancel, apps).await;
            });
        }
        while work.join_next().await.is_some() {}
        if let Some(mut active) = self.active.lock().await.take() {
            let missing = hosts()
                .filter(|host| {
                    active.job.in_scope(*host)
                        && active
                            .job
                            .hosts
                            .as_ref()
                            .and_then(|v| v.get(host.id))
                            .is_none_or(|state| state["state"] != "done")
                })
                .collect::<Vec<_>>();
            for host in missing {
                active.job.finish_host(host, None, false, false, false);
            }
            active.job.finish();
            if active.save_checkpoint() {
                self.publish(&active.published);
            } else {
                let Active { job, lease, .. } = active;
                drop(lease);
                if let Some(saved) =
                    storage::load(&self.directory).filter(|saved| saved.id == job.id)
                {
                    self.publish(&saved);
                }
            }
        }
    }

    async fn host_job(
        &self,
        host: Host,
        id: String,
        cancel: CancellationToken,
        apps: Option<Vec<String>>,
    ) {
        if cancel.is_cancelled() {
            self.change(|job| {
                job.fill(host, "skipped", "skipped_cancelled");
                job.host_done(host);
            })
            .await;
            return;
        }
        self.change(|job| {
            if let Some(state) = job.owned_host(host) {
                *state = json!({"state":"running","currentApp":null,"phase":"checking","phaseSince":clock()});
            }
            job.refresh_active();
        }).await;
        let started = Instant::now();
        let mut wanted = apps.unwrap_or_else(|| rows::app_ids().map(str::to_owned).collect());
        let cli_guard = if wanted.iter().any(|app| app == ANTIGRAVITY_CLI) {
            self.reports_managed_path_guard(host, &id, &cancel).await
        } else {
            Ok(true)
        };
        if cli_guard != Ok(true) {
            wanted.retain(|app| app != ANTIGRAVITY_CLI);
        }
        if let Err(cause) = cli_guard
            && !cancel.is_cancelled()
        {
            self.change(|job| job.record_cli_probe_failure(host, cause))
                .await;
        }
        if wanted.is_empty() || cancel.is_cancelled() {
            self.change(|job| {
                if cancel.is_cancelled() {
                    job.fill(host, "skipped", "skipped_cancelled");
                } else if cli_guard == Ok(false) {
                    job.owe_app_agent_update(host, ANTIGRAVITY_CLI);
                }
                job.host_done(host);
            })
            .await;
            return;
        }
        let mut call = self.call_host(host, &id, &cancel, started, &wanted).await;
        let mut asked = wanted.clone();
        let mut older_vibe = false;
        let mut older_grok = false;
        if call.refused("invalid app update request")
            && asked
                .iter()
                .any(|app| SINCE_RELEASE_80.contains(&app.as_str()))
            && !self
                .active
                .lock()
                .await
                .as_ref()
                .is_some_and(|active| active.job.has_vibe_agent(host, call.event()))
        {
            older_vibe = true;
            let retained: Vec<String> = asked
                .iter()
                .filter(|app| !SINCE_RELEASE_80.contains(&app.as_str()))
                .cloned()
                .collect();
            if retained.is_empty() || cancel.is_cancelled() {
                let cancelled = cancel.is_cancelled();
                self.change(|job| {
                    if cancelled {
                        job.fill(host, "skipped", "skipped_cancelled");
                    } else {
                        job.fill(host, "failed", "agent_update_required");
                    }
                    job.host_done(host);
                })
                .await;
                return;
            }
            asked = retained;
            call = self.call_host(host, &id, &cancel, started, &asked).await;
        }
        if call.refused("invalid app update request")
            && asked
                .iter()
                .any(|app| SINCE_RELEASE_77.contains(&app.as_str()))
            && !self
                .active
                .lock()
                .await
                .as_ref()
                .is_some_and(|active| active.job.has_newer_agent(host, call.event()))
        {
            older_grok = true;
            let retained: Vec<String> = asked
                .iter()
                .filter(|app| !SINCE_RELEASE_77.contains(&app.as_str()))
                .cloned()
                .collect();
            if retained.is_empty() || cancel.is_cancelled() {
                let cancelled = cancel.is_cancelled();
                self.change(|job| {
                    if cancelled {
                        job.fill(host, "skipped", "skipped_cancelled");
                    } else {
                        job.fill(host, "failed", "agent_update_required");
                    }
                    job.host_done(host);
                })
                .await;
                return;
            }
            call = self.call_host(host, &id, &cancel, started, &retained).await;
        }
        if !call.admitted && cancel.is_cancelled() {
            self.change(|job| {
                job.fill(host, "skipped", "skipped_cancelled");
                job.host_done(host);
            })
            .await;
            return;
        }
        if let Err(error) = &call.terminal {
            tracing::warn!(host=host.id,cause=?error.cause,"app update transport ended early");
        }
        self.change(|job| {
            if cli_guard == Ok(false) && call.admitted {
                job.owe_app_agent_update(host, ANTIGRAVITY_CLI);
            }
            job.finish_call(host, &call, older_grok, older_vibe);
        })
        .await;
    }

    async fn reports_managed_path_guard(
        &self,
        host: Host,
        id: &str,
        cancel: &CancellationToken,
    ) -> Result<bool, Cause> {
        let first = self.probe_managed_path_guard(host, id, cancel).await;
        if first.is_err() && !cancel.is_cancelled() {
            self.probe_managed_path_guard(host, id, cancel).await
        } else {
            first
        }
    }

    async fn probe_managed_path_guard(
        &self,
        host: Host,
        id: &str,
        cancel: &CancellationToken,
    ) -> Result<bool, Cause> {
        let mut options = CallOptions::new(Duration::from_secs(8), MAX_FRAME_BYTES);
        options.cancel = cancel.clone();
        let (_input, controls) = mpsc::channel(1);
        let (progress, _events) = mpsc::channel(1);
        let events = self
            .agents
            .app_call(
                Selector::usage(host.os, host.alias),
                format!("{id}-{}-caps", host.id),
                json!({"action":"capabilities","platform":host.os}),
                options,
                controls,
                progress,
            )
            .await
            .map_err(|failure| failure.cause)?;
        match events.last() {
            Some(Event::Result { value, .. })
                if value["antigravityCliManagedPathGuard"] == true =>
            {
                Ok(true)
            }
            Some(Event::Result { value, .. })
                if value
                    .get("antigravityCliManagedPathGuard")
                    .is_none_or(|flag| flag == false) =>
            {
                Ok(false)
            }
            Some(Event::Failure { failure, .. })
                if failure.cause == Cause::Refused
                    && failure.detail.as_str() == "invalid apps action" =>
            {
                Ok(false)
            }
            Some(Event::Failure { failure, .. }) => Err(failure.cause),
            _ => Err(Cause::Damaged),
        }
    }

    async fn call_host(
        &self,
        host: Host,
        id: &str,
        cancel: &CancellationToken,
        started: Instant,
        apps: &[String],
    ) -> HostCall {
        let (progress, mut events) = mpsc::channel(8);
        let (admission, controls) = mpsc::channel(1);
        let mut options = CallOptions::new(Duration::ZERO, MAX_FRAME_BYTES * 2);
        options.deadline = started + Duration::from_millis(APP_UPDATE_HOST_TIMEOUT_MS);
        let until = options.deadline;
        let transport_cancel = options.cancel.clone();
        let guarded_cli = apps.iter().any(|app| app == ANTIGRAVITY_CLI);
        let action = if guarded_cli {
            "prepare-guarded-update"
        } else {
            "prepare-update"
        };
        let args = json!({
            "action": action, "platform": host.os, "jobId": id, "apps": apps,
        });
        let work = self.agents.app_call(
            Selector::usage(host.os, host.alias),
            format!("{id}-{}", host.id),
            args,
            options,
            controls,
            progress,
        );
        let signal = self.signal_cancel(host, id, cancel.clone(), until);
        tokio::pin!(work, signal);
        let mut admitted = false;
        let allowed = |data: &Value| {
            guarded_cli
                || data["appId"] != ANTIGRAVITY_CLI && data["result"]["appId"] != ANTIGRAVITY_CLI
        };
        let mut terminal = loop {
            tokio::select! {
                biased;
                _ = cancel.cancelled(), if !admitted && !transport_cancel.is_cancelled() => {
                    transport_cancel.cancel();
                }
                Some(Event::Progress { data, .. }) = events.recv() => {
                    if data["event"] == APP_UPDATE_ADMISSION {
                        let _active = self.active.lock().await;
                        if !admitted && !cancel.is_cancelled() {
                            admitted = admission.try_send(format!("{APP_UPDATE_ADMIT}\n").into_bytes()).is_ok();
                        }
                    } else if allowed(&data) {
                        self.change(|job| job.event(host, &data)).await;
                    }
                }
                answer = &mut work => break answer,
                _ = &mut signal, if admitted => {},
            }
        };
        if admitted || !cancel.is_cancelled() {
            while let Ok(Event::Progress { data, .. }) = events.try_recv() {
                if allowed(&data) {
                    self.change(|job| job.event(host, &data)).await;
                }
            }
        }
        if !guarded_cli
            && let Ok(events) = &mut terminal
            && let Some(Event::Result { value, .. }) = events.last_mut()
            && let Some(rows) = value.get_mut("results").and_then(Value::as_array_mut)
        {
            rows.retain(|row| row["appId"] != ANTIGRAVITY_CLI);
        }
        HostCall {
            admitted,
            terminal,
            until,
        }
    }

    async fn signal_cancel(&self, host: Host, id: &str, token: CancellationToken, until: Instant) {
        token.cancelled().await;
        while Instant::now() < until {
            let (send, _progress) = mpsc::channel(1);
            let (_input, controls) = mpsc::channel(1);
            let answer = self
                .agents
                .app_call(
                    Selector::usage(host.os, host.alias),
                    format!("{id}-{}-cancel", host.id),
                    json!({"action":"cancel","platform":host.os,"jobId":id}),
                    CallOptions::new(Duration::from_secs(5), MAX_FRAME_BYTES * 2),
                    controls,
                    send,
                )
                .await;
            if answer.is_ok_and(|events| {
                matches!(events.last(),
                Some(Event::Result{value,..}) if value["cancelled"] == true)
            }) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        std::future::pending::<()>().await;
    }
}

fn public_job(job: Option<&Job>) -> Value {
    let mut value = json!(job);
    if let Some(results) = value.get_mut("results").and_then(Value::as_array_mut) {
        results.iter_mut().for_each(rows::hide_retired_follow_up);
    }
    value
}

fn busy(job: Option<&Job>) -> AppUpdateReply {
    reply(
        409,
        json!({"error":"An app update is already running.","job":public_job(job)}),
    )
}

#[cfg(test)]
mod tests;
