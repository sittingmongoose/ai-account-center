use super::{
    AppRow, AppUpdater, BoxFuture, CommandOutput, CommandSpec, Context, Detection, FailureCause,
    Installed, Platform, Probe, ProcessTable, Status, UpdateFailure, shared,
};
use crate::apps::{VibeList, vibe_acp_in, vibe_list, vibe_uv};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    ffi::OsString,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::time::Instant;

const APP: &str = "mistral-vibe";
const PROBE: Duration = Duration::from_secs(20);
const UPDATE_CAP: Duration = Duration::from_secs(600);
const PYPI: &str = "https://pypi.org/pypi/mistral-vibe/json";
const PYPI_PREFIX: &str = "https://pypi.org/pypi/mistral-vibe/";
const PYPI_MAX: u64 = 4 * 1024 * 1024;
const PYPI_TIMEOUT: Duration = Duration::from_secs(20);
const PYTHON: &str = "cpython-3.14+gil";
const PYTHON_INSTALL: &str = "cpython-3.14";
const SETTINGS_LIMIT: u64 = 4 * 1024 * 1024;
const STEMS: [&str; 3] = ["vibe", "vibe-acp", "vibe-app-server"];

pub(super) static VIBE: Vibe = Vibe;

pub(super) struct Vibe;

impl AppUpdater for Vibe {
    fn app_id(&self) -> &'static str {
        APP
    }

    fn detect<'a>(&'a self, cx: &'a Context) -> BoxFuture<'a, Detection> {
        Box::pin(async move {
            match detect(cx).await {
                Some(install) => Detection::Found(Box::new(install)),
                None => Detection::Absent,
            }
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
            if cx.platform != Platform::Windows {
                return Ok(());
            }
            let Some(uv) = vibe_uv(&cx.host) else {
                return Err((Status::Unknown, "readiness_unknown"));
            };
            let Ok(bin) = bin_dir(cx, &uv).await else {
                return Err((Status::Unknown, "readiness_unknown"));
            };
            match cx.system.processes(cx.platform).await {
                Ok(table) if running_from_bin(&table, &bin) => {
                    cx.record(|record| {
                        record.blame(FailureCause::InUse, Some("vibe_running"))
                    });
                    Err((Status::ActionRequired, "in_use"))
                }
                Ok(_) => Ok(()),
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

fn windows(cx: &Context) -> bool {
    cx.platform == Platform::Windows
}

fn stem_of(path: &Path) -> String {
    path.file_stem()
        .map(|stem| stem.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn registry_root(cx: &Context) -> PathBuf {
    cx.host.home.join(".t3/tools/mistral-vibe")
}

fn in_registry(cx: &Context, path: &Path) -> bool {
    let root = registry_root(cx);
    crate::apps::within(path, &root, cx.platform)
        || crate::apps::within(&crate::apps::real(path), &crate::apps::real(&root), cx.platform)
}

fn folded(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

fn same_folder(cx: &Context, left: &Path, right: &Path) -> bool {
    if windows(cx) {
        folded(&crate::apps::real(left)) == folded(&crate::apps::real(right))
            || folded(left) == folded(right)
    } else {
        crate::apps::real(left) == crate::apps::real(right)
    }
}

fn same_path(cx: &Context, left: &Path, right: &Path) -> bool {
    if windows(cx) {
        folded(&crate::apps::real(left)) == folded(&crate::apps::real(right))
            || folded(left) == folded(right)
    } else {
        crate::apps::real(left) == crate::apps::real(right)
    }
}

fn inside_bin(cx: &Context, path: &Path, bin: &Path) -> bool {
    path.parent()
        .is_some_and(|parent| same_folder(cx, parent, bin))
        || crate::apps::within(&crate::apps::real(path), &crate::apps::real(bin), cx.platform)
}

fn copy_names(cx: &Context) -> Vec<String> {
    let mut names = Vec::new();
    for stem in STEMS {
        if windows(cx) {
            names.push(format!("{stem}.exe"));
        }
        names.push(stem.to_owned());
    }
    names
}

fn path_copies(cx: &Context) -> Vec<PathBuf> {
    let names = copy_names(cx);
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    for folder in cx.host.effective_path() {
        for name in &names {
            let candidate = folder.join(name);
            if !candidate.is_file() || in_registry(cx, &candidate) {
                continue;
            }
            let key = if windows(cx) {
                folded(&candidate)
            } else {
                crate::apps::real(&candidate).to_string_lossy().into_owned()
            };
            if seen.insert(key) {
                found.push(candidate);
            }
        }
    }
    found
}

async fn run_uv(
    cx: &Context,
    uv: &Path,
    tail: &[&str],
    label: &'static str,
    timeout: Duration,
    quiet: bool,
) -> Result<CommandOutput, UpdateFailure> {
    let mut argv: Vec<OsString> = vec![uv.as_os_str().to_owned(), "--color".into(), "never".into()];
    argv.extend(tail.iter().map(OsString::from));
    let mut spec = CommandSpec::new(argv)
        .timeout(timeout)
        .capture()
        .errors()
        .label(label);
    spec.quiet = quiet;
    cx.run(&spec).await
}

async fn bin_dir(cx: &Context, uv: &Path) -> Result<PathBuf, UpdateFailure> {
    let output = run_uv(
        cx,
        uv,
        &["tool", "dir", "--bin"],
        "uv tool dir --bin",
        PROBE,
        true,
    )
    .await?;
    let line = output.stdout.lines().next().unwrap_or_default().trim();
    let path = PathBuf::from(line);
    if path.is_absolute() && path.is_dir() {
        Ok(path)
    } else {
        Err(UpdateFailure::failed())
    }
}

async fn list_version(cx: &Context, uv: &Path) -> Result<VibeList, UpdateFailure> {
    let output = run_uv(cx, uv, &["tool", "list"], "uv tool list", PROBE, true).await?;
    Ok(vibe_list(&output.stdout))
}

async fn probed_version(cx: &Context, binary: &Path) -> Option<String> {
    if windows(cx)
        && !binary
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        return None;
    }
    let argv = vec![binary.as_os_str().to_owned(), "--version".into()];
    let mut spec = CommandSpec::new(argv)
        .timeout(PROBE)
        .capture()
        .errors()
        .label("vibe --version");
    spec.quiet = true;
    let output = cx.run(&spec).await.ok()?;
    let found = crate::apps::version(Some(&output.stdout))?;
    crate::apps::vibe_version_ok(&found).then_some(found)
}

fn location_word(cx: &Context, path: &Path) -> &'static str {
    if path.starts_with(cx.host.system("/usr/local")) {
        "usr-local"
    } else if path.starts_with(cx.host.system("/opt/homebrew"))
        || path.starts_with(cx.host.system("/home/linuxbrew"))
    {
        "homebrew"
    } else if path.starts_with(cx.host.home.join(".bun")) {
        "bun"
    } else if path.starts_with(&cx.host.home)
        && crate::apps::real(path)
            .to_string_lossy()
            .contains("node_modules")
    {
        "user-npm"
    } else {
        "other"
    }
}

struct Copy {
    path: PathBuf,
    version: Option<String>,
    shadows: bool,
}

async fn stray_copies(cx: &Context, bin: &Path, copies: &[PathBuf]) -> Vec<Copy> {
    let folders: Vec<PathBuf> = cx
        .host
        .effective_path()
        .iter()
        .map(|folder| crate::apps::real(folder))
        .collect();
    let bin_at = folders
        .iter()
        .position(|folder| same_folder(cx, folder, bin));
    let mut strays = Vec::new();
    for copy in copies.iter().filter(|copy| !inside_bin(cx, copy, bin)) {
        if strays.len() >= 4 {
            break;
        }
        let at = copy
            .parent()
            .map(crate::apps::real)
            .and_then(|parent| folders.iter().position(|folder| *folder == parent));
        let shadows = match (at, bin_at) {
            (Some(at), Some(bin_at)) => at < bin_at,
            (Some(_), None) => true,
            _ => false,
        };
        let version = if shadows {
            probed_version(cx, copy).await
        } else {
            None
        };
        strays.push(Copy {
            path: copy.clone(),
            version,
            shadows,
        });
    }
    strays
}

fn expand_home(cx: &Context, text: &str) -> PathBuf {
    if let Some(rest) = text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\")) {
        return cx.host.home.join(rest);
    }
    PathBuf::from(text)
}

fn t3_other_copy(cx: &Context, bin: &Path, copies: &[PathBuf]) -> Option<PathBuf> {
    let settings = crate::apps::read_json(
        &cx.host.home.join(".t3/userdata/settings.json"),
        SETTINGS_LIMIT,
    )?;
    let instances = settings["providerInstances"].as_object()?;
    for (key, instance) in instances {
        if instance["enabled"] == false {
            continue;
        }
        let config = instance.get("config").filter(|config| config.is_object());
        let field = |name: &str| {
            config
                .and_then(|config| config.get(name))
                .or_else(|| instance.get(name))
        };
        let named = [Some(key.as_str())]
            .into_iter()
            .chain(
                ["displayName", "driver", "label"]
                    .iter()
                    .map(|name| instance[name].as_str()),
            )
            .flatten()
            .any(|text| {
                let text = text.to_lowercase();
                text.contains("vibe") || text.contains("mistral")
            });
        let mut candidates: Vec<&str> = Vec::new();
        if let Some(command) = field("commandPath").and_then(Value::as_str) {
            candidates.push(command);
        }
        if let Some(args) = field("commandArgs").and_then(Value::as_array) {
            candidates.extend(args.iter().take(16).filter_map(Value::as_str));
        }
        let mut judged = false;
        for candidate in candidates {
            if candidate.len() > 1024
                || candidate.contains('$')
                || !STEMS.contains(&stem_of(Path::new(candidate)).as_str())
            {
                continue;
            }
            judged = true;
            if candidate.contains(['/', '\\']) {
                let path = expand_home(cx, candidate);
                if !path.is_absolute() {
                    continue;
                }
                if in_registry(cx, &path) || !inside_bin(cx, &path, bin) {
                    return Some(path);
                }
            } else if let Some(found) = copies
                .iter()
                .find(|copy| stem_of(copy) == stem_of(Path::new(candidate)))
                && !inside_bin(cx, found, bin)
            {
                return Some(found.clone());
            }
        }
        if named
            && !judged
            && let Some(source) = field("source").and_then(Value::as_str)
            && source != "local"
        {
            return Some(registry_root(cx));
        }
    }
    None
}

fn owner_for(
    cx: &Context,
    acp: &Path,
    copies: &[PathBuf],
    strays: &[Copy],
    other: Option<&Path>,
) -> Value {
    let mut value = json!({
        "manager": "uv",
        "executable": shared::display_path(&cx.host, acp),
        "onPath": copies.iter().any(|copy| {
            copy.parent().is_some_and(|parent| {
                acp.parent()
                    .is_some_and(|bin| same_folder(cx, parent, bin))
            })
        }),
        "copies": copies.len().min(32),
    });
    if let Some(first) = copies
        .first()
        .filter(|first| !acp.parent().is_some_and(|bin| inside_bin(cx, first, bin)))
    {
        value["firstOnPath"] = Value::String(shared::display_path(&cx.host, first));
        if let Some(version) = strays
            .iter()
            .find(|stray| stray.path == *first)
            .and_then(|stray| stray.version.clone())
        {
            value["firstOnPathVersion"] = Value::String(version);
        }
    }
    if let Some(other) = other {
        value["t3Executable"] = Value::String(shared::display_path(&cx.host, other));
    }
    value
}

fn failed_install(
    cx: &Context,
    path: PathBuf,
    version: Option<String>,
    probe: Probe,
    reason: &'static str,
) -> Installed {
    let mut install = Installed::new(APP, cx.platform, path.clone(), version, "uv");
    install.probe = probe;
    install.probe_reason = Some(reason);
    install.owner = Some(json!({
        "manager": "uv",
        "executable": shared::display_path(&cx.host, &path),
    }));
    install
}

async fn unsupported_install(cx: &Context, copy: PathBuf, copies: &[PathBuf]) -> Installed {
    let version = probed_version(cx, &copy).await;
    let mut install = Installed::new(APP, cx.platform, copy.clone(), version, "unsupported");
    install.owner = Some(json!({
        "manager": "other",
        "executable": shared::display_path(&cx.host, &copy),
        "onPath": true,
        "copies": copies.len().min(32),
    }));
    install
}

fn fallback_entry(cx: &Context, uv: &Path) -> PathBuf {
    vibe_acp_in(&cx.host.home.join(".local/bin"), windows(cx)).unwrap_or_else(|| uv.to_path_buf())
}

async fn detect(cx: &Context) -> Option<Installed> {
    let copies = path_copies(cx);
    let Some(uv) = vibe_uv(&cx.host) else {
        return match copies.first().cloned() {
            Some(first) => Some(unsupported_install(cx, first, &copies).await),
            None => None,
        };
    };
    let bin = match bin_dir(cx, &uv).await {
        Ok(bin) => bin,
        Err(error) if error.code == "timeout" => {
            return Some(failed_install(
                cx,
                fallback_entry(cx, &uv),
                None,
                Probe::Timeout,
                "uv_tool_dir_timeout",
            ));
        }
        Err(_) => {
            return Some(failed_install(
                cx,
                fallback_entry(cx, &uv),
                None,
                Probe::Failed,
                "uv_tool_dir_failed",
            ));
        }
    };
    let listed = match list_version(cx, &uv).await {
        Ok(listed) => listed,
        Err(error) if error.code == "timeout" => {
            return Some(failed_install(
                cx,
                vibe_acp_in(&bin, windows(cx)).unwrap_or_else(|| fallback_entry(cx, &uv)),
                None,
                Probe::Timeout,
                "uv_tool_list_timeout",
            ));
        }
        Err(_) => {
            return Some(failed_install(
                cx,
                vibe_acp_in(&bin, windows(cx)).unwrap_or_else(|| fallback_entry(cx, &uv)),
                None,
                Probe::Failed,
                "uv_tool_list_failed",
            ));
        }
    };
    let found = match listed {
        VibeList::Absent => {
            return match copies
                .iter()
                .find(|copy| !inside_bin(cx, copy, &bin))
                .cloned()
            {
                Some(first) => Some(unsupported_install(cx, first, &copies).await),
                None => None,
            };
        }
        VibeList::Unreadable => {
            return Some(failed_install(
                cx,
                vibe_acp_in(&bin, windows(cx)).unwrap_or_else(|| fallback_entry(cx, &uv)),
                None,
                Probe::Failed,
                "version_unparsed",
            ));
        }
        VibeList::Found(found) => found,
    };
    let Some(acp) = vibe_acp_in(&bin, windows(cx)) else {
        return Some(failed_install(
            cx,
            fallback_entry(cx, &uv),
            Some(found),
            Probe::Failed,
            "vibe_acp_missing",
        ));
    };
    let strays = stray_copies(cx, &bin, &copies).await;
    let other = t3_other_copy(cx, &bin, &copies);
    if other.is_some() {
        cx.record(|record| record.note("t3_runs_another_copy"));
    }
    let mut install = Installed::new(APP, cx.platform, acp.clone(), Some(found), "uv");
    install.package_root = Some(bin);
    install.owner = Some(owner_for(cx, &acp, &copies, &strays, other.as_deref()));
    install.strays = strays
        .iter()
        .map(|stray| {
            json!({
                "location": location_word(cx, &stray.path),
                "version": stray.version,
                "shadows": stray.shadows,
            })
        })
        .collect();
    Some(install)
}

fn running_from_bin(table: &ProcessTable, bin: &Path) -> bool {
    table.items.iter().any(|process| {
        let exe = Path::new(&process.exe);
        STEMS.contains(&stem_of(exe).as_str())
            && exe.parent().is_some_and(|parent| {
                folded(&crate::apps::real(parent)) == folded(&crate::apps::real(bin))
                    || folded(parent) == folded(bin)
            })
    })
}

#[derive(Debug, PartialEq, Eq)]
enum Change {
    Up,
    Same,
    Down,
    Unknown,
}

fn change(before: Option<&str>, after: &str) -> Change {
    let (Ok(before), Ok(after)) = (
        before
            .map(shared::npm_version_key)
            .unwrap_or_else(|| Err(UpdateFailure::failed())),
        shared::npm_version_key(after),
    ) else {
        return Change::Unknown;
    };
    match after.cmp(&before) {
        std::cmp::Ordering::Less => Change::Down,
        std::cmp::Ordering::Greater => Change::Up,
        std::cmp::Ordering::Equal => Change::Same,
    }
}

fn below(left: &str, right: &str) -> Option<bool> {
    match (
        shared::npm_version_key(left),
        shared::npm_version_key(right),
    ) {
        (Ok(left), Ok(right)) => Some(left < right),
        _ => None,
    }
}

fn row(
    install: &Installed,
    status: Status,
    before: Option<&str>,
    after: Option<&str>,
    code: &str,
    attempted: bool,
) -> AppRow {
    let row = AppRow::of(install, status, before, after, code);
    if attempted { row.attempted(0) } else { row }
}

fn left(cx: &Context, deadline: Instant) -> Result<Duration, UpdateFailure> {
    let left = cx
        .remaining()
        .min(deadline.saturating_duration_since(Instant::now()));
    if left.is_zero() {
        Err(UpdateFailure::new("timeout"))
    } else {
        Ok(left)
    }
}

async fn newest(cx: &Context, deadline: Instant) -> Option<String> {
    let timeout = PYPI_TIMEOUT.min(left(cx, deadline).ok()?);
    let bytes = cx
        .system
        .fetch(PYPI, PYPI_PREFIX, PYPI_MAX, timeout)
        .await
        .ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    let found = value["info"]["version"].as_str()?.to_owned();
    (crate::apps::vibe_version_ok(&found) && shared::npm_version_key(&found).is_ok())
        .then_some(found)
}

async fn upgrade_once(
    cx: &Context,
    uv: &Path,
    deadline: Instant,
) -> Result<(), UpdateFailure> {
    run_uv(
        cx,
        uv,
        &["tool", "upgrade", "--python", PYTHON, "mistral-vibe"],
        "uv tool upgrade mistral-vibe",
        left(cx, deadline)?,
        false,
    )
    .await
    .map(|_| ())
}

async fn upgrade(cx: &Context, uv: &Path, deadline: Instant) -> Result<(), UpdateFailure> {
    match upgrade_once(cx, uv, deadline).await {
        Ok(()) => Ok(()),
        Err(error) if error.code == "timeout" => Err(error),
        Err(first) => {
            match run_uv(
                cx,
                uv,
                &["python", "install", PYTHON_INSTALL],
                "uv python install cpython-3.14",
                left(cx, deadline)?,
                false,
            )
            .await
            {
                Ok(_) => upgrade_once(cx, uv, deadline).await,
                Err(error) if error.code == "timeout" => Err(error),
                Err(_) => Err(first),
            }
        }
    }
}

async fn current_version(cx: &Context, uv: &Path) -> Option<String> {
    match list_version(cx, uv).await {
        Ok(VibeList::Found(found)) => Some(found),
        _ => None,
    }
}

enum Shadow {
    Older,
    Unknown,
}

fn shadow_block(install: &Installed, after: &str) -> Option<Shadow> {
    for stray in &install.strays {
        if stray["shadows"] != true {
            continue;
        }
        let Some(version) = stray["version"].as_str() else {
            return Some(Shadow::Unknown);
        };
        match below(version, after) {
            Some(true) => return Some(Shadow::Older),
            Some(false) => {}
            None => return Some(Shadow::Unknown),
        }
    }
    None
}

#[derive(Default)]
struct Attempt {
    started: bool,
    observed: Option<String>,
}

async fn update(cx: &Context, install: &Installed) -> AppRow {
    let before = install.version.clone();
    let mut attempt = Attempt::default();
    cx.record(|record| record.owner = install.owner.clone());
    match flow(cx, install, &mut attempt).await {
        Ok(row) => row,
        Err(error) => failed(cx, install, before, attempt, error).await,
    }
}

async fn flow(
    cx: &Context,
    install: &Installed,
    attempt: &mut Attempt,
) -> Result<AppRow, UpdateFailure> {
    let deadline = Instant::now() + UPDATE_CAP.min(cx.remaining());
    if left(cx, deadline).is_err() {
        return Err(UpdateFailure::new("timeout"));
    }
    let Some(uv) = vibe_uv(&cx.host) else {
        return Err(UpdateFailure::new("version_unknown"));
    };
    let Ok(bin) = bin_dir(cx, &uv).await else {
        return Err(UpdateFailure::new("version_unknown"));
    };
    if vibe_acp_in(&bin, windows(cx)).is_none_or(|acp| !same_path(cx, &install.path, &acp)) {
        return Err(UpdateFailure::new("version_unknown"));
    }
    let newest = newest(cx, deadline).await;
    if newest.is_none() {
        cx.record(|record| record.note("pypi_unavailable"));
    }
    attempt.started = true;
    cx.phase("update");
    upgrade(cx, &uv, deadline).await?;
    cx.phase("verify");
    let after = current_version(cx, &uv).await;
    let Some(after) = after.filter(|_| vibe_acp_in(&bin, windows(cx)).is_some()) else {
        return Err(UpdateFailure::new("version_unknown"));
    };
    attempt.observed = Some(after.clone());
    let before = install.version.as_deref();
    let after_text = after.as_str();
    match change(before, after_text) {
        Change::Down => Err(UpdateFailure::new("version_went_down")),
        Change::Unknown => Err(UpdateFailure::new("version_unknown")),
        Change::Up => {
            if newest
                .as_deref()
                .is_some_and(|newest| below(after_text, newest) == Some(true))
            {
                return Err(UpdateFailure::failed());
            }
            Ok(row(
                install,
                Status::Updated,
                before,
                Some(after_text),
                "vibe_updated",
                true,
            ))
        }
        Change::Same => {
            if newest.as_deref().is_some_and(|newest| {
                before.is_some_and(|before| below(before, newest) == Some(true))
            }) {
                return Err(UpdateFailure::failed());
            }
            match shadow_block(install, after_text) {
                Some(Shadow::Older) => Ok(row(
                    install,
                    Status::ActionRequired,
                    before,
                    Some(after_text),
                    "older_copy_first",
                    true,
                )),
                Some(Shadow::Unknown) => Ok(row(
                    install,
                    Status::Unknown,
                    before,
                    Some(after_text),
                    "readiness_unknown",
                    true,
                )),
                None => Ok(row(
                    install,
                    Status::Current,
                    before,
                    Some(after_text),
                    "current",
                    true,
                )),
            }
        }
    }
}

async fn failed(
    cx: &Context,
    install: &Installed,
    before: Option<String>,
    attempt: Attempt,
    error: UpdateFailure,
) -> AppRow {
    if !error.output.is_empty() {
        cx.record(|record| record.installer_output(&error.output));
    }
    if let Some(cause) = error.cause {
        cx.record(|record| record.blame(cause, error.reason));
    }
    let after = match (attempt.observed, attempt.started) {
        (Some(observed), _) => Some(observed),
        (None, false) => before.clone(),
        (None, true) => match vibe_uv(&cx.host) {
            Some(uv) => current_version(cx, &uv).await,
            None => None,
        },
    };
    let before = before.as_deref();
    let after = after.as_deref();
    let went_down = before
        .zip(after)
        .is_some_and(|(before, after)| change(Some(before), after) == Change::Down);
    row(
        install,
        Status::Failed,
        before,
        after,
        if went_down {
            "version_went_down"
        } else {
            error.code
        },
        attempt.started,
    )
}

#[cfg(test)]
mod tests {
    use super::super::{Shared, System, attempt, updater};
    use super::*;
    use crate::apps::updater::tests::{FakeSystem, host};
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    const OLD: &str = "3.2.3";
    const NEW: &str = "3.2.4";

    #[derive(Default)]
    struct Plan {
        listed: Option<String>,
        raw_list: Option<String>,
        after_raw: Option<String>,
        upgraded: bool,
        upgrade_to: Option<String>,
        upgrade_failures: u32,
        upgrade_timeout: bool,
        list_timeout: bool,
        python_calls: u32,
        stray_versions: HashMap<PathBuf, String>,
    }

    struct Rig {
        uv: PathBuf,
        bin: PathBuf,
        acp: PathBuf,
        home: PathBuf,
    }

    fn executable(path: &Path) {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).expect("folder");
        }
        std::fs::write(path, "fixture").expect("write");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
                .expect("mode");
        }
    }

    fn rig(root: &Path, platform: Platform, custom_bin: bool) -> Rig {
        let home = root.join("home");
        let windows = platform == Platform::Windows;
        let uv = home
            .join(".local/bin")
            .join(if windows { "uv.exe" } else { "uv" });
        executable(&uv);
        let bin = if custom_bin {
            home.join("uv-bin")
        } else {
            home.join(".local/bin")
        };
        let acp = bin.join(if windows { "vibe-acp.exe" } else { "vibe-acp" });
        executable(&acp);
        executable(&bin.join(if windows { "vibe.exe" } else { "vibe" }));
        Rig {
            uv,
            bin,
            acp,
            home,
        }
    }

    fn uv_system(rig: &Rig, plan: Arc<Mutex<Plan>>) -> Arc<FakeSystem> {
        let uv = rig.uv.clone();
        let bin = rig.bin.clone();
        FakeSystem::answering(move |spec| {
            let argv: Vec<String> = spec
                .argv
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            if Path::new(&spec.argv[0]) == uv.as_path() {
                assert_eq!(
                    &argv[1..3],
                    ["--color", "never"],
                    "uv color stays off: {argv:?}"
                );
                let tail = &argv[3..];
                let mut plan = plan.lock().expect("plan");
                if tail == ["tool", "dir", "--bin"] {
                    return Ok(CommandOutput {
                        stdout: format!("{}\n", bin.to_string_lossy()),
                    });
                }
                if tail == ["tool", "list"] {
                    if plan.list_timeout {
                        return Err(UpdateFailure::new("timeout"));
                    }
                    if plan.upgraded
                        && let Some(raw) = &plan.after_raw
                    {
                        return Ok(CommandOutput {
                            stdout: raw.clone(),
                        });
                    }
                    if let Some(raw) = &plan.raw_list {
                        return Ok(CommandOutput {
                            stdout: raw.clone(),
                        });
                    }
                    return Ok(CommandOutput {
                        stdout: match &plan.listed {
                            Some(version) => {
                                format!("mistral-vibe v{version}\n- vibe\n- vibe-acp\n")
                            }
                            None => "other-tool v1.0.0\n- other\n".into(),
                        },
                    });
                }
                if tail == ["tool", "upgrade", "--python", PYTHON, "mistral-vibe"] {
                    assert_eq!(spec.label, Some("uv tool upgrade mistral-vibe"));
                    if plan.upgrade_timeout {
                        return Err(UpdateFailure::new("timeout"));
                    }
                    if plan.upgrade_failures > 0 {
                        plan.upgrade_failures -= 1;
                        plan.upgraded = true;
                        return Err(UpdateFailure {
                            output: "error: no Python 3.14 interpreter found".into(),
                            exit_code: Some(2),
                            ..UpdateFailure::failed()
                        });
                    }
                    plan.upgraded = true;
                    if let Some(to) = plan.upgrade_to.clone() {
                        plan.listed = Some(to);
                    }
                    return Ok(CommandOutput::default());
                }
                if tail == ["python", "install", PYTHON_INSTALL] {
                    plan.python_calls += 1;
                    return Ok(CommandOutput::default());
                }
                panic!("unexpected uv call: {argv:?}");
            }
            assert_eq!(argv.last().map(String::as_str), Some("--version"), "{argv:?}");
            let plan = plan.lock().expect("plan");
            match plan.stray_versions.get(Path::new(&spec.argv[0])) {
                Some(version) => Ok(CommandOutput {
                    stdout: format!("vibe {version}\n"),
                }),
                None => Err(UpdateFailure::failed()),
            }
        })
    }

    fn context_with(
        root: &Path,
        platform: Platform,
        path: Vec<PathBuf>,
        system: Arc<dyn System>,
    ) -> Context {
        let mut owner = Arc::into_inner(host(root, platform)).expect("host");
        owner.path = path;
        Context::new(
            platform,
            Arc::new(owner),
            system,
            Arc::new(Shared::default()),
            Instant::now() + Duration::from_secs(120),
            root.join("stage"),
            root.join("state"),
            || false,
            |_| {},
        )
    }

    fn pypi(version: &str) -> Vec<u8> {
        format!("{{\"info\":{{\"name\":\"mistral-vibe\",\"version\":\"{version}\"}}}}").into_bytes()
    }

    fn plan(listed: Option<&str>) -> Arc<Mutex<Plan>> {
        Arc::new(Mutex::new(Plan {
            listed: listed.map(str::to_owned),
            ..Plan::default()
        }))
    }

    fn tails(system: &FakeSystem) -> Vec<String> {
        system
            .runs
            .lock()
            .expect("runs")
            .iter()
            .map(|argv| {
                argv.iter()
                    .skip(1)
                    .map(|arg| arg.to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect()
    }

    fn vibe_updater() -> &'static dyn AppUpdater {
        updater(APP).expect("Mistral Vibe has an updater")
    }

    #[test]
    fn version_changes_read_semver_only() {
        assert_eq!(change(Some(OLD), NEW), Change::Up);
        assert_eq!(change(Some(NEW), NEW), Change::Same);
        assert_eq!(change(Some(NEW), OLD), Change::Down);
        assert_eq!(change(Some("3.2.9"), "3.2.10"), Change::Up);
        assert_eq!(change(None, NEW), Change::Unknown);
        assert_eq!(change(Some("banana"), NEW), Change::Unknown);
        assert_eq!(change(Some(OLD), "3.2"), Change::Unknown);
        assert_eq!(below(OLD, NEW), Some(true));
        assert_eq!(below(NEW, OLD), Some(false));
        assert_eq!(below("banana", NEW), None);
    }

    #[tokio::test]
    async fn an_up_to_date_uv_vibe_is_current_and_an_older_one_updates_to_the_pypi_version() {
        for (listed, upgraded_to, status, code, after) in [
            (NEW, None, "current", "current", NEW),
            (OLD, Some(NEW), "updated", "vibe_updated", NEW),
        ] {
            let root = tempfile::tempdir().expect("root");
            let rig = rig(root.path(), Platform::Ubuntu, false);
            let plan = plan(Some(listed));
            plan.lock().expect("plan").upgrade_to = upgraded_to.map(str::to_owned);
            let system = uv_system(&rig, plan.clone()).with_fetch(pypi(NEW));
            let cx = context_with(
                root.path(),
                Platform::Ubuntu,
                vec![rig.bin.clone()],
                system.clone(),
            );
            let row = attempt(vibe_updater(), &cx).await.to_value();
            assert_eq!(
                (
                    row["status"].as_str(),
                    row["messageCode"].as_str(),
                    row["previousVersion"].as_str(),
                    row["version"].as_str(),
                    row["manager"].as_str(),
                ),
                (Some(status), Some(code), Some(listed), Some(after), Some("uv")),
                "{listed}"
            );
            assert_eq!(row["updateAttempted"], true);
            assert_eq!(
                tails(&system)
                    .iter()
                    .filter(|tail| tail.contains("tool upgrade"))
                    .count(),
                1
            );
            assert_eq!(
                system.fetches.lock().expect("fetches").as_slice(),
                [(PYPI.to_owned(), PYPI_MAX, PYPI_TIMEOUT.as_secs())]
            );
            assert_eq!(plan.lock().expect("plan").python_calls, 0);
        }
    }

    #[tokio::test]
    async fn the_per_user_uv_is_found_when_it_is_not_on_path() {
        let root = tempfile::tempdir().expect("root");
        let rig = rig(root.path(), Platform::Ubuntu, true);
        let system = uv_system(&rig, plan(Some(NEW))).with_fetch(pypi(NEW));
        let cx = context_with(
            root.path(),
            Platform::Ubuntu,
            vec![rig.bin.clone()],
            system,
        );
        let row = attempt(vibe_updater(), &cx).await.to_value();
        assert_eq!(
            (row["status"].as_str(), row["version"].as_str()),
            (Some("current"), Some(NEW))
        );
    }

    #[tokio::test]
    async fn a_python_314_install_retries_a_failed_upgrade_once() {
        let root = tempfile::tempdir().expect("root");
        let rig = rig(root.path(), Platform::Ubuntu, false);
        let plan = plan(Some(OLD));
        {
            let mut plan = plan.lock().expect("plan");
            plan.upgrade_to = Some(NEW.to_owned());
            plan.upgrade_failures = 1;
        }
        let system = uv_system(&rig, plan.clone()).with_fetch(pypi(NEW));
        let cx = context_with(
            root.path(),
            Platform::Ubuntu,
            vec![rig.bin.clone()],
            system.clone(),
        );
        let row = attempt(vibe_updater(), &cx).await.to_value();
        assert_eq!(
            (row["status"].as_str(), row["version"].as_str()),
            (Some("updated"), Some(NEW))
        );
        let calls: Vec<&str> = tails(&system)
            .iter()
            .map(String::as_str)
            .filter(|tail| tail.contains("upgrade") || tail.contains("python install"))
            .collect();
        assert_eq!(
            calls,
            [
                "--color never tool upgrade --python cpython-3.14+gil mistral-vibe",
                "--color never python install cpython-3.14",
                "--color never tool upgrade --python cpython-3.14+gil mistral-vibe",
            ]
        );
        assert_eq!(plan.lock().expect("plan").python_calls, 1);
    }

    #[tokio::test]
    async fn an_upgrade_that_stays_below_the_newest_version_fails_honestly() {
        for (listed, upgraded_to, code, after) in [
            (OLD, None, "update_failed", OLD),
            ("3.2.2", Some(OLD), "update_failed", OLD),
            (NEW, Some(OLD), "version_went_down", OLD),
        ] {
            let root = tempfile::tempdir().expect("root");
            let rig = rig(root.path(), Platform::Ubuntu, false);
            let plan = plan(Some(listed));
            plan.lock().expect("plan").upgrade_to = upgraded_to.map(str::to_owned);
            let system = uv_system(&rig, plan).with_fetch(pypi(NEW));
            let cx = context_with(
                root.path(),
                Platform::Ubuntu,
                vec![rig.bin.clone()],
                system,
            );
            let row = attempt(vibe_updater(), &cx).await.to_value();
            assert_eq!(
                (
                    row["status"].as_str(),
                    row["messageCode"].as_str(),
                    row["version"].as_str(),
                ),
                (Some("failed"), Some(code), Some(after)),
                "{listed} to {upgraded_to:?}"
            );
            assert_eq!(row["updateAttempted"], true);
        }
    }

    #[tokio::test]
    async fn a_second_upgrade_failure_keeps_the_installers_words() {
        let root = tempfile::tempdir().expect("root");
        let rig = rig(root.path(), Platform::Ubuntu, false);
        let plan = plan(Some(OLD));
        plan.lock().expect("plan").upgrade_failures = 2;
        let system = uv_system(&rig, plan.clone()).with_fetch(pypi(NEW));
        let cx = context_with(
            root.path(),
            Platform::Ubuntu,
            vec![rig.bin.clone()],
            system,
        );
        let row = attempt(vibe_updater(), &cx).await.to_value();
        assert_eq!(
            (row["status"].as_str(), row["messageCode"].as_str()),
            (Some("failed"), Some("update_failed"))
        );
        assert_eq!(plan.lock().expect("plan").python_calls, 1);
        assert_eq!(row["diagnostics"]["tool"], "uv");
        assert_eq!(
            row["diagnostics"]["output"],
            "error: no Python 3.14 interpreter found"
        );
    }

    #[tokio::test]
    async fn timeouts_and_unreadable_versions_stay_unknown_or_fail_without_inventing() {
        let root = tempfile::tempdir().expect("root");
        let rig = rig(root.path(), Platform::Ubuntu, false);
        let plan = plan(Some(NEW));
        plan.lock().expect("plan").list_timeout = true;
        let system = uv_system(&rig, plan);
        let cx = context_with(root.path(), Platform::Ubuntu, vec![rig.bin.clone()], system);
        let row = attempt(vibe_updater(), &cx).await.to_value();
        assert_eq!(
            (row["status"].as_str(), row["messageCode"].as_str()),
            (Some("unknown"), Some("check_timeout"))
        );

        let root = tempfile::tempdir().expect("root");
        let rig = rig(root.path(), Platform::Ubuntu, false);
        let plan = plan(Some(OLD));
        plan.lock().expect("plan").upgrade_timeout = true;
        let system = uv_system(&rig, plan.clone()).with_fetch(pypi(NEW));
        let cx = context_with(
            root.path(),
            Platform::Ubuntu,
            vec![rig.bin.clone()],
            system,
        );
        let row = attempt(vibe_updater(), &cx).await.to_value();
        assert_eq!(
            (row["status"].as_str(), row["messageCode"].as_str()),
            (Some("failed"), Some("timeout"))
        );
        assert_eq!(plan.lock().expect("plan").python_calls, 0);

        let root = tempfile::tempdir().expect("root");
        let rig = rig(root.path(), Platform::Ubuntu, false);
        let plan = plan(Some(NEW));
        plan.lock().expect("plan").raw_list = Some("mistral-vibe vbanana\n- vibe\n".into());
        let system = uv_system(&rig, plan);
        let cx = context_with(root.path(), Platform::Ubuntu, vec![rig.bin.clone()], system);
        let row = attempt(vibe_updater(), &cx).await.to_value();
        assert_eq!(
            (row["status"].as_str(), row["messageCode"].as_str()),
            (Some("unknown"), Some("readiness_unknown"))
        );

        let root = tempfile::tempdir().expect("root");
        let rig = rig(root.path(), Platform::Ubuntu, false);
        let plan = plan(Some(OLD));
        plan.lock().expect("plan").after_raw = Some("mistral-vibe vbanana\n- vibe\n".into());
        let system = uv_system(&rig, plan).with_fetch(pypi(NEW));
        let cx = context_with(
            root.path(),
            Platform::Ubuntu,
            vec![rig.bin.clone()],
            system,
        );
        let row = attempt(vibe_updater(), &cx).await.to_value();
        assert_eq!(
            (row["status"].as_str(), row["messageCode"].as_str()),
            (Some("failed"), Some("version_unknown"))
        );
        assert_eq!(row["version"], Value::Null);
    }

    #[tokio::test]
    async fn an_unreachable_pypi_leaves_the_newest_version_unknown_and_uv_still_decides() {
        for timeout in [false, true] {
            let root = tempfile::tempdir().expect("root");
            let rig = rig(root.path(), Platform::Ubuntu, false);
            let system = uv_system(&rig, plan(Some(NEW)));
            let system = if timeout {
                system.with_fetch_timeout()
            } else {
                system
            };
            let cx = context_with(
                root.path(),
                Platform::Ubuntu,
                vec![rig.bin.clone()],
                system,
            );
            let row = attempt(vibe_updater(), &cx).await.to_value();
            assert_eq!(
                (
                    row["status"].as_str(),
                    row["messageCode"].as_str(),
                    row["version"].as_str(),
                ),
                (Some("current"), Some("current"), Some(NEW)),
                "timeout {timeout}"
            );
            assert_eq!(row["diagnostics"]["notes"], json!(["pypi_unavailable"]));
        }
    }

    #[tokio::test]
    async fn missing_uv_acp_and_install_states_are_reported_apart() {
        let root = tempfile::tempdir().expect("root");
        let rig = rig(root.path(), Platform::Ubuntu, false);
        let system = uv_system(&rig, plan(None));
        let cx = context_with(root.path(), Platform::Ubuntu, vec![], system.clone());
        let row = attempt(vibe_updater(), &cx).await.to_value();
        assert_eq!(row["status"], "not_installed");
        assert!(
            tails(&system)
                .iter()
                .all(|tail| !tail.contains("upgrade")),
            "{:?}",
            tails(&system)
        );

        let root = tempfile::tempdir().expect("root");
        std::fs::create_dir_all(root.path().join("home")).expect("home");
        let system = FakeSystem::answering(|_| panic!("nothing runs without uv"));
        let cx = context_with(root.path(), Platform::Ubuntu, vec![], system);
        let row = attempt(vibe_updater(), &cx).await.to_value();
        assert_eq!(row["status"], "not_installed");

        let root = tempfile::tempdir().expect("root");
        let rig = rig(root.path(), Platform::Ubuntu, false);
        std::fs::remove_file(&rig.acp).expect("remove acp");
        let system = uv_system(&rig, plan(Some(NEW)));
        let cx = context_with(root.path(), Platform::Ubuntu, vec![rig.bin.clone()], system);
        let row = attempt(vibe_updater(), &cx).await.to_value();
        assert_eq!(
            (row["status"].as_str(), row["messageCode"].as_str()),
            (Some("unknown"), Some("readiness_unknown"))
        );
        assert_eq!(
            row["diagnostics"]["reason"],
            "vibe_acp_missing",
            "{row}"
        );
    }

    #[tokio::test]
    async fn a_vibe_installed_another_way_is_unsupported_and_named() {
        for with_uv in [true, false] {
            let root = tempfile::tempdir().expect("root");
            let rig = rig(root.path(), Platform::Ubuntu, true);
            if !with_uv {
                std::fs::remove_file(&rig.uv).expect("remove uv");
            }
            let brew = root.path().join("system/opt/homebrew/bin");
            let copy = brew.join("vibe");
            executable(&copy);
            let plan = plan(None);
            plan.lock()
                .expect("plan")
                .stray_versions
                .insert(copy.clone(), NEW.to_owned());
            let system = uv_system(&rig, plan);
            let cx = context_with(
                root.path(),
                Platform::Ubuntu,
                vec![brew.clone()],
                system.clone(),
            );
            let row = attempt(vibe_updater(), &cx).await.to_value();
            assert_eq!(
                (row["status"].as_str(), row["messageCode"].as_str()),
                (Some("failed"), Some("unsupported")),
                "with uv {with_uv}"
            );
            assert_eq!(row["manager"], "unsupported");
            assert_eq!(
                row["diagnostics"]["owner"]["executable"],
                shared::display_path(&cx.host, &copy)
            );
            assert!(
                tails(&system)
                    .iter()
                    .all(|tail| !tail.contains("upgrade")),
                "{:?}",
                tails(&system)
            );
        }
    }

    #[tokio::test]
    async fn a_t3_registry_copy_alone_is_never_the_uv_install() {
        let root = tempfile::tempdir().expect("root");
        let rig = rig(root.path(), Platform::Ubuntu, true);
        let registry = root.path().join("home/.t3/tools/mistral-vibe/3.2.1");
        executable(&registry.join("vibe-acp"));
        executable(&registry.join("vibe"));
        let system = uv_system(&rig, plan(None));
        let cx = context_with(
            root.path(),
            Platform::Ubuntu,
            vec![registry, rig.bin.clone()],
            system,
        );
        let row = attempt(vibe_updater(), &cx).await.to_value();
        assert_eq!(row["status"], "not_installed", "{row}");
    }

    #[tokio::test]
    async fn an_older_vibe_first_on_path_needs_action_and_a_current_one_does_not() {
        for (shadow_version, status, code) in [
            ("3.2.0", "action_required", "older_copy_first"),
            (NEW, "current", "current"),
        ] {
            let root = tempfile::tempdir().expect("root");
            let rig = rig(root.path(), Platform::Ubuntu, true);
            let first = root.path().join("home/pip-bin");
            let copy = first.join("vibe");
            executable(&copy);
            let plan = plan(Some(NEW));
            plan.lock()
                .expect("plan")
                .stray_versions
                .insert(copy.clone(), shadow_version.to_owned());
            let system = uv_system(&rig, plan).with_fetch(pypi(NEW));
            let cx = context_with(
                root.path(),
                Platform::Ubuntu,
                vec![first, rig.bin.clone()],
                system,
            );
            let row = attempt(vibe_updater(), &cx).await.to_value();
            assert_eq!(
                (row["status"].as_str(), row["messageCode"].as_str()),
                (Some(status), Some(code)),
                "shadow {shadow_version}: {row}"
            );
            assert_eq!(row["strays"][0]["version"], shadow_version);
            assert_eq!(row["strays"][0]["shadows"], true);
            assert_eq!(
                row["diagnostics"]["owner"]["firstOnPathVersion"],
                shadow_version
            );
        }
    }

    fn process(exe: &Path) -> crate::apps::updater::Process {
        crate::apps::updater::Process {
            pid: 42,
            exe: exe.to_string_lossy().into_owned(),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn a_running_windows_vibe_from_uvs_bin_blocks_the_update() {
        let root = tempfile::tempdir().expect("root");
        let rig = rig(root.path(), Platform::Windows, false);
        let system = uv_system(&rig, plan(Some(NEW)))
            .with_fetch(pypi(NEW))
            .with_processes(ProcessTable::new(vec![process(&rig.acp)]));
        let cx = context_with(
            root.path(),
            Platform::Windows,
            vec![rig.bin.clone()],
            system.clone(),
        );
        let row = attempt(vibe_updater(), &cx).await.to_value();
        assert_eq!(
            (
                row["status"].as_str(),
                row["messageCode"].as_str(),
                row["updateAttempted"].as_bool(),
            ),
            (Some("action_required"), Some("in_use"), Some(false))
        );
        assert_eq!(row["diagnostics"]["cause"], "in_use");
        assert!(
            tails(&system)
                .iter()
                .all(|tail| !tail.contains("upgrade")),
            "{:?}",
            tails(&system)
        );

        let root = tempfile::tempdir().expect("root");
        let rig = rig(root.path(), Platform::Windows, false);
        let elsewhere = root.path().join("elsewhere/vibe-acp.exe");
        executable(&elsewhere);
        let system = uv_system(&rig, plan(Some(NEW)))
            .with_fetch(pypi(NEW))
            .with_processes(ProcessTable::new(vec![process(&elsewhere)]));
        let cx = context_with(
            root.path(),
            Platform::Windows,
            vec![rig.bin.clone()],
            system,
        );
        let row = attempt(vibe_updater(), &cx).await.to_value();
        assert_eq!(row["status"], "current", "{row}");

        let root = tempfile::tempdir().expect("root");
        let rig = rig(root.path(), Platform::Windows, false);
        let system = uv_system(&rig, plan(Some(NEW))).with_processes_failed();
        let cx = context_with(
            root.path(),
            Platform::Windows,
            vec![rig.bin.clone()],
            system,
        );
        let row = attempt(vibe_updater(), &cx).await.to_value();
        assert_eq!(
            (row["status"].as_str(), row["messageCode"].as_str()),
            (Some("unknown"), Some("readiness_unknown"))
        );
    }

    fn write_settings(rig: &Rig, instances: Value) {
        let settings = rig.home.join(".t3/userdata/settings.json");
        std::fs::create_dir_all(settings.parent().expect("folder")).expect("folder");
        std::fs::write(
            &settings,
            json!({"providerInstances": instances}).to_string(),
        )
        .expect("settings");
    }

    #[tokio::test]
    async fn t3_running_another_vibe_copy_is_named_in_the_details_only() {
        let root = tempfile::tempdir().expect("root");
        let rig = rig(root.path(), Platform::Ubuntu, false);
        let registry_acp = root.path().join("home/.t3/tools/mistral-vibe/3.2.1/vibe-acp");
        executable(&registry_acp);
        write_settings(
            &rig,
            json!({
                "mistral-vibe": {
                    "enabled": true,
                    "displayName": "Mistral Vibe",
                    "config": {"source": "registry", "commandPath": registry_acp.to_string_lossy()}
                }
            }),
        );
        let system = uv_system(&rig, plan(Some(NEW))).with_fetch(pypi(NEW));
        let cx = context_with(
            root.path(),
            Platform::Ubuntu,
            vec![rig.bin.clone()],
            system,
        );
        let row = attempt(vibe_updater(), &cx).await.to_value();
        assert_eq!(row["status"], "current", "{row}");
        assert_eq!(
            row["diagnostics"]["owner"]["t3Executable"],
            shared::display_path(&cx.host, &registry_acp)
        );
        assert_eq!(
            row["diagnostics"]["notes"],
            json!(["t3_runs_another_copy"])
        );

        let root = tempfile::tempdir().expect("root");
        let rig = rig(root.path(), Platform::Ubuntu, false);
        write_settings(
            &rig,
            json!({
                "mistral-vibe": {
                    "enabled": true,
                    "displayName": "Mistral Vibe",
                    "config": {"source": "local", "commandPath": rig.acp.to_string_lossy()}
                }
            }),
        );
        let system = uv_system(&rig, plan(Some(NEW))).with_fetch(pypi(NEW));
        let cx = context_with(
            root.path(),
            Platform::Ubuntu,
            vec![rig.bin.clone()],
            system,
        );
        let row = attempt(vibe_updater(), &cx).await.to_value();
        assert_eq!(row["status"], "current", "{row}");
        assert!(
            row["diagnostics"]["owner"].get("t3Executable").is_none(),
            "{row}"
        );
        assert!(row["diagnostics"].get("notes").is_none(), "{row}");
    }

    #[tokio::test]
    async fn a_mac_vibe_updates_without_a_gui_session() {
        let root = tempfile::tempdir().expect("root");
        let rig = rig(root.path(), Platform::Mac, false);
        let plan = plan(Some(OLD));
        plan.lock().expect("plan").upgrade_to = Some(NEW.to_owned());
        let system = uv_system(&rig, plan).with_fetch(pypi(NEW));
        let cx = context_with(
            root.path(),
            Platform::Mac,
            vec![rig.bin.clone()],
            system.clone(),
        );
        let row = attempt(vibe_updater(), &cx).await.to_value();
        assert_eq!(
            (row["status"].as_str(), row["messageCode"].as_str()),
            (Some("updated"), Some("vibe_updated"))
        );
        assert!(
            tails(&system)
                .iter()
                .all(|tail| !tail.contains("launchctl")),
            "{:?}",
            tails(&system)
        );
    }
}




