pub(crate) mod common;
#[cfg(target_os = "macos")]
mod os_mac;
#[cfg(windows)]
mod os_windows;
pub(crate) mod processes;
pub(crate) mod runner;
pub(crate) mod shared;
pub(crate) mod terminal;
pub(crate) mod windows_task;

mod antigravity;
mod cli;
mod desktop;
mod grok;
mod retired;
mod t3;
mod zcode;

#[cfg(test)]
mod grok_tests;
#[cfg(test)]
mod tests;

pub(crate) use common::{CommandOutput, CommandSpec, Diagnostics, Downloaded, Fingerprint};
pub(crate) use processes::{Process, ProcessTable};

use super::{Host, Platform};
use serde_json::{Value, json};
use std::{
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, Mutex, atomic::AtomicBool},
    time::Duration,
};
use tokio::time::Instant;

pub(crate) type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub(crate) trait AppUpdater: Send + Sync {
    fn app_id(&self) -> &'static str;

    fn detect<'a>(&'a self, cx: &'a Context) -> BoxFuture<'a, Detection>;

    fn resources(&self, install: &Installed) -> Resources {
        Resources::for_install(install)
    }

    fn current<'a>(
        &'a self,
        _cx: &'a Context,
        _install: &'a Installed,
    ) -> BoxFuture<'a, Option<AppRow>> {
        Box::pin(async { None })
    }

    fn readiness<'a>(
        &'a self,
        _cx: &'a Context,
        install: &'a Installed,
    ) -> BoxFuture<'a, Result<(), (Status, &'static str)>> {
        Box::pin(async move {
            if install.manager == "unsupported" {
                Err((Status::Failed, "unsupported"))
            } else {
                Ok(())
            }
        })
    }

    fn update<'a>(
        &'a self,
        cx: &'a Context,
        install: &'a Installed,
    ) -> BoxFuture<'a, Result<AppRow, UpdateFailure>>;
}

pub(crate) fn subcommand(flag: &str, args: &[std::ffi::OsString]) -> Option<i32> {
    t3::subcommand(flag, args)
}

pub(crate) fn updater(app: &str) -> Option<&'static dyn AppUpdater> {
    Some(match app {
        "antigravity-cli" => &cli::ANTIGRAVITY_CLI,
        "muse-code" => &cli::MUSE,
        "omp" => &cli::OMP,
        "codex-cli" => &cli::CODEX,
        "claude-code" => &cli::CLAUDE,
        "codex-desktop" => &desktop::CODEX_DESKTOP,
        "claude-desktop" => &desktop::CLAUDE_DESKTOP,
        "zcode" => &zcode::ZCODE,
        "t3-acp-adapters" => &zcode::ADAPTERS,
        "t3-code" => &t3::T3,
        "cursor-cli" => &retired::CURSOR_CLI,
        "grok-build" => &grok::GROK,
        "antigravity-acp" => &antigravity::ACP,
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Updated,
    Current,
    NotInstalled,
    Skipped,
    ActionRequired,
    Failed,
    RestartFailed,
    Unknown,
}

impl Status {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Updated => "updated",
            Self::Current => "current",
            Self::NotInstalled => "not_installed",
            Self::Skipped => "skipped",
            Self::ActionRequired => "action_required",
            Self::Failed => "failed",
            Self::RestartFailed => "restart_failed",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FailureCause {
    Shadowed,
    AuthRequired,
    SigninNeeded,
    PolicyBlocked,
    WrongPrefix,
    NotWritable,
    LostSessionReply,
    T3Absent,
    T3NotReady,
    T3RestartPending,
    InstallerFailed,
    Timeout,
    InUse,
    Unknown,
}

impl FailureCause {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Shadowed => "shadowed",
            Self::AuthRequired => "auth_required",
            Self::SigninNeeded => "signin_needed",
            Self::PolicyBlocked => "policy_blocked",
            Self::WrongPrefix => "wrong_prefix",
            Self::NotWritable => "not_writable",
            Self::LostSessionReply => "lost_session_reply",
            Self::T3Absent => "t3_absent",
            Self::T3NotReady => "t3_not_ready",
            Self::T3RestartPending => "t3_restart_pending",
            Self::InstallerFailed => "installer_failed",
            Self::Timeout => "timeout",
            Self::InUse => "in_use",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct UpdateFailure {
    pub code: &'static str,
    pub output: String,
    pub exit_code: Option<i64>,
    pub cause: Option<FailureCause>,
    pub reason: Option<&'static str>,
    pub quota_reset: Option<String>,
}

impl UpdateFailure {
    pub(crate) fn new(code: &'static str) -> Self {
        Self {
            code,
            ..Self::default()
        }
    }

    pub(crate) fn failed() -> Self {
        Self::new("update_failed")
    }

    pub(crate) fn with_cause(mut self, cause: FailureCause, reason: Option<&'static str>) -> Self {
        self.cause = Some(cause);
        self.reason = reason;
        self
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Detection {
    Absent,
    Found(Box<Installed>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Probe {
    Ok,
    Timeout,
    Failed,
}

#[derive(Clone, Debug)]
pub(crate) struct Installed {
    pub app_id: &'static str,
    pub platform: Platform,
    pub path: PathBuf,
    pub version: Option<String>,
    pub manager: &'static str,
    pub identity: Option<String>,
    pub publisher: Option<String>,
    pub package_root: Option<PathBuf>,
    pub probe: Probe,
    pub probe_reason: Option<&'static str>,
    pub strays: Vec<Value>,
    pub owner: Option<Value>,
    pub runtime_kind: Option<&'static str>,
    pub shadow: Option<Value>,
}

impl Installed {
    pub(crate) fn new(
        app_id: &'static str,
        platform: Platform,
        path: PathBuf,
        version: Option<String>,
        manager: &'static str,
    ) -> Self {
        Self {
            app_id,
            platform,
            path,
            version,
            manager,
            identity: None,
            publisher: None,
            package_root: None,
            probe: Probe::Ok,
            probe_reason: None,
            strays: Vec::new(),
            owner: None,
            runtime_kind: None,
            shadow: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Resources(pub u8);

impl Resources {
    pub(crate) const NPM: u8 = 1;
    pub(crate) const CODEX: u8 = 2;
    pub(crate) const APT: u8 = 4;
    pub(crate) const MSIX: u8 = 8;

    pub(crate) fn for_install(install: &Installed) -> Self {
        let mut bits = 0;
        if install.manager == "npm"
            || install.app_id == "t3-acp-adapters"
            || (install.app_id == "zcode" && install.platform == Platform::Ubuntu)
        {
            bits |= Self::NPM;
        }
        if matches!(install.app_id, "codex-cli" | "codex-desktop") {
            bits |= Self::CODEX;
        }
        bits |= match install.manager {
            "apt" => Self::APT,
            "msix" => Self::MSIX,
            _ => 0,
        };
        Self(bits)
    }

    pub(crate) fn overlaps(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AppRow {
    pub app_id: String,
    pub platform: Platform,
    pub status: Status,
    pub previous_version: Option<String>,
    pub version: Option<String>,
    pub manager: Option<String>,
    pub message_code: Option<String>,
    pub update_attempted: bool,
    pub restarted_processes: u32,
    pub forced_stops: Option<u32>,
    pub held_version: Option<String>,
    pub restart_targets: Option<Vec<Value>>,
    pub parts: Option<Value>,
    pub strays: Option<Vec<Value>>,
    pub quota_reset: Option<String>,
    pub diagnostics: Option<Value>,
}

impl AppRow {
    pub(crate) fn new(app_id: &str, platform: Platform, status: Status) -> Self {
        Self {
            app_id: app_id.to_owned(),
            platform,
            status,
            previous_version: None,
            version: None,
            manager: None,
            message_code: None,
            update_attempted: false,
            restarted_processes: 0,
            forced_stops: None,
            held_version: None,
            restart_targets: None,
            parts: None,
            strays: None,
            quota_reset: None,
            diagnostics: None,
        }
    }

    pub(crate) fn of(
        install: &Installed,
        status: Status,
        before: Option<&str>,
        after: Option<&str>,
        code: &str,
    ) -> Self {
        let mut row = Self::new(install.app_id, install.platform, status);
        row.previous_version = before.map(str::to_owned);
        row.version = after.map(str::to_owned);
        row.manager = Some(install.manager.to_owned());
        row.message_code = Some(code.to_owned());
        row
    }

    pub(crate) fn code(mut self, code: &str) -> Self {
        self.message_code = Some(code.to_owned());
        self
    }

    pub(crate) fn attempted(mut self, restarted: u32) -> Self {
        self.update_attempted = true;
        self.restarted_processes = restarted;
        self
    }

    pub(crate) fn message_code(&self) -> &str {
        self.message_code.as_deref().unwrap_or(self.status.as_str())
    }

    pub(crate) fn to_value(&self) -> Value {
        let mut value = json!({
            "appId": self.app_id, "platform": self.platform.name(), "status": self.status.as_str(),
            "previousVersion": self.previous_version, "version": self.version, "manager": self.manager,
            "messageCode": self.message_code(), "updateAttempted": self.update_attempted,
            "restartedProcesses": self.restarted_processes,
        });
        let fields = value.as_object_mut().expect("row object");
        let mut put = |key: &str, item: Option<Value>| {
            if let Some(item) = item {
                fields.insert(key.into(), item);
            }
        };
        put("forcedStops", self.forced_stops.map(Value::from));
        put("heldVersion", self.held_version.clone().map(Value::from));
        put(
            "restartTargets",
            self.restart_targets.clone().map(Value::Array),
        );
        put("parts", self.parts.clone());
        put("strays", self.strays.clone().map(Value::Array));
        put("quotaReset", self.quota_reset.clone().map(Value::from));
        put("diagnostics", self.diagnostics.clone());
        value
    }
}

pub(crate) trait System: Send + Sync {
    fn run<'a>(
        &'a self,
        spec: &'a CommandSpec,
        diagnostics: &'a Mutex<Diagnostics>,
    ) -> BoxFuture<'a, Result<CommandOutput, UpdateFailure>>;

    fn processes(&self, platform: Platform) -> BoxFuture<'_, Result<ProcessTable, UpdateFailure>>;

    fn download<'a>(
        &'a self,
        url: &'a str,
        destination: &'a Path,
        maximum: u64,
        timeout: Duration,
    ) -> BoxFuture<'a, Result<Downloaded, UpdateFailure>>;

    fn fetch<'a>(
        &'a self,
        url: &'a str,
        prefix: &'a str,
        maximum: u64,
        timeout: Duration,
    ) -> BoxFuture<'a, Result<Vec<u8>, UpdateFailure>>;

    fn fingerprint<'a>(
        &'a self,
        url: &'a str,
        timeout: Duration,
    ) -> BoxFuture<'a, Option<Fingerprint>>;

    fn range<'a>(
        &'a self,
        url: &'a str,
        range: &'a str,
        timeout: Duration,
    ) -> BoxFuture<'a, Result<shared::RangeReply, UpdateFailure>> {
        let _ = (url, range, timeout);
        Box::pin(async { Err(UpdateFailure::failed()) })
    }
}

#[derive(Default)]
pub(crate) struct Shared {
    pub adapter_unit_unsettled: AtomicBool,
    pub agent_job: Option<String>,
}

pub(crate) struct Context {
    pub platform: Platform,
    pub host: Arc<Host>,
    pub system: Arc<dyn System>,
    pub shared: Arc<Shared>,
    pub diagnostics: Mutex<Diagnostics>,
    pub deadline: Instant,
    pub staging: PathBuf,
    pub state: PathBuf,
    pub t3_row: Option<Value>,
    cancel: Box<dyn Fn() -> bool + Send + Sync>,
    phases: Box<dyn Fn(&'static str) + Send + Sync>,
}

impl Context {
    #[expect(
        clippy::too_many_arguments,
        reason = "one context carries a run's fixed inputs"
    )]
    pub(crate) fn new(
        platform: Platform,
        host: Arc<Host>,
        system: Arc<dyn System>,
        shared: Arc<Shared>,
        deadline: Instant,
        staging: PathBuf,
        state: PathBuf,
        t3_row: Option<Value>,
        cancel: impl Fn() -> bool + Send + Sync + 'static,
        phases: impl Fn(&'static str) + Send + Sync + 'static,
    ) -> Self {
        Self {
            platform,
            host,
            system,
            shared,
            diagnostics: Mutex::new(Diagnostics::default()),
            deadline,
            staging,
            state,
            t3_row,
            cancel: Box::new(cancel),
            phases: Box::new(phases),
        }
    }

    pub(crate) fn cancelled(&self) -> bool {
        (self.cancel)()
    }

    pub(crate) fn phase(&self, name: &'static str) {
        self.record(|record| record.phase(Some(name)));
        (self.phases)(name);
    }

    pub(crate) fn remaining(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }

    pub(crate) async fn run(&self, spec: &CommandSpec) -> Result<CommandOutput, UpdateFailure> {
        self.system.run(spec, &self.diagnostics).await
    }

    pub(crate) fn record<T>(&self, change: impl FnOnce(&mut Diagnostics) -> T) -> T {
        let mut record = self
            .diagnostics
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        change(&mut record)
    }
}

pub(crate) async fn attempt(updater: &dyn AppUpdater, cx: &Context) -> AppRow {
    let app = updater.app_id();
    let platform = cx.platform;
    let detection = if cx.cancelled() {
        None
    } else {
        Some(updater.detect(cx).await)
    };
    let install = match &detection {
        Some(Detection::Found(install)) => Some(install.as_ref()),
        _ => None,
    };
    if let Some(owner) = install.and_then(|install| install.owner.clone()) {
        cx.record(|record| record.owner = Some(owner));
    }
    let mut row = match detection {
        None => AppRow::new(app, platform, Status::Skipped).code("skipped_cancelled"),
        Some(Detection::Absent) => AppRow::new(app, platform, Status::NotInstalled),
        Some(Detection::Found(ref install)) => attempt_found(updater, cx, install).await,
    };
    if row.strays.is_none()
        && let Some(install) = install.filter(|install| !install.strays.is_empty())
    {
        row.strays = Some(install.strays.clone());
    }
    if row.diagnostics.is_none() {
        let value = row.to_value();
        row.diagnostics = Some(cx.record(|record| record.export(&value)));
    }
    row
}

async fn attempt_found(updater: &dyn AppUpdater, cx: &Context, install: &Installed) -> AppRow {
    let app = updater.app_id();
    let platform = cx.platform;
    let version = install.version.as_deref();
    let failed = |code: &str| AppRow::of(install, Status::Failed, version, version, code);
    match install.probe {
        Probe::Timeout => {
            let mut row = AppRow::new(app, platform, Status::Unknown).code("check_timeout");
            row.manager = Some(install.manager.into());
            return row;
        }
        Probe::Failed if install.probe_reason == Some("policy_blocked") => {
            cx.record(|record| record.blame(FailureCause::PolicyBlocked, Some("execution_policy")));
            let mut row = AppRow::new(app, platform, Status::ActionRequired).code("policy_blocked");
            row.manager = Some(install.manager.into());
            return row;
        }
        Probe::Failed => {
            let reason = install.probe_reason.unwrap_or("probe_failed");
            cx.record(|record| record.blame(FailureCause::Unknown, Some(reason)));
            return AppRow::new(app, platform, Status::Unknown).code("readiness_unknown");
        }
        Probe::Ok => {}
    }
    if Instant::now() >= cx.deadline {
        return failed("timeout");
    }
    if cx.cancelled() {
        return AppRow::new(app, platform, Status::Skipped).code("skipped_cancelled");
    }
    if platform == Platform::Ubuntu
        && (updater
            .resources(install)
            .overlaps(Resources(Resources::NPM))
            || app == "t3-code")
        && zcode::adapter_unit_busy(cx).await
    {
        return AppRow::of(install, Status::ActionRequired, version, version, "busy");
    }
    cx.phase("checking");
    if let Some(row) = updater.current(cx, install).await {
        return row;
    }
    if let Err((status, code)) = updater.readiness(cx, install).await {
        return AppRow::of(install, status, version, version, code);
    }
    if cx.cancelled() {
        return AppRow::new(app, platform, Status::Skipped).code("skipped_cancelled");
    }
    cx.phase("updating");
    match updater.update(cx, install).await {
        Ok(row) => row,
        Err(failure) => {
            if let Some(cause) = failure.cause {
                cx.record(|record| record.blame(cause, failure.reason));
            }
            failed(failure.code)
        }
    }
}

pub(crate) struct Stage {
    directory: PathBuf,
}

const STAGE_MARKER: &str = ".aac-app-worker";
const STAGE_STAMP: &[u8] = b"aac app worker stage v1";

impl Stage {
    pub(crate) fn open(state: &Path, app: &str) -> Result<Self, UpdateFailure> {
        let unsafe_folder = || UpdateFailure::new("readiness_unknown");
        let root = state.join("agent-staging");
        let directory = root.join(app);
        let linked = |path: &Path| {
            std::fs::symlink_metadata(path)
                .is_ok_and(|info| info.file_type().is_symlink() || common::is_junction(&info))
        };
        if linked(&root) || linked(&directory) {
            return Err(unsafe_folder());
        }
        if std::fs::symlink_metadata(&directory).is_ok() {
            let marker = directory.join(STAGE_MARKER);
            if linked(&marker) {
                return Err(unsafe_folder());
            }
            match super::read::read(&marker, &super::ReadPolicy::capped(64)) {
                super::Read::Bytes(bytes, _) if bytes == STAGE_STAMP => {}
                _ => return Err(unsafe_folder()),
            }
            std::fs::remove_dir_all(&directory).map_err(|_| unsafe_folder())?;
        }
        common::private_dir(&directory).map_err(|_| unsafe_folder())?;
        std::fs::write(directory.join(STAGE_MARKER), STAGE_STAMP).map_err(|_| unsafe_folder())?;
        Ok(Self { directory })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.directory
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if std::fs::symlink_metadata(&self.directory).is_ok_and(|info| info.is_dir()) {
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }
}
