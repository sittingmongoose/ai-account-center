#![cfg_attr(not(target_os = "linux"), allow(dead_code))]
use crate::apps::updater::{AppRow, Context, Platform, Status, common::write_private_json};
use serde_json::{Map, Value, json};
use std::{path::PathBuf, sync::LazyLock, time::Duration};

#[cfg(target_os = "linux")]
use crate::codex_update::{Backend, Launch, Native, Runtime};
use crate::codex_update::{Identity, RestartPlan, RestartState};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BridgeMode {
    Desktop,
    Cli,
}

const IDLE_WAIT_SECONDS: u64 = 60;
const LOCK_WAIT_SECONDS: u64 = 30;
const RESTART_SETTLE_MS: u64 = 10_000;
const LOCK_STALE: Duration = Duration::from_secs(120);
const LOCK_UPDATE: Duration = Duration::from_secs(5);

static NUMERIC: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"[0-9]+\.[0-9]+(?:\.[0-9]+){0,3}").expect("numeric version")
});
static FULL: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"[0-9]+\.[0-9]+(?:\.[0-9]+){0,3}(?:[-+][0-9A-Za-z.+-]+)?")
        .expect("full version")
});

pub(super) fn version(text: Option<&str>) -> Option<String> {
    NUMERIC.find(text?).map(|found| found.as_str().to_owned())
}

pub(super) fn full_version(text: Option<&str>) -> Option<String> {
    FULL.find(text?).map(|found| found.as_str().to_owned())
}

pub(super) fn desktops_owed(marker: Option<&Map<String, Value>>, legacy: bool) -> usize {
    let listed = match marker.and_then(|marker| marker.get("desktops")) {
        Some(Value::Array(items)) => items.iter().filter(|item| item.is_string()).count(),
        Some(Value::Number(number)) => number
            .as_u64()
            .filter(|count| *count > 0)
            .and_then(|count| usize::try_from(count).ok())
            .unwrap_or(0),
        _ => 0,
    };
    if listed > 0 {
        return listed;
    }
    usize::from(
        marker.and_then(|marker| marker.get("desktop")) == Some(&Value::Bool(true)) || legacy,
    )
}

pub(super) fn marker_matches(marker: Option<&Map<String, Value>>, installed: Option<&str>) -> bool {
    let Some(want) = version(installed) else {
        return false;
    };
    let Some(marker) = marker else {
        return false;
    };
    ["version", "target"].iter().any(|key| {
        version(marker.get(*key).and_then(Value::as_str)).as_deref() == Some(want.as_str())
    })
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum MarkerChange {
    Keep,
    Clear,
    Write(Value),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StopError {
    Busy,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum UpdateError {
    AptLock,
    Other,
}

#[allow(async_fn_in_trait)]
pub(super) trait Deps {
    fn now(&self) -> u64;
    async fn sleep(&mut self, millis: u64);
    async fn read_version(&mut self) -> Result<String, ()>;
    async fn update(&mut self) -> Result<(), UpdateError>;
    fn marked(&self) -> Option<Map<String, Value>>;
    fn change(&mut self, change: &MarkerChange) -> bool;
    async fn restart_proxies(&mut self) -> Result<u32, ()>;
    async fn has_old_proxies(&mut self) -> (bool, u32);
    async fn stop(
        &mut self,
        record: &(dyn Fn(RestartPlan) -> MarkerChange + Sync),
    ) -> Result<(), StopError>;
    fn stop_plan(&self) -> RestartPlan;
    async fn retired_plan(&mut self) -> Result<RestartPlan, ()>;
    async fn restart_state(&mut self) -> Result<RestartState, ()>;
    async fn verify_running_daemon(&mut self) -> Result<Option<Identity>, ()>;
    async fn start(&mut self) -> Result<(), ()>;
    async fn dispose(&mut self);
    fn launches(&self) -> u32;
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Output {
    pub status: Status,
    pub previous: Option<String>,
    pub version: Option<String>,
    pub code: &'static str,
    pub attempted: bool,
    pub restarted: u32,
    pub forced: u32,
}

impl Default for Output {
    fn default() -> Self {
        Self {
            status: Status::Failed,
            previous: None,
            version: None,
            code: "update_failed",
            attempted: false,
            restarted: 0,
            forced: 0,
        }
    }
}

impl Output {
    pub(super) fn row(&self, mode: BridgeMode) -> AppRow {
        let (app, manager) = match mode {
            BridgeMode::Desktop => ("codex-desktop", "apt"),
            BridgeMode::Cli => ("codex-cli", "native"),
        };
        let mut row = AppRow::new(app, Platform::Ubuntu, self.status);
        row.previous_version.clone_from(&self.previous);
        row.version.clone_from(&self.version);
        row.manager = Some(manager.to_owned());
        row.message_code = Some(self.code.to_owned());
        row.update_attempted = self.attempted;
        row.restarted_processes = self.restarted;
        row.forced_stops = Some(self.forced);
        row
    }
}

#[derive(Clone, Debug)]
pub(super) struct Request {
    pub mode: BridgeMode,
    pub expected: Option<String>,
    pub restart_only: bool,
    pub seconds: u64,
    pub idle_seconds: u64,
    pub settle_ms: u64,
}

fn counted(plan: RestartPlan) -> (bool, usize) {
    (plan.daemon, plan.desktops)
}

async fn verified_daemon(deps: &mut impl Deps, owed_daemon: bool) -> Result<bool, ()> {
    let mut after = deps.restart_state().await?;
    if !owed_daemon || after.daemon.is_none() {
        return Ok(after.daemon.is_some());
    }
    for _ in 0..2 {
        let checked = deps.verify_running_daemon().await?;
        after = deps.restart_state().await?;
        let (Some(checked), Some(now)) = (checked, after.daemon.as_ref()) else {
            return Ok(false);
        };
        if checked == *now {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) async fn execute(deps: &mut impl Deps, request: &Request) -> Output {
    let mut output = Output::default();
    let mut state = Run::default();
    let outcome = attempt(deps, request, &mut output, &mut state).await;
    if outcome.is_err() {
        recover(deps, request, &mut output, &mut state).await;
    }
    if state.runtime {
        deps.dispose().await;
    }
    output
}

#[derive(Default)]
struct Run {
    runtime: bool,
    closed: Option<(bool, usize)>,
    stopped: bool,
    installed: bool,
    updating: bool,
    busy: bool,
    apt_lock: bool,
    stop_failed: bool,
    prior: usize,
    nothing_owed: bool,
    full_previous: Option<String>,
    full_now: Option<String>,
}

impl Run {
    fn changed(&self) -> bool {
        self.full_now != self.full_previous
    }
}

fn record(
    deps: &mut impl Deps,
    request: &Request,
    output: &Output,
    desktops: usize,
    with_target: bool,
) -> bool {
    deps.change(&marker_change(
        request,
        output.version.as_deref(),
        desktops,
        with_target,
    ))
}

pub(super) fn marker_change(
    request: &Request,
    installed: Option<&str>,
    desktops: usize,
    with_target: bool,
) -> MarkerChange {
    if request.mode != BridgeMode::Desktop {
        return MarkerChange::Keep;
    }
    if desktops == 0 {
        return MarkerChange::Clear;
    }
    let mut value = json!({
        "version": version(installed), "desktop": true, "desktops": desktops,
    });
    if with_target
        && !request.restart_only
        && let Some(target) = version(request.expected.as_deref())
    {
        value["target"] = Value::from(target);
    }
    MarkerChange::Write(value)
}

async fn take_installed(deps: &mut impl Deps, output: &mut Output, state: &mut Run) -> bool {
    match deps.read_version().await {
        Ok(read) if version(Some(&read)).is_some() => {
            output.version = full_version(Some(&read));
            state.full_now.clone_from(&output.version);
            true
        }
        _ => {
            output.version = None;
            output.code = "version_unknown";
            false
        }
    }
}

pub(super) async fn apt_update(cx: &Context) -> Result<String, UpdateError> {
    let failure = match cx
        .run(&super::linux::apt_install("chatgpt").capture())
        .await
    {
        Ok(output) => return Ok(output.stdout),
        Err(failure) => failure,
    };
    cx.record(|record| record.installer_output(&failure.output));
    match super::linux::apt_lock_refused(&failure.output) {
        true => Err(UpdateError::AptLock),
        false => Err(UpdateError::Other),
    }
}

async fn run_update(deps: &mut impl Deps, state: &mut Run) -> Result<(), ()> {
    match deps.update().await {
        Ok(()) => Ok(()),
        Err(error) => {
            state.apt_lock = error == UpdateError::AptLock;
            Err(())
        }
    }
}

async fn attempt(
    deps: &mut impl Deps,
    request: &Request,
    output: &mut Output,
    state: &mut Run,
) -> Result<(), ()> {
    let desktop = request.mode == BridgeMode::Desktop;
    let idle = request.seconds.min(request.idle_seconds).max(1);
    let deadline = deps.now() + idle * 1000;
    let first = deps.read_version().await?;
    output.previous = full_version(Some(&first));
    output.version.clone_from(&output.previous);
    state.full_previous.clone_from(&output.version);
    state.full_now.clone_from(&output.version);
    if version(Some(&first)).is_none() {
        output.version = None;
        output.code = "version_unknown";
        return Ok(());
    }
    let expected = request.expected.as_deref().filter(|text| !text.is_empty());
    if desktop {
        let marker = deps.marked();
        let unnamed = marker.as_ref().is_some_and(|marker| {
            !marker.contains_key("desktop") && !marker.contains_key("daemon")
        });
        let legacy = unnamed
            && (request.restart_only
                || marker_matches(marker.as_ref(), output.previous.as_deref()));
        state.prior = desktops_owed(marker.as_ref(), legacy);
    } else {
        output.attempted = true;
        state.updating = true;
        run_update(deps, state).await?;
        state.updating = false;
        if !take_installed(deps, output, state).await {
            return Ok(());
        }
        if expected.is_some() && version(output.version.as_deref()) != version(expected) {
            return Err(());
        }
        if !state.changed() {
            output.status = Status::Current;
            output.code = "current";
            return Ok(());
        }
    }
    state.runtime = true;
    loop {
        let prior = state.prior;
        let installed = output.version.clone();
        let hook = |plan: RestartPlan| {
            marker_change(request, installed.as_deref(), prior + plan.desktops, true)
        };
        match deps.stop(&hook).await {
            Ok(()) => {
                state.stopped = true;
                break;
            }
            Err(StopError::Failed) => {
                state.stop_failed = true;
                return Err(());
            }
            Err(StopError::Busy) => {
                if deps.now() >= deadline {
                    state.busy = true;
                    return Err(());
                }
                let pause = 5000.min(deadline.saturating_sub(deps.now()));
                deps.sleep(pause).await;
            }
        }
    }
    let closed = counted(deps.stop_plan());
    state.closed = Some(closed);
    if !record(deps, request, output, state.prior + closed.1, true) {
        return Err(());
    }
    if desktop {
        output.attempted = !request.restart_only;
        state.updating = true;
        if !request.restart_only {
            run_update(deps, state).await?;
        }
        state.updating = false;
        if !take_installed(deps, output, state).await {
            return Err(());
        }
        if (!request.restart_only && !state.changed())
            || (expected.is_some() && version(output.version.as_deref()) != version(expected))
        {
            return Err(());
        }
        state.installed = true;
        if !record(deps, request, output, state.prior + closed.1, false) {
            return Err(());
        }
    }
    output.forced += deps.restart_proxies().await?;
    let started = deps.start().await;
    output.restarted = deps.launches();
    started?;
    state.stopped = false;
    let (old, fresh) = deps.has_old_proxies().await;
    if old {
        return Err(());
    }
    output.restarted += fresh;
    let left = deps.retired_plan().await?.desktops;
    let (owed_daemon, owed_desktops) = (closed.0, state.prior + left);
    let settle_by = deps.now() + request.settle_ms;
    let mut live = deps.restart_state().await?;
    while owed_daemon && live.daemon.is_none() && live.proxy && deps.now() < settle_by {
        deps.sleep(250).await;
        live = deps.restart_state().await?;
    }
    let daemon_down = owed_daemon && !verified_daemon(deps, owed_daemon).await?;
    if daemon_down || owed_desktops > 0 {
        let written = if state.prior > 0 {
            output.code = "restart_not_running";
            record(deps, request, output, 0, false)
        } else {
            output.code = "restart_failed";
            record(deps, request, output, left, false)
        };
        if !written {
            return Err(());
        }
        output.status = Status::RestartFailed;
        return Ok(());
    }
    if !record(deps, request, output, 0, false) {
        return Err(());
    }
    output.status = Status::Updated;
    output.code = "updated";
    Ok(())
}

async fn recover(deps: &mut impl Deps, request: &Request, output: &mut Output, state: &mut Run) {
    let desktop = request.mode == BridgeMode::Desktop;
    if state.updating {
        match deps.read_version().await {
            Ok(read) if version(Some(&read)).is_some() => {
                output.version = full_version(Some(&read));
                state.full_now.clone_from(&output.version);
            }
            _ => {
                output.version = None;
                output.code = "version_unknown";
            }
        }
    }
    if state.stopped {
        let _ = deps.start().await;
        output.restarted = deps.launches();
        if desktop
            && !state.installed
            && let Some(closed) = state.closed
            && let Ok(retired) = deps.retired_plan().await
        {
            let left = retired.desktops;
            if let Ok(up) = verified_daemon(deps, closed.0).await {
                let daemon_down = closed.0 && !up;
                if !daemon_down && state.prior + left == 0 {
                    record(deps, request, output, 0, false);
                    state.nothing_owed = true;
                } else {
                    record(deps, request, output, state.prior + left, true);
                }
            }
        }
    }
    if state.stop_failed && desktop {
        let desktops = match deps.retired_plan().await {
            Ok(retired) => retired.desktops,
            Err(()) => deps.stop_plan().desktops,
        };
        record(deps, request, output, state.prior + desktops, true);
    }
    if state.busy {
        output.status = Status::ActionRequired;
        output.code = "codex_busy";
    } else if output.code == "version_unknown" && output.version.is_none() {
        output.status = Status::Failed;
    } else if !desktop {
        let restart_phase =
            state.changed() && (state.stop_failed || state.stopped || state.closed.is_some());
        (output.status, output.code) = if restart_phase {
            (Status::RestartFailed, "restart_failed")
        } else {
            (Status::Failed, "update_failed")
        };
    } else {
        let pending = marker_matches(deps.marked().as_ref(), output.version.as_deref());
        let owed = !state.nothing_owed && (state.prior > 0 || state.changed() || pending);
        (output.status, output.code) = if owed {
            (Status::RestartFailed, "restart_failed")
        } else if state.apt_lock {
            (Status::ActionRequired, "in_use")
        } else {
            (Status::Failed, "update_failed")
        };
    }
}

pub(super) struct ActivationLock {
    path: PathBuf,
    refresh: Option<tokio::task::JoinHandle<()>>,
}

impl ActivationLock {
    pub(super) async fn acquire(codex_home: &std::path::Path, seconds: u64) -> Option<Self> {
        let path = codex_home.join(".ccs-activation.lock");
        let retries = (seconds.min(LOCK_WAIT_SECONDS) / 5).max(1);
        for attempt in 0..=retries {
            match std::fs::create_dir(&path) {
                Ok(()) => {
                    let touched = path.clone();
                    let refresh = tokio::spawn(async move {
                        loop {
                            tokio::time::sleep(LOCK_UPDATE).await;
                            let _ = std::fs::File::open(&touched)
                                .and_then(|file| file.set_modified(std::time::SystemTime::now()));
                        }
                    });
                    return Some(Self {
                        path,
                        refresh: Some(refresh),
                    });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    let stale = std::fs::metadata(&path)
                        .and_then(|info| info.modified())
                        .ok()
                        .and_then(|modified| modified.elapsed().ok())
                        .is_some_and(|age| age > LOCK_STALE);
                    if stale && std::fs::remove_dir(&path).is_ok() {
                        continue;
                    }
                }
                Err(_) => return None,
            }
            if attempt < retries {
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        }
        None
    }
}

impl Drop for ActivationLock {
    fn drop(&mut self) {
        if let Some(refresh) = self.refresh.take() {
            refresh.abort();
        }
        let _ = std::fs::remove_dir(&self.path);
    }
}

pub(crate) async fn codex_bridge(
    cx: &Context,
    mode: BridgeMode,
    expected: Option<&str>,
    restart_only: bool,
    seconds: u64,
) -> AppRow {
    let request = Request {
        mode,
        expected: expected.map(str::to_owned),
        restart_only,
        seconds: seconds.clamp(30, 900),
        idle_seconds: IDLE_WAIT_SECONDS,
        settle_ms: RESTART_SETTLE_MS,
    };
    native(cx, &request).await.row(mode)
}

#[cfg(not(target_os = "linux"))]
async fn native(_cx: &Context, _request: &Request) -> Output {
    Output::default()
}

#[cfg(target_os = "linux")]
async fn native(cx: &Context, request: &Request) -> Output {
    let executable = cx.host.home.join(".local/bin/codex");
    if !executable.exists() {
        return Output::default();
    }
    let codex_home = cx.host.home.join(".codex");
    let Some(lock) = ActivationLock::acquire(&codex_home, request.seconds).await else {
        return Output {
            status: Status::ActionRequired,
            code: "codex_busy",
            ..Output::default()
        };
    };
    let Some(mut deps) = NativeDeps::new(cx, request.mode, executable, codex_home) else {
        return Output::default();
    };
    let output = execute(&mut deps, request).await;
    if output.status == Status::ActionRequired && output.code == "in_use" {
        cx.record(|record| {
            record.blame(
                crate::apps::updater::FailureCause::InUse,
                Some("apt_lock_held"),
            )
        });
    }
    drop(lock);
    output
}

#[cfg(target_os = "linux")]
pub(super) struct Counting {
    inner: Native,
    launches: std::sync::Arc<std::sync::atomic::AtomicU32>,
}

#[cfg(target_os = "linux")]
impl Backend for Counting {
    async fn scan(&mut self) -> crate::codex_update::Result<Vec<crate::codex_update::Process>> {
        self.inner.scan().await
    }
    async fn lock(&mut self) -> crate::codex_update::Result<()> {
        self.inner.lock().await
    }
    async fn release(&mut self) {
        self.inner.release().await;
    }
    async fn assert_idle(
        &mut self,
        processes: &[crate::codex_update::Process],
    ) -> crate::codex_update::Result<()> {
        self.inner.assert_idle(processes).await
    }
    async fn signal(
        &mut self,
        process: &crate::codex_update::Process,
        kill: bool,
    ) -> crate::codex_update::Result<()> {
        self.inner.signal(process, kill).await
    }
    async fn launch(
        &mut self,
        process: &crate::codex_update::Process,
        desktop: bool,
    ) -> crate::codex_update::Result<Launch> {
        let launch = self.inner.launch(process, desktop).await?;
        self.launches
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(launch)
    }
    async fn verify_daemon(
        &mut self,
        process: &crate::codex_update::Process,
    ) -> crate::codex_update::Result<()> {
        self.inner.verify_daemon(process).await
    }
    async fn remove_socket(&mut self) -> crate::codex_update::Result<()> {
        self.inner.remove_socket().await
    }
    fn now(&self) -> u64 {
        self.inner.now()
    }
    async fn sleep(&mut self, duration: Duration) {
        self.inner.sleep(duration).await;
    }
}

#[cfg(target_os = "linux")]
pub(super) struct NativeDeps<'a> {
    cx: &'a Context,
    mode: BridgeMode,
    executable: PathBuf,
    marker: PathBuf,
    runtime: Runtime<Counting>,
    launches: std::sync::Arc<std::sync::atomic::AtomicU32>,
    old_proxies: Vec<crate::codex_update::Process>,
    supervised: Vec<crate::codex_update::Process>,
    epoch: std::time::Instant,
}

#[cfg(target_os = "linux")]
fn same(left: &crate::codex_update::Process, right: &crate::codex_update::Process) -> bool {
    left.pid == right.pid && left.start_time == right.start_time
}

#[cfg(target_os = "linux")]
impl<'a> NativeDeps<'a> {
    fn new(
        cx: &'a Context,
        mode: BridgeMode,
        executable: PathBuf,
        codex_home: PathBuf,
    ) -> Option<Self> {
        let initial = crate::codex_update::read_processes().ok()?;
        let releases = cx.host.home.join(".codex/packages/standalone/releases");
        let old_proxies: Vec<_> = initial
            .iter()
            .filter(|item| {
                item.args.iter().any(|arg| arg == "app-server")
                    && item.args.iter().any(|arg| arg == "proxy")
                    && (std::path::Path::new(&item.exe) == executable
                        || std::path::Path::new(&item.exe).starts_with(&releases))
            })
            .cloned()
            .collect();
        let supervised = old_proxies
            .iter()
            .filter(|item| {
                let mut visited = std::collections::HashSet::new();
                let mut parent = item.ppid;
                while parent != 0 && visited.insert(parent) {
                    let Some(process) = initial.iter().find(|row| row.pid == parent) else {
                        break;
                    };
                    let name = std::path::Path::new(&process.exe)
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let rest = name
                        .strip_prefix("sshd-session")
                        .or_else(|| name.strip_prefix("sshd"));
                    if rest.is_some_and(|rest| {
                        rest.is_empty()
                            || rest
                                .strip_prefix(':')
                                .is_some_and(|tail| tail.starts_with(char::is_whitespace))
                    }) {
                        return true;
                    }
                    parent = process.ppid;
                }
                false
            })
            .cloned()
            .collect();
        let app = match mode {
            BridgeMode::Desktop => "codex-desktop",
            BridgeMode::Cli => "codex-cli",
        };
        let launches = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        Some(Self {
            cx,
            mode,
            marker: super::restart_marker(cx, app),
            runtime: Runtime::new(
                codex_home.clone(),
                cx.host.home.clone(),
                Counting {
                    inner: Native::new(codex_home, executable.clone()),
                    launches: launches.clone(),
                },
            ),
            launches,
            executable,
            old_proxies,
            supervised,
            epoch: std::time::Instant::now(),
        })
    }

    async fn run(&self, argv: &[&std::ffi::OsStr], seconds: u64) -> Result<String, ()> {
        let spec = crate::apps::updater::CommandSpec::new(argv.iter().copied())
            .timeout(Duration::from_secs(seconds))
            .capture()
            .env("DEBIAN_FRONTEND", "noninteractive");
        self.cx
            .run(&spec)
            .await
            .map(|output| output.stdout)
            .map_err(drop)
    }

    fn alive(&self, targets: &[crate::codex_update::Process]) -> Vec<crate::codex_update::Process> {
        let current = crate::codex_update::read_processes().unwrap_or_default();
        targets
            .iter()
            .filter(|target| current.iter().any(|item| same(item, target)))
            .cloned()
            .collect()
    }
}

#[cfg(target_os = "linux")]
impl Deps for NativeDeps<'_> {
    fn now(&self) -> u64 {
        u64::try_from(self.epoch.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    async fn sleep(&mut self, millis: u64) {
        tokio::time::sleep(Duration::from_millis(millis)).await;
    }

    async fn read_version(&mut self) -> Result<String, ()> {
        match self.mode {
            BridgeMode::Desktop => {
                self.run(
                    &["/usr/bin/dpkg-query", "-W", "-f=${Version}", "chatgpt"]
                        .map(std::ffi::OsStr::new),
                    10,
                )
                .await
            }
            BridgeMode::Cli => {
                let executable = self.executable.clone();
                self.run(
                    &[executable.as_os_str(), std::ffi::OsStr::new("--version")],
                    10,
                )
                .await
            }
        }
    }

    async fn update(&mut self) -> Result<(), UpdateError> {
        match self.mode {
            BridgeMode::Desktop => apt_update(self.cx).await.map(drop),
            BridgeMode::Cli => {
                let executable = self.executable.clone();
                self.run(
                    &[executable.as_os_str(), std::ffi::OsStr::new("update")],
                    180,
                )
                .await
                .map(drop)
                .map_err(|_| UpdateError::Other)
            }
        }
    }

    fn marked(&self) -> Option<Map<String, Value>> {
        match crate::apps::read_json(&self.marker, 64 * 1024) {
            Some(Value::Object(fields)) => Some(fields),
            _ => None,
        }
    }

    fn change(&mut self, change: &MarkerChange) -> bool {
        apply(&self.marker, change)
    }

    async fn restart_proxies(&mut self) -> Result<u32, ()> {
        if self.mode != BridgeMode::Cli {
            return Ok(0);
        }
        let signal = |item: &crate::codex_update::Process, kill: bool| {
            if let Ok(pid) = i32::try_from(item.pid) {
                let _ = nix::sys::signal::kill(
                    nix::unistd::Pid::from_raw(pid),
                    if kill {
                        nix::sys::signal::Signal::SIGKILL
                    } else {
                        nix::sys::signal::Signal::SIGTERM
                    },
                );
            }
        };
        for target in self.alive(&self.supervised) {
            signal(&target, false);
        }
        let limit = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < limit && !self.alive(&self.supervised).is_empty() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let mut forced = 0;
        for target in self.alive(&self.supervised) {
            signal(&target, true);
            forced += 1;
        }
        Ok(forced)
    }

    async fn has_old_proxies(&mut self) -> (bool, u32) {
        if self.mode != BridgeMode::Cli {
            return (false, 0);
        }
        let real = crate::apps::real(&self.executable);
        let limit = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            let current = crate::codex_update::read_processes().unwrap_or_default();
            let old = self
                .old_proxies
                .iter()
                .any(|target| current.iter().any(|item| same(item, target)));
            let fresh = current
                .iter()
                .filter(|item| {
                    std::path::Path::new(&item.exe) == real
                        && item.args.iter().any(|arg| arg == "app-server")
                        && item.args.iter().any(|arg| arg == "proxy")
                })
                .count();
            if !old && fresh >= self.supervised.len() {
                return (
                    false,
                    u32::try_from(self.supervised.len()).unwrap_or(u32::MAX),
                );
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
            if std::time::Instant::now() >= limit {
                return (true, 0);
            }
        }
    }

    async fn stop(
        &mut self,
        record: &(dyn Fn(RestartPlan) -> MarkerChange + Sync),
    ) -> Result<(), StopError> {
        let marker = self.marker.clone();
        self.runtime
            .stop(|plan| {
                if apply(&marker, &record(plan)) {
                    Ok(())
                } else {
                    Err(crate::codex_update::Error::RestartFailed)
                }
            })
            .await
            .map_err(|error| match error {
                crate::codex_update::Error::Busy => StopError::Busy,
                crate::codex_update::Error::RestartFailed => StopError::Failed,
            })
    }

    fn stop_plan(&self) -> RestartPlan {
        self.runtime.stop_plan()
    }

    async fn retired_plan(&mut self) -> Result<RestartPlan, ()> {
        self.runtime.retired_plan().await.map_err(drop)
    }

    async fn restart_state(&mut self) -> Result<RestartState, ()> {
        self.runtime.restart_state().await.map_err(drop)
    }

    async fn verify_running_daemon(&mut self) -> Result<Option<Identity>, ()> {
        self.runtime.verify_running_daemon().await.map_err(drop)
    }

    async fn start(&mut self) -> Result<(), ()> {
        self.runtime.start().await.map_err(drop)
    }

    async fn dispose(&mut self) {
        self.runtime.dispose().await;
    }

    fn launches(&self) -> u32 {
        self.launches.load(std::sync::atomic::Ordering::SeqCst)
    }
}

pub(super) fn apply(marker: &std::path::Path, change: &MarkerChange) -> bool {
    match change {
        MarkerChange::Keep => true,
        MarkerChange::Clear => {
            let _ = std::fs::remove_file(marker);
            true
        }
        MarkerChange::Write(value) => write_private_json(marker, value).is_ok(),
    }
}
