use super::{
    AppRow, AppUpdater, BoxFuture, CommandOutput, CommandSpec, Context, Detection, Installed,
    Platform, Probe, ProcessTable, Status, UpdateFailure, cli, processes,
    release::{self, Attempt, Change, change, row},
    shared, zcode,
};
use crate::apps::vibe::{self, Listed};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    ffi::OsString,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::time::Instant;

const PROBE: Duration = Duration::from_secs(20);
const UPDATE: Duration = Duration::from_secs(600);
pub(super) const PYPI: &str = "https://pypi.org/pypi/mistral-vibe/json";
pub(super) const PYPI_MAX: u64 = 4 * 1024 * 1024;
pub(super) const PYPI_TIMEOUT: Duration = Duration::from_secs(20);
const UPGRADE: [&str; 7] = [
    "--color",
    "never",
    "tool",
    "upgrade",
    "--python",
    "cpython-3.14+gil",
    vibe::PACKAGE,
];
const BROKEN: &str = "vibe_broken";
const PYTHON: [&str; 5] = ["--color", "never", "python", "install", "cpython-3.14"];

pub(super) static VIBE: Vibe = Vibe;

pub(super) struct Vibe;

impl AppUpdater for Vibe {
    fn app_id(&self) -> &'static str {
        vibe::PACKAGE
    }

    fn detect<'a>(&'a self, cx: &'a Context) -> BoxFuture<'a, Detection> {
        Box::pin(async move {
            match detect(cx).await {
                Some(install) => Detection::Found(Box::new(install)),
                None => Detection::Absent,
            }
        })
    }

    fn current<'a>(
        &'a self,
        cx: &'a Context,
        install: &'a Installed,
    ) -> BoxFuture<'a, Option<AppRow>> {
        Box::pin(async move {
            let before = install.version.as_deref()?;
            let newest = newest(cx, cx.remaining()).await?;
            if !matches!(change(Some(before), &newest), Change::Same | Change::Down) {
                return None;
            }
            cli::blocked_current(install, Some(before), false, 0).or_else(|| {
                Some(row(
                    install,
                    Status::Current,
                    Some(before),
                    Some(before),
                    "current",
                    false,
                ))
            })
        })
    }

    fn readiness<'a>(
        &'a self,
        cx: &'a Context,
        install: &'a Installed,
    ) -> BoxFuture<'a, Result<(), (Status, &'static str)>> {
        Box::pin(async move {
            if install.manager == "unsupported" {
                return Err((Status::Failed, "unsupported"));
            }
            if install.probe_reason == Some(BROKEN) {
                return Err((Status::Failed, BROKEN));
            }
            if cx.platform != Platform::Windows {
                return Ok(());
            }
            match running(cx, install).await {
                Ok(true) => Err((Status::ActionRequired, "in_use")),
                Ok(false) => Ok(()),
                Err(_) => Err((Status::Unknown, "readiness_unknown")),
            }
        })
    }

    fn update<'a>(
        &'a self,
        cx: &'a Context,
        install: &'a Installed,
    ) -> BoxFuture<'a, Result<AppRow, UpdateFailure>> {
        Box::pin(async move { Ok(update(cx, install).await) })
    }
}

async fn running(cx: &Context, install: &Installed) -> Result<bool, UpdateFailure> {
    let uv = vibe::uv(&cx.host).ok_or_else(UpdateFailure::failed)?;
    let tool = tool_folder(cx, &uv).await?;
    let places = replaced(cx, tool, &install.path);
    Ok(runs_from(
        &processes::scan_places(cx, &places).await?,
        &places,
    ))
}

async fn tool_folder(cx: &Context, uv: &Path) -> Result<PathBuf, UpdateFailure> {
    let output = run_uv(cx, uv, &vibe::TOOLS_DIR, PROBE).await?;
    vibe::tool_in(&output.stdout).ok_or_else(UpdateFailure::failed)
}

fn replaced(cx: &Context, tool: PathBuf, acp: &Path) -> Vec<PathBuf> {
    let mut places = launchers(cx, acp);
    places.push(tool);
    crate::apps::unique(places.iter().flat_map(|place| spellings(place)).collect())
}

pub(super) fn spellings(path: &Path) -> [PathBuf; 2] {
    [path.to_path_buf(), zcode::plain(&crate::apps::real(path))]
}

pub(super) fn runs_from(table: &ProcessTable, places: &[PathBuf]) -> bool {
    table
        .items
        .iter()
        .flat_map(|process| spellings(Path::new(&process.exe)))
        .any(|program| {
            places
                .iter()
                .any(|place| crate::apps::within(&program, place, Platform::Windows))
        })
}

fn is_vibe(program: &Path) -> bool {
    program.file_stem().is_some_and(|stem| {
        let stem = stem.to_string_lossy().to_lowercase();
        vibe::PROGRAMS.contains(&stem.as_str())
    })
}

async fn run_uv(
    cx: &Context,
    uv: &Path,
    args: &[&str],
    timeout: Duration,
) -> Result<CommandOutput, UpdateFailure> {
    let mut argv = vec![uv.as_os_str().to_owned()];
    argv.extend(args.iter().map(OsString::from));
    cx.run(
        &CommandSpec::new(argv)
            .timeout(timeout)
            .capture()
            .kill_tree(),
    )
    .await
}

fn owner(cx: &Context, manager: &str, executable: &Path) -> Value {
    json!({
        "manager": manager,
        "executable": shared::display_path(&cx.host, executable),
    })
}

fn unread(cx: &Context, uv: &Path, probe: Probe, reason: &'static str) -> Installed {
    let mut install = Installed::new(vibe::PACKAGE, cx.platform, uv.to_path_buf(), None, vibe::UV);
    install.probe = probe;
    install.probe_reason = Some(reason);
    install.owner = Some(owner(cx, vibe::UV, uv));
    install
}

fn unanswered(error: &UpdateFailure) -> Probe {
    if error.code == "timeout" {
        Probe::Timeout
    } else {
        Probe::Failed
    }
}

fn installed_elsewhere(cx: &Context) -> Option<Installed> {
    let copy = vibe::copies(&cx.host).into_iter().next()?;
    let owner = owner(cx, "other", &copy);
    let mut install = Installed::new(vibe::PACKAGE, cx.platform, copy, None, "unsupported");
    install.owner = Some(owner);
    Some(install)
}

fn left_broken(cx: &Context, uv: &Path, tool: &Path) -> Installed {
    let mut install = unread(cx, uv, Probe::Ok, BROKEN);
    install.owner = Some(owner(cx, vibe::UV, tool));
    install
}

async fn detect(cx: &Context) -> Option<Installed> {
    let host = &cx.host;
    let Some(uv) = vibe::uv(host) else {
        return installed_elsewhere(cx);
    };
    let failed = |probe, reason| Some(unread(cx, &uv, probe, reason));
    let version = match run_uv(cx, &uv, &vibe::LIST, PROBE).await {
        Ok(output) => match vibe::listed(&output.stdout) {
            Listed::Found(version) => version,
            Listed::Absent => {
                return match tool_folder(cx, &uv).await {
                    Ok(tool) if tool.is_dir() => Some(left_broken(cx, &uv, &tool)),
                    _ => installed_elsewhere(cx),
                };
            }
            Listed::Unreadable => return failed(Probe::Failed, "version_unparsed"),
        },
        Err(error) => return failed(unanswered(&error), "uv_tool_list_failed"),
    };
    let acp = match run_uv(cx, &uv, &vibe::BIN_DIR, PROBE).await {
        Ok(output) => vibe::acp_in(host, &output.stdout),
        Err(error) => return failed(unanswered(&error), "uv_tool_dir_failed"),
    };
    let Some(acp) = acp else {
        return failed(Probe::Failed, "vibe_acp_missing");
    };
    let others = other_copies(cx, &acp);
    let strays = cli::strays(cx, &others, &acp).await;
    let mut owner = owner(cx, vibe::UV, &acp);
    if let Some((first, stray)) = others
        .first()
        .zip(strays.first())
        .filter(|(_, stray)| stray["shadows"] == true)
    {
        owner["firstOnPath"] = shared::display_path(host, first).into();
        owner["firstOnPathVersion"] = stray["version"].clone();
    }
    if let Some(other) = t3_runs_instead(cx, &acp) {
        owner["t3Executable"] = shared::display_path(host, &other).into();
    }
    let mut install = Installed::new(vibe::PACKAGE, cx.platform, acp, Some(version), vibe::UV);
    install.strays = strays;
    install.owner = Some(owner);
    Some(install)
}

fn launchers(cx: &Context, acp: &Path) -> Vec<PathBuf> {
    acp.parent()
        .into_iter()
        .flat_map(|bin| {
            vibe::PROGRAMS
                .iter()
                .filter_map(|name| cx.host.program_in(bin, name, |_| true))
        })
        .collect()
}

fn uv_programs(cx: &Context, acp: &Path) -> HashSet<PathBuf> {
    launchers(cx, acp)
        .iter()
        .map(|program| processes::norm(program, cx.platform))
        .collect()
}

fn other_copies(cx: &Context, acp: &Path) -> Vec<PathBuf> {
    let ours = uv_programs(cx, acp);
    vibe::copies(&cx.host)
        .into_iter()
        .filter(|copy| !ours.contains(&processes::norm(copy, cx.platform)))
        .collect()
}

fn t3_runs_instead(cx: &Context, acp: &Path) -> Option<PathBuf> {
    let ours = uv_programs(cx, acp);
    crate::apps::t3_provider_configs(&cx.host)
        .iter()
        .filter_map(|config| {
            let from_registry = config["source"] != "local" && config["agentId"] == vibe::PACKAGE;
            let command = config["commandPath"].as_str().unwrap_or_default().trim();
            if command.is_empty() {
                return from_registry.then(|| vibe::t3_copies(&cx.host));
            }
            let program = Path::new(command);
            if !from_registry && !is_vibe(program) {
                return None;
            }
            if program.is_absolute() {
                Some(program.to_path_buf())
            } else {
                cx.host
                    .which(command)
                    .or_else(|| cx.host.which(program.file_stem()?.to_str()?))
            }
        })
        .find(|program| !ours.contains(&processes::norm(program, cx.platform)))
}

async fn newest(cx: &Context, remaining: Duration) -> Option<String> {
    let timeout = PYPI_TIMEOUT.min(remaining);
    let bytes = cx.system.fetch(PYPI, PYPI, PYPI_MAX, timeout).await.ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    vibe::release(value["info"]["version"].as_str())
}

fn left(deadline: Instant) -> Result<Duration, UpdateFailure> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        Err(UpdateFailure::new("timeout"))
    } else {
        Ok(left)
    }
}

async fn upgrade(cx: &Context, uv: &Path, deadline: Instant) -> Result<(), UpdateFailure> {
    let Err(first) = run_uv(cx, uv, &UPGRADE, left(deadline)?).await else {
        return Ok(());
    };
    if first.code == "timeout" {
        return Err(first);
    }
    match run_uv(cx, uv, &PYTHON, left(deadline)?).await {
        Ok(_) => run_uv(cx, uv, &UPGRADE, left(deadline)?).await.map(|_| ()),
        Err(error) if error.code == "timeout" => Err(error),
        Err(_) => Err(first),
    }
}

async fn listed(cx: &Context, uv: &Path) -> Listed {
    match run_uv(cx, uv, &vibe::LIST, PROBE).await {
        Ok(output) => vibe::listed(&output.stdout),
        Err(_) => Listed::Unreadable,
    }
}

fn version(listed: Listed) -> Option<String> {
    match listed {
        Listed::Found(version) => Some(version),
        Listed::Absent | Listed::Unreadable => None,
    }
}

async fn update(cx: &Context, install: &Installed) -> AppRow {
    let Some(uv) = vibe::uv(&cx.host) else {
        return row(
            install,
            Status::Failed,
            install.version.as_deref(),
            None,
            "version_unknown",
            false,
        );
    };
    let mut attempt = Attempt::default();
    match flow(cx, install, &uv, &mut attempt).await {
        Ok(row) => row,
        Err(mut error) => {
            cx.record(|record| record.installer_output(&error.output));
            let after = if attempt.started {
                listed(cx, &uv).await
            } else {
                Listed::Unreadable
            };
            if after == Listed::Absent {
                error.code = BROKEN;
            }
            release::failed(cx, install, attempt, error, async { version(after) }).await
        }
    }
}

async fn flow(
    cx: &Context,
    install: &Installed,
    uv: &Path,
    attempt: &mut Attempt,
) -> Result<AppRow, UpdateFailure> {
    let deadline = Instant::now() + UPDATE.min(cx.remaining());
    let newest = newest(cx, left(deadline)?).await;
    if newest.is_none() {
        cx.record(|record| record.note("pypi_unavailable"));
    }
    attempt.started = true;
    cx.phase("update");
    upgrade(cx, uv, deadline).await?;
    cx.phase("verify");
    let after = version(listed(cx, uv).await)
        .filter(|_| install.path.is_file())
        .ok_or_else(|| UpdateFailure::new("version_unknown"))?;
    attempt.observed = Some(after.clone());
    let below_newest = newest
        .as_deref()
        .is_some_and(|newest| change(Some(&after), newest) == Change::Up);
    let (status, code) = match change(install.version.as_deref(), &after) {
        Change::Down => return Err(UpdateFailure::new("version_went_down")),
        Change::Unknown => return Err(UpdateFailure::new("version_unknown")),
        Change::Up | Change::Same if below_newest => return Err(UpdateFailure::failed()),
        Change::Up => (Status::Updated, "vibe_updated"),
        Change::Same if newest.is_some() => (Status::Current, "current"),
        Change::Same => (Status::Unknown, "vibe_newest_unknown"),
    };
    Ok(row(
        install,
        status,
        install.version.as_deref(),
        Some(&after),
        code,
        true,
    ))
}
