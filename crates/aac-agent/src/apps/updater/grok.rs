use crate::apps::GrokInstall;

use super::{
    AppRow, AppUpdater, BoxFuture, CommandOutput, CommandSpec, Context, Detection, Installed,
    Platform, Probe, Status, UpdateFailure, shared,
};
use regex::Regex;
use serde_json::{Value, json};
use std::{path::Path, sync::LazyLock, time::Duration};

const APP: &str = "grok-build";
const PROBE: Duration = Duration::from_secs(20);
const UPDATE: Duration = Duration::from_secs(180);

static RELEASE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A[0-9]+\.[0-9]+\.[0-9]+\z").expect("Grok Build release pattern")
});
static VERSION_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)^[ \t]*grok ([0-9]+\.[0-9]+\.[0-9]+) \([0-9a-f]+(?:, public [^()\s]+)?\)(?: \[[a-z0-9-]+\])?\r?$",
    )
    .expect("Grok Build version output pattern")
});

pub(super) static GROK: Grok = Grok;

pub(super) struct Grok;

impl AppUpdater for Grok {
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

    fn update<'a>(
        &'a self,
        cx: &'a Context,
        install: &'a Installed,
    ) -> BoxFuture<'a, Result<AppRow, UpdateFailure>> {
        Box::pin(async move { Ok(update(cx, install).await) })
    }
}

fn owner(cx: &Context, entry: &Path) -> Value {
    json!({
        "manager": "native",
        "executable": shared::display_path(&cx.host, entry),
    })
}

fn standard(cx: &Context, entry: &Path) -> Option<GrokInstall> {
    crate::apps::grok_install(&cx.host).filter(|found| found.entry == entry)
}

pub(crate) fn version_output(text: &str) -> Option<String> {
    let found = VERSION_LINE.captures(text)?.get(1)?.as_str();
    Some(found.to_owned())
}

fn label(argument: &str) -> &'static str {
    if argument == "--version" {
        "grok --version"
    } else {
        "grok update"
    }
}

async fn run(
    cx: &Context,
    path: &Path,
    argument: &'static str,
    timeout: Duration,
    quiet: bool,
) -> Result<CommandOutput, UpdateFailure> {
    let mut argv = vec![path.as_os_str().to_owned()];
    argv.push(argument.into());
    let spec = CommandSpec::new(argv)
        .timeout(timeout)
        .label(label(argument));
    let mut spec = if argument == "update" {
        spec.no_stderr()
    } else {
        spec.capture().errors()
    };
    spec.quiet = quiet;
    cx.run(&spec).await
}

async fn probed(
    cx: &Context,
    binary: &Path,
    unparsed: &'static str,
) -> (Option<String>, Probe, Option<&'static str>) {
    match run(cx, binary, "--version", PROBE, true).await {
        Ok(output) => {
            let version = version_output(&output.stdout);
            let found = version.is_some();
            (
                version,
                if found { Probe::Ok } else { Probe::Failed },
                (!found).then_some(unparsed),
            )
        }
        Err(error) if error.code == "timeout" => {
            (None, Probe::Timeout, Some("version_probe_timeout"))
        }
        Err(_) => (None, Probe::Failed, Some("version_probe_failed")),
    }
}

async fn read_version(
    cx: &Context,
    grok: &GrokInstall,
) -> (Option<String>, Probe, Option<&'static str>) {
    let unparsed = if cx.platform == Platform::Windows {
        "version_unparsed"
    } else {
        "version_probe_failed"
    };
    match grok.recorded_version(cx.platform) {
        Some(version) => (Some(version), Probe::Ok, None),
        None => probed(cx, &grok.entry, unparsed).await,
    }
}

pub(super) async fn detect(cx: &Context) -> Option<Installed> {
    let grok = crate::apps::grok_install(&cx.host)?;
    let mut install = Installed::new(APP, cx.platform, grok.entry.clone(), None, "native");
    install.owner = Some(owner(cx, &grok.entry));
    let (version, probe, reason) = read_version(cx, &grok).await;
    install.version = version;
    install.probe = probe;
    install.probe_reason = reason;
    Some(install)
}

#[derive(Debug, PartialEq, Eq)]
enum Change {
    Up,
    Same,
    Down,
    Unknown,
}

fn release_numbers(value: &str) -> Option<Vec<&str>> {
    RELEASE.is_match(value).then(|| {
        value
            .split('.')
            .map(|number| number.trim_start_matches('0'))
            .collect()
    })
}

fn decimal_order(left: &[&str], right: &[&str]) -> std::cmp::Ordering {
    left.iter()
        .zip(right)
        .map(|(left, right)| left.len().cmp(&right.len()).then_with(|| left.cmp(right)))
        .find(|order| order.is_ne())
        .unwrap_or(std::cmp::Ordering::Equal)
}

fn change(before: Option<&str>, after: &str) -> Change {
    let Some(before) = before.and_then(release_numbers) else {
        return Change::Unknown;
    };
    let Some(after) = release_numbers(after) else {
        return Change::Unknown;
    };
    match decimal_order(&after, &before) {
        std::cmp::Ordering::Less => Change::Down,
        std::cmp::Ordering::Greater => Change::Up,
        std::cmp::Ordering::Equal => Change::Same,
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

async fn self_update(
    cx: &Context,
    grok: &GrokInstall,
    remaining: Duration,
) -> Result<(), UpdateFailure> {
    if cx.platform == Platform::Mac {
        return super::desktop::mac_gui_argv(
            cx,
            "grok-update",
            "grok update (Mac GUI)",
            vec![
                grok.entry.to_string_lossy().into_owned(),
                "update".to_owned(),
            ],
            remaining,
        )
        .await;
    }
    run(cx, &grok.entry, "update", remaining, false)
        .await
        .map(|_| ())
}

#[derive(Default)]
struct Attempt {
    started: bool,
    observed: Option<String>,
}

pub(super) async fn update(cx: &Context, install: &Installed) -> AppRow {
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
    let remaining = UPDATE.min(cx.remaining());
    if remaining.is_zero() {
        return Err(UpdateFailure::new("timeout"));
    }
    let Some(grok) = standard(cx, &install.path) else {
        return Err(UpdateFailure::new("version_unknown"));
    };
    attempt.started = true;
    cx.phase("update");
    self_update(cx, &grok, remaining).await?;
    cx.phase("verify");
    let Some(grok) = standard(cx, &install.path) else {
        return Err(UpdateFailure::new("version_unknown"));
    };
    let (after, _, _) = read_version(cx, &grok).await;
    let before = install.version.as_deref();
    let Some(after) = after else {
        return Err(UpdateFailure::new("version_unknown"));
    };
    attempt.observed = Some(after.clone());
    let after = after.as_str();
    let rose = match change(before, after) {
        Change::Down => return Err(UpdateFailure::new("version_went_down")),
        Change::Unknown => return Err(UpdateFailure::new("version_unknown")),
        Change::Up => true,
        Change::Same => false,
    };
    Ok(row(
        install,
        if rose {
            Status::Updated
        } else {
            Status::Current
        },
        before,
        Some(after),
        if rose { "grok_updated" } else { "current" },
        true,
    ))
}

async fn failed(
    cx: &Context,
    install: &Installed,
    before: Option<String>,
    attempt: Attempt,
    error: UpdateFailure,
) -> AppRow {
    if let Some(cause) = error.cause {
        cx.record(|record| record.blame(cause, error.reason));
    }
    let after = match (attempt.observed, attempt.started) {
        (Some(observed), _) => Some(observed),
        (None, false) => before.clone(),
        (None, true) => match standard(cx, &install.path) {
            Some(grok) => read_version(cx, &grok).await.0,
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
    use std::ffi::OsString;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    const PROMOTE_STAGED: &str = "# cursor-agent-promote-staged\r\n$ErrorActionPreference='Stop'\r\n& \"$PSScriptRoot\\versions\\2026.12.02-8b70b6c\\node.exe\" $args\r\n";
    const HOST_SHIM: &str = "# cursor-agent-host-switch\r\n$exe = (Join-Path $env:USERPROFILE '.grok\\bin\\agent-host.exe')\r\nif (-not (Test-Path -LiteralPath $exe)) {\r\n  exit 1\r\n}\r\n& $exe @args\r\nexit $LASTEXITCODE\r\n";
    const HOST_COMMAND: &str = "@echo off\r\nrem cursor-agent-host-switch\r\nif not exist \"%USERPROFILE%\\.grok\\bin\\agent-host.exe\" (exit /b 1)\r\ngoto #_undefined_# 2>NUL || title %COMSPEC% & \"%USERPROFILE%\\.grok\\bin\\agent-host.exe\" %*\r\n";
    #[cfg(unix)]
    fn context(root: &Path, platform: Platform, system: Arc<dyn System>) -> Context {
        Context::new(
            platform,
            host(root, platform),
            system,
            Arc::new(Shared::default()),
            tokio::time::Instant::now() + Duration::from_secs(60),
            root.join("stage"),
            root.join("state"),
            None,
            || false,
            |_| {},
        )
    }

    fn on_path(root: &Path, path: PathBuf, system: Arc<dyn System>) -> Context {
        let mut owner = Arc::into_inner(host(root, Platform::Windows)).expect("host");
        owner.path = vec![path];
        context_with(Platform::Windows, Arc::new(owner), system, root)
    }

    fn context_with(
        platform: Platform,
        owner: Arc<crate::apps::Host>,
        system: Arc<dyn System>,
        root: &Path,
    ) -> Context {
        Context::new(
            platform,
            owner,
            system,
            Arc::new(Shared::default()),
            tokio::time::Instant::now() + Duration::from_secs(60),
            root.join("stage"),
            root.join("state"),
            None,
            || false,
            |_| {},
        )
    }

    fn executable(path: &Path, text: &str) {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).expect("folder");
        }
        std::fs::write(path, text).expect("write");
    }

    fn windows(root: &Path, shims: &[&str], version: Option<&str>) -> (PathBuf, PathBuf) {
        let bin = root.join("home").join(".grok").join("bin");
        executable(&bin.join("agent-host.exe"), "fixture");
        if let Some(version) = version {
            executable(&bin.join("agent-host.version"), version);
        }
        let launchers = root.join("home/AppData/Local").join("cursor-agent");
        executable(&launchers.join("cursor-agent.ps1"), PROMOTE_STAGED);
        for name in shims {
            let text = if *name == "cursor-agent.ps1" {
                format!("# cursor-agent-promote-staged\r\n{HOST_SHIM}")
            } else if name.ends_with(".ps1") {
                HOST_SHIM.to_owned()
            } else {
                HOST_COMMAND.to_owned()
            };
            executable(&launchers.join(name), &text);
        }
        (bin.join("agent-host.exe"), launchers)
    }

    fn direct(
        runs: Arc<Mutex<Vec<Vec<OsString>>>>,
        binary: PathBuf,
        version: &'static str,
    ) -> Arc<FakeSystem> {
        FakeSystem::answering(move |spec| {
            runs.lock().expect("runs").push(spec.argv.clone());
            assert_eq!(
                Path::new(&spec.argv[0]),
                binary.as_path(),
                "only the vendor's own binary runs"
            );
            assert_eq!(spec.label, Some(label(&spec.argv[1].to_string_lossy())));
            Ok(CommandOutput {
                stdout: format!("grok {version} (a43f92cc35ed, public 1.0.100) [unified]\n"),
            })
        })
    }

    fn words(runs: &[Vec<OsString>]) -> Vec<String> {
        runs.iter()
            .map(|argv| argv[1].to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn version_output_accepts_only_grok_builds_own_line() {
        assert_eq!(
            version_output("grok 2.0.9 (a43f92cc35ed, public 1.0.100) [unified]\n"),
            Some("2.0.9".into())
        );
        assert_eq!(
            version_output("grok 2.0.9 (a43f92cc35ed)\n"),
            Some("2.0.9".into())
        );
        assert_eq!(
            version_output("grok 2.10.0 (abcdef)\r\n"),
            Some("2.10.0".into())
        );
        for other in [
            "grok 2.0\n",
            "grok 2.0.9\n",
            "grok 2.0.9 (abc\n",
            "grok 2.0.9 ()\n",
            "agent 2.0.9 (abc)\n",
            "agent-host 2.0.9 (abc)\n",
            "xgrok 2.0.9 (abc)\n",
            "grok 2026.12.02-8b70b6c (abc)\n",
            "grok 2.0.9.1 (abc)\n",
            "grok 2.0.9 (ABC)\n",
            "version 2.0.9 (abc)\n",
            "",
        ] {
            assert_eq!(version_output(other), None, "{other:?}");
        }
    }

    #[test]
    fn release_change_reads_three_numbers_only() {
        for (before, after, expected) in [
            ("2.0.8", "2.0.9", Change::Up),
            ("2.0.9", "2.0.10", Change::Up),
            ("2.9.9", "2.10.0", Change::Up),
            ("2.0.9", "2.0.9", Change::Same),
            ("2.0.9", "2.0.8", Change::Down),
            ("2.10.0", "2.9.9", Change::Down),
            ("18446744073709551616.0.0", "1.0.0", Change::Down),
            ("1.0.0", "18446744073709551616.0.0", Change::Up),
            (
                "18446744073709551616.0.0",
                "18446744073709551617.0.0",
                Change::Up,
            ),
            (
                "2.0.18446744073709551616",
                "2.0.18446744073709551616",
                Change::Same,
            ),
            ("02.0.9", "2.0.9", Change::Same),
        ] {
            assert_eq!(change(Some(before), after), expected, "{before} {after}");
        }
        for (before, after) in [
            (None, "2.0.9"),
            (Some("2.0"), "2.0.9"),
            (Some("2.0.9-beta"), "2.0.9"),
            (Some("2026.12.02-8b70b6c"), "2.0.9"),
            (Some("2.0.9"), "2.0"),
            (Some("2.0.9"), "2.0.10-beta.1"),
        ] {
            assert_eq!(change(before, after), Change::Unknown, "{before:?} {after}");
        }
    }

    #[tokio::test]
    async fn a_windows_grok_build_runs_its_binary_while_the_old_cursor_shims_wait() {
        let root = tempfile::tempdir().expect("root");
        let (binary, launchers) = windows(root.path(), &[], None);
        for name in ["node.exe", "index.js"] {
            executable(
                &launchers.join("versions/2026.12.02-8b70b6c").join(name),
                "fixture",
            );
        }
        executable(
            &launchers
                .join("versions/pending-launchers/grok.ps1.7148-1796209634403-bb8db7eb.pending"),
            HOST_SHIM,
        );
        executable(
            &root.path().join("home/.cursor/grok-switch.json"),
            r#"{"schema":1,"provider":"cursor-cli","state":"active"}"#,
        );
        let runs = Arc::new(Mutex::new(Vec::new()));
        let cx = on_path(
            root.path(),
            launchers,
            direct(runs.clone(), binary.clone(), "2.0.9"),
        );
        let row = attempt(&GROK, &cx).await.to_value();
        assert_eq!(
            (
                row["status"].as_str(),
                row["messageCode"].as_str(),
                row["version"].as_str()
            ),
            (Some("current"), Some("current"), Some("2.0.9"))
        );
        assert_eq!(
            words(&runs.lock().expect("runs")),
            ["--version", "update", "--version"]
        );
        let owner = &row["diagnostics"]["owner"];
        assert_eq!(owner["executable"], shared::display_path(&cx.host, &binary));
        let cursor = attempt(updater("cursor-cli").expect("Cursor CLI"), &cx)
            .await
            .to_value();
        assert_eq!(
            (
                cursor["status"].as_str(),
                cursor["messageCode"].as_str(),
                cursor["diagnostics"]["cause"].as_str()
            ),
            (Some("not_installed"), Some("not_installed"), Some("none"))
        );
    }

    #[tokio::test]
    async fn the_vendors_host_switch_shims_are_the_copy_on_path_and_no_script_runs() {
        let root = tempfile::tempdir().expect("root");
        let (binary, launchers) = windows(
            root.path(),
            &["cursor-agent.ps1", "agent.ps1", "grok.ps1", "grok.cmd"],
            Some("2.0.9\n"),
        );
        let runs = Arc::new(Mutex::new(Vec::new()));
        let cx = on_path(
            root.path(),
            launchers,
            direct(runs.clone(), binary, "2.0.9"),
        );
        let row = attempt(&GROK, &cx).await.to_value();
        assert_eq!(
            (
                row["status"].as_str(),
                row["messageCode"].as_str(),
                row["version"].as_str()
            ),
            (Some("current"), Some("current"), Some("2.0.9"))
        );
        assert_eq!(words(&runs.lock().expect("runs")), ["update"]);
        let cursor_row = |cx| async move {
            attempt(updater("cursor-cli").expect("Cursor CLI"), cx)
                .await
                .to_value()
        };
        for kept in [false, true] {
            if kept {
                for name in ["node.exe", "index.js"] {
                    executable(
                        &root
                            .path()
                            .join("home/AppData/Local/cursor-agent/versions/2026.12.02-8b70b6c")
                            .join(name),
                        "fixture",
                    );
                }
            }
            let cursor = cursor_row(&cx).await;
            assert_eq!(
                (
                    cursor["status"].as_str(),
                    cursor["messageCode"].as_str(),
                    cursor["diagnostics"]["cause"].as_str()
                ),
                (Some("not_installed"), Some("not_installed"), Some("none")),
                "retained Cursor build: {kept}"
            );
        }
        assert_eq!(words(&runs.lock().expect("runs")), ["update"]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_mac_update_runs_in_the_login_session_and_reads_nothing_else() {
        let root = tempfile::tempdir().expect("root");
        let bin = root.path().join("home/.grok/bin");
        std::fs::create_dir_all(&bin).expect("bin");
        executable(
            &root
                .path()
                .join("home/.grok/downloads/agent-host-2.0.8-macos-arm64"),
            "fixture",
        );
        std::os::unix::fs::symlink(
            "../downloads/agent-host-2.0.8-macos-arm64",
            bin.join("agent-host"),
        )
        .expect("link");
        std::os::unix::fs::symlink("agent-host", bin.join("grok")).expect("link");
        let runs = Arc::new(Mutex::new((Vec::new(), String::new())));
        let seen = runs.clone();
        let system: Arc<dyn System> = FakeSystem::answering(move |spec| {
            let words: Vec<String> = spec
                .argv
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            seen.lock().expect("runs").0.push(words.clone());
            match words.get(1).map(String::as_str) {
                Some("print") if words[2].matches('/').count() == 1 => Ok(CommandOutput::default()),
                Some("print") => Ok(CommandOutput {
                    stdout: "\tstate = not running\n\tlast exit code = 0\n".into(),
                }),
                Some("bootstrap") => {
                    seen.lock().expect("runs").1 =
                        std::fs::read_to_string(&words[3]).expect("plist");
                    Ok(CommandOutput::default())
                }
                Some("bootout") => Ok(CommandOutput::default()),
                other => panic!("only launchctl may run: {other:?}"),
            }
        });
        let cx = context(root.path(), Platform::Mac, system);
        let row = attempt(&GROK, &cx).await.to_value();
        assert_eq!(
            (
                row["status"].as_str(),
                row["messageCode"].as_str(),
                row["version"].as_str()
            ),
            (Some("current"), Some("current"), Some("2.0.8"))
        );
        assert_eq!(row["updateAttempted"], true);
        let (runs, plist) = runs.lock().expect("runs").clone();
        let words: Vec<&str> = runs.iter().map(|argv| argv[1].as_str()).collect();
        assert_eq!(words, ["print", "bootstrap", "print", "bootout"]);
        assert!(
            runs[1][2].starts_with("gui/") && runs[1][3].ends_with("agent.plist"),
            "{:?}",
            runs[1]
        );
        assert!(
            plist.contains(".grok/bin/agent-host</string>")
                && plist.contains("<string>update</string>")
        );
        assert_eq!(row["diagnostics"]["tool"], "grok");
    }

    async fn windows_grok_failure(output: String) -> Value {
        let root = tempfile::tempdir().expect("root");
        windows(root.path(), &[], Some("2.0.9"));
        let output = output.replace("{home}", &root.path().join("home").display().to_string());
        let system = FakeSystem::answering(move |spec| {
            if spec.argv[1] == "update" {
                return Err(UpdateFailure {
                    output: output.clone(),
                    exit_code: Some(1),
                    ..UpdateFailure::failed()
                });
            }
            Ok(CommandOutput {
                stdout: "grok 2.0.9 (abc)\n".into(),
            })
        });
        let cx = context_with(
            Platform::Windows,
            host(root.path(), Platform::Windows),
            system,
            root.path(),
        );
        let raw = attempt(&GROK, &cx).await.to_value();
        assert!(raw["diagnostics"].get("output").is_none(), "{raw}");
        let row = crate::apps::updater::runner::sanitize(raw);
        assert_eq!(row["status"], "failed", "{row}");
        assert_eq!(row["diagnostics"]["exitCode"], 1, "{row}");
        let text = row.to_string();
        for vendor in [
            "example-user",
            "inert-fixture",
            "could not write",
            "update stopped",
        ] {
            assert!(!text.contains(vendor), "{vendor} in {text}");
        }
        assert!(!text.contains(&root.path().display().to_string()), "{text}");
        row
    }

    #[tokio::test]
    async fn a_windows_grok_failure_row_carries_no_vendor_text() {
        for output in [
            "error: could not write {home}\\.grok\\bin\\agent-host.exe\nerror: could not write C:\\Users\\example-user\\.grok\\bin\\agent-host.exe",
            r"error: could not write C:\Users\\example-user\.grok\bin\agent-host.exe
error: could not write \\?\C:\Users\example-user\.grok\bin\agent-host.exe
error: could not write \??\C:\Users\example-user\.grok\x
error: could not write file:///C:/Users/example-user/.grok/x",
            r#"error: profile C:\Users\example-user token="inert-fixture-7f3a"
error: profile C:\Users\example-user --device-code "inert-fixture-7f3a"
error: update stopped"#,
        ] {
            windows_grok_failure(output.into()).await;
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_mac_grok_update_over_the_capture_cap_keeps_its_status_and_no_vendor_text() {
        let root = tempfile::tempdir().expect("root");
        let home = root.path().join("home");
        let bin = home.join(".grok/bin");
        std::fs::create_dir_all(&bin).expect("bin");
        for version in ["2.0.8", "2.0.7"] {
            executable(
                &home.join(format!(".grok/downloads/agent-host-{version}-macos-arm64")),
                "fixture",
            );
        }
        std::os::unix::fs::symlink(
            "../downloads/agent-host-2.0.8-macos-arm64",
            bin.join("agent-host"),
        )
        .expect("link");
        let link = bin.join("agent-host");
        let system: Arc<dyn System> = FakeSystem::answering(move |spec| {
            let words: Vec<String> = spec
                .argv
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            match words.get(1).map(String::as_str) {
                Some("print") if words[2].matches('/').count() == 1 => Ok(CommandOutput::default()),
                Some("print") => Ok(CommandOutput {
                    stdout: "\tstate = not running\n\tlast exit code = 0\n".into(),
                }),
                Some("bootstrap") => {
                    let folder = Path::new(&words[3]).parent().expect("job folder");
                    let mut out = b"x token=inert-fixture-7f3a error: refresh failed\n".to_vec();
                    out.extend(std::iter::repeat_n(b'.', 65_544));
                    out.extend_from_slice(b"\n\xff\xfe error: /home/example-user\n");
                    std::fs::write(folder.join("stdout"), out).expect("stdout");
                    std::fs::write(
                        folder.join("stderr"),
                        "e: downloading agent-host chunk 0000 of 3000\n",
                    )
                    .expect("stderr");
                    std::fs::remove_file(&link).expect("old link");
                    std::os::unix::fs::symlink("../downloads/agent-host-2.0.7-macos-arm64", &link)
                        .expect("new link");
                    Ok(CommandOutput::default())
                }
                Some("bootout") => Ok(CommandOutput::default()),
                other => panic!("only launchctl may run: {other:?}"),
            }
        });
        let cx = context(root.path(), Platform::Mac, system);
        let raw = attempt(&GROK, &cx).await.to_value();
        assert!(raw["diagnostics"].get("output").is_none(), "{raw}");
        let row = crate::apps::updater::runner::sanitize(raw);
        assert_eq!(
            (row["status"].as_str(), row["messageCode"].as_str()),
            (Some("failed"), Some("version_went_down")),
            "{row}"
        );
        assert_eq!(row["diagnostics"]["exitCode"], 0, "{row}");
        let text = row.to_string();
        for vendor in [
            "inert-fixture",
            "refresh failed",
            "downloading",
            "example-user",
        ] {
            assert!(!text.contains(vendor), "{vendor} in {text}");
        }
    }

    #[tokio::test]
    async fn the_grok_update_keeps_none_of_its_streams_while_its_version_reads_keep_theirs() {
        let root = tempfile::tempdir().expect("root");
        windows(root.path(), &[], None);
        let flags = Arc::new(Mutex::new(Vec::new()));
        let seen = flags.clone();
        let system = FakeSystem::answering(move |spec| {
            seen.lock().expect("flags").push((
                spec.argv[1].to_string_lossy().into_owned(),
                spec.capture,
                spec.merge_errors,
                spec.stderr_tail,
            ));
            Ok(CommandOutput {
                stdout: "grok 2.0.9 (abc)\n".into(),
            })
        });
        let cx = context_with(
            Platform::Windows,
            host(root.path(), Platform::Windows),
            system,
            root.path(),
        );
        let row = attempt(&GROK, &cx).await.to_value();
        assert_eq!(row["status"], "current", "{row}");
        let read = ("--version".to_owned(), true, true, true);
        assert_eq!(
            *flags.lock().expect("flags"),
            [
                read.clone(),
                ("update".to_owned(), false, false, false),
                read
            ]
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn the_grok_update_process_gets_the_null_device_for_every_stream() {
        let root = tempfile::tempdir().expect("root");
        let streams = root.path().join("streams");
        let bin = root.path().join("home").join(".grok").join("bin");
        std::fs::create_dir_all(&bin).expect("bin");
        let entry = bin.join("agent-host");
        std::fs::write(
            &entry,
            format!(
                "#!/bin/sh\n\
                 if [ \"$1\" = update ]; then\n\
                 set -- \"$(readlink /proc/$$/fd/0)\" \"$(readlink /proc/$$/fd/1)\" \"$(readlink /proc/$$/fd/2)\"\n\
                 printf '%s\\n' \"$@\" > '{}'\n\
                 exit 0\n\
                 fi\n\
                 echo 'grok 2.0.9 (a43f92cc35ed, public 1.0.100) [unified]'\n",
                streams.display()
            ),
        )
        .expect("entry");
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&entry, std::fs::Permissions::from_mode(0o700))
                .expect("executable");
        }
        let cx = context(
            root.path(),
            Platform::Ubuntu,
            Arc::new(crate::apps::updater::common::Native),
        );
        let row = attempt(&GROK, &cx).await.to_value();
        assert_eq!(row["status"], "current", "{row}");
        assert_eq!(
            std::fs::read_to_string(&streams).expect("streams"),
            "/dev/null\n/dev/null\n/dev/null\n"
        );
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_windows_grok_row_shows_its_entry_with_windows_separators_only() {
        let root = tempfile::tempdir().expect("root");
        windows(root.path(), &[], Some("2.0.9"));
        let system = FakeSystem::answering(|_| {
            Ok(CommandOutput {
                stdout: "grok 2.0.9 (abc)\n".into(),
            })
        });
        let cx = context_with(
            Platform::Windows,
            host(root.path(), Platform::Windows),
            system,
            root.path(),
        );
        let row = attempt(&GROK, &cx).await.to_value();
        assert_eq!(
            row["diagnostics"]["owner"]["executable"], r"~\.grok\bin\agent-host.exe",
            "{row}"
        );
    }

    #[cfg(unix)]
    async fn mac_grok_failed_exit(stdout: Vec<u8>, stderr: Vec<u8>) -> (Value, PathBuf) {
        let root = tempfile::tempdir().expect("root");
        let home = root.path().join("home");
        let bin = home.join(".grok/bin");
        std::fs::create_dir_all(&bin).expect("bin");
        executable(
            &home.join(".grok/downloads/agent-host-2.0.8-macos-arm64"),
            "fixture",
        );
        std::os::unix::fs::symlink(
            "../downloads/agent-host-2.0.8-macos-arm64",
            bin.join("agent-host"),
        )
        .expect("link");
        let job = Arc::new(Mutex::new(None));
        let seen = job.clone();
        let system: Arc<dyn System> = FakeSystem::answering(move |spec| {
            let words: Vec<String> = spec
                .argv
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            match words.get(1).map(String::as_str) {
                Some("print") if words[2].matches('/').count() == 1 => Ok(CommandOutput::default()),
                Some("print") => Ok(CommandOutput {
                    stdout: "\tstate = not running\n\tlast exit code = 1\n".into(),
                }),
                Some("bootstrap") => {
                    let folder = Path::new(&words[3]).parent().expect("job folder");
                    std::fs::write(folder.join("stdout"), &stdout).expect("stdout");
                    std::fs::write(folder.join("stderr"), &stderr).expect("stderr");
                    *seen.lock().expect("job") = Some(folder.to_path_buf());
                    Ok(CommandOutput::default())
                }
                Some("bootout") => Ok(CommandOutput::default()),
                other => panic!("only launchctl may run: {other:?}"),
            }
        });
        let cx = context(root.path(), Platform::Mac, system);
        let raw = attempt(&GROK, &cx).await.to_value();
        assert!(raw.get("output").is_none(), "{raw}");
        assert!(raw["diagnostics"].get("output").is_none(), "{raw}");
        let row = crate::apps::updater::runner::sanitize(raw);
        assert_eq!(row["status"], "failed", "{row}");
        assert_eq!(row["version"], "2.0.8", "{row}");
        assert_eq!(row["diagnostics"]["exitCode"], 1, "{row}");
        let text = row.to_string();
        for vendor in [
            "inert-fixture",
            "refresh failed",
            "is locked",
            "example-user",
            "errSec",
            "....",
        ] {
            assert!(!text.contains(vendor), "{vendor} in {text}");
        }
        assert!(!text.contains(&root.path().display().to_string()), "{text}");
        let folder = job.lock().expect("job").clone().expect("the job ran");
        assert!(!folder.exists(), "{}", folder.display());
        assert_eq!(
            std::fs::read_dir(root.path().join("stage"))
                .expect("stage")
                .count(),
            0
        );
        (row, folder)
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_failed_mac_grok_exit_over_the_cap_reads_only_its_keychain_word_and_leaves_no_job() {
        let padding = |head: &[u8], tail: &[u8]| {
            let mut out = head.to_vec();
            out.extend(std::iter::repeat_n(b'.', 70_000));
            out.extend_from_slice(tail);
            out
        };
        let failure = b"\nerror: refresh failed token=inert-fixture-7f3a /Users/example-user\n";
        for (stdout, stderr, code) in [
            (
                padding(
                    b"",
                    b"\nerror: the keychain is locked token=inert-fixture-7f3a /Users/example-user\n",
                ),
                padding(b"", failure),
                "mac_keychain_locked",
            ),
            (
                padding(b"", failure),
                b"errSecInteractionNotAllowed /Users/example-user\n".to_vec(),
                "mac_keychain_locked",
            ),
            (
                padding(b"the keychain is locked\n", failure),
                padding(b"the keychain is locked\n", failure),
                "update_failed",
            ),
            (
                padding(b"", failure),
                padding(b"\xff\xfe", failure),
                "update_failed",
            ),
        ] {
            let (row, _) = mac_grok_failed_exit(stdout, stderr).await;
            assert_eq!(row["messageCode"], code, "{row}");
        }
    }

    #[cfg(unix)]
    fn managed(root: &Path, system: Arc<dyn System>) -> Context {
        executable(&root.join("home/.grok/bin/agent-host"), "fixture");
        context(root, Platform::Ubuntu, system)
    }

    #[cfg(unix)]
    fn versions_then(
        reads: &'static [Option<&'static str>],
        update: Result<CommandOutput, UpdateFailure>,
    ) -> Arc<FakeSystem> {
        let calls = Mutex::new(0usize);
        FakeSystem::answering(move |spec| {
            if spec.argv[1] == "update" {
                return update.clone();
            }
            let mut at = calls.lock().expect("calls");
            let read = reads[(*at).min(reads.len() - 1)];
            *at += 1;
            match read {
                Some(version) => Ok(CommandOutput {
                    stdout: format!("grok {version} (abc)\n"),
                }),
                None => Err(UpdateFailure::failed()),
            }
        })
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_failed_update_that_left_a_lower_version_keeps_no_vendor_text() {
        let root = tempfile::tempdir().expect("root");
        let cx = managed(
            root.path(),
            versions_then(
                &[Some("2.0.9"), Some("2.0.8")],
                Err(UpdateFailure {
                    output: "Error: couldn't reach a Grok update source:\n".into(),
                    exit_code: Some(1),
                    ..UpdateFailure::failed()
                }),
            ),
        );
        let row = attempt(&GROK, &cx).await.to_value();
        assert_eq!(
            (
                row["status"].as_str(),
                row["messageCode"].as_str(),
                row["previousVersion"].as_str(),
                row["version"].as_str()
            ),
            (
                Some("failed"),
                Some("version_went_down"),
                Some("2.0.9"),
                Some("2.0.8")
            )
        );
        assert!(row["diagnostics"].get("output").is_none(), "{row}");
        assert_eq!(row["diagnostics"]["exitCode"], 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_lower_version_seen_at_verification_is_the_one_reported() {
        let root = tempfile::tempdir().expect("root");
        let cx = managed(
            root.path(),
            versions_then(
                &[Some("2.0.9"), Some("2.0.8"), None],
                Ok(CommandOutput::default()),
            ),
        );
        let row = attempt(&GROK, &cx).await.to_value();
        assert_eq!(
            (
                row["status"].as_str(),
                row["messageCode"].as_str(),
                row["previousVersion"].as_str(),
                row["version"].as_str()
            ),
            (
                Some("failed"),
                Some("version_went_down"),
                Some("2.0.9"),
                Some("2.0.8")
            )
        );
    }

    #[tokio::test]
    async fn an_overflowing_stored_release_is_never_read_as_lower_than_its_successor() {
        let root = tempfile::tempdir().expect("root");
        let (binary, launchers) = windows(
            root.path(),
            &["grok.ps1"],
            Some("18446744073709551616.0.0\n"),
        );
        let sidecar = binary.with_file_name("agent-host.version");
        let expected = binary.clone();
        let system: Arc<dyn System> = FakeSystem::answering(move |spec| {
            assert_eq!(Path::new(&spec.argv[0]), expected.as_path());
            assert_eq!(spec.argv[1], "update", "the sidecar holds the version");
            std::fs::write(&sidecar, "1.0.0\n").expect("sidecar");
            Ok(CommandOutput::default())
        });
        let cx = on_path(root.path(), launchers, system);
        let row = attempt(&GROK, &cx).await.to_value();
        assert_eq!(
            (
                row["status"].as_str(),
                row["messageCode"].as_str(),
                row["previousVersion"].as_str(),
                row["version"].as_str()
            ),
            (
                Some("failed"),
                Some("version_went_down"),
                Some("18446744073709551616.0.0"),
                Some("1.0.0")
            )
        );
    }

    #[cfg(unix)]
    fn managed_path_link(root: &Path) -> (PathBuf, PathBuf, Arc<crate::apps::Host>) {
        let download = root.join("home/.grok/downloads/agent-host-2.0.9-linux-x86_64");
        executable(&download, "fixture");
        let link = root.join("home/.grok/bin/agent-host");
        std::fs::create_dir_all(link.parent().expect("bin")).expect("bin");
        std::os::unix::fs::symlink("../downloads/agent-host-2.0.9-linux-x86_64", &link)
            .expect("link");
        let elsewhere = root.join("home/other/grok");
        executable(&elsewhere, "fixture");
        (link, elsewhere, host(root, Platform::Ubuntu))
    }

    #[cfg(unix)]
    fn only_managed_targets(
        root: &Path,
        runs: Arc<Mutex<Vec<Vec<OsString>>>>,
        relink: Option<(PathBuf, PathBuf)>,
    ) -> Arc<FakeSystem> {
        let managed = root.join("home/.grok").canonicalize().expect("home");
        FakeSystem::answering(move |spec| {
            let target = Path::new(&spec.argv[0])
                .canonicalize()
                .expect("the target exists");
            assert!(
                target.starts_with(&managed),
                "nothing outside the managed home runs: {target:?}"
            );
            runs.lock().expect("runs").push(spec.argv.clone());
            if spec.argv[1] == "update" {
                if let Some((link, elsewhere)) = &relink {
                    std::fs::remove_file(link).expect("unlink");
                    std::os::unix::fs::symlink(elsewhere, link).expect("relink");
                }
                return Ok(CommandOutput::default());
            }
            Ok(CommandOutput {
                stdout: "grok 2.0.9 (abc)\n".into(),
            })
        })
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_standard_entry_relinked_outside_during_the_update_is_never_probed() {
        let root = tempfile::tempdir().expect("root");
        let (link, elsewhere, owner) = managed_path_link(root.path());
        let runs = Arc::new(Mutex::new(Vec::new()));
        let cx = context_with(
            Platform::Ubuntu,
            owner,
            only_managed_targets(root.path(), runs.clone(), Some((link, elsewhere))),
            root.path(),
        );
        let row = attempt(&GROK, &cx).await.to_value();
        assert_eq!(
            (row["status"].as_str(), row["messageCode"].as_str()),
            (Some("failed"), Some("version_unknown"))
        );
        assert_eq!(words(&runs.lock().expect("runs")), ["--version", "update"]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_standard_entry_relinked_outside_before_the_update_is_refused_without_a_probe() {
        let root = tempfile::tempdir().expect("root");
        let (link, elsewhere, owner) = managed_path_link(root.path());
        let runs = Arc::new(Mutex::new(Vec::new()));
        let cx = context_with(
            Platform::Ubuntu,
            owner,
            only_managed_targets(root.path(), runs.clone(), None),
            root.path(),
        );
        let install = detect(&cx).await.expect("the standard entry");
        assert_eq!(install.version.as_deref(), Some("2.0.9"));
        std::fs::remove_file(&link).expect("unlink");
        std::os::unix::fs::symlink(&elsewhere, &link).expect("relink");
        let row = update(&cx, &install).await.to_value();
        assert_eq!(
            (row["status"].as_str(), row["messageCode"].as_str()),
            (Some("failed"), Some("version_unknown"))
        );
        assert_eq!(row["updateAttempted"], false);
        assert_eq!(words(&runs.lock().expect("runs")), ["--version"]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_zero_exit_update_that_left_a_lower_version_keeps_no_vendor_text() {
        let root = tempfile::tempdir().expect("root");
        let cx = managed(
            root.path(),
            versions_then(
                &[Some("2.0.9"), Some("2.0.8")],
                Ok(CommandOutput {
                    stdout: "Downloading 2.0.10\nwarning: kept 2.0.8 after a failed swap\n".into(),
                }),
            ),
        );
        let row = attempt(&GROK, &cx).await.to_value();
        assert_eq!(
            (
                row["status"].as_str(),
                row["messageCode"].as_str(),
                row["version"].as_str()
            ),
            (Some("failed"), Some("version_went_down"), Some("2.0.8"))
        );
        assert!(row["diagnostics"].get("output").is_none(), "{row}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_zero_exit_mac_update_that_left_a_lower_version_keeps_no_vendor_text() {
        let root = tempfile::tempdir().expect("root");
        let bin = root.path().join("home/.grok/bin");
        std::fs::create_dir_all(&bin).expect("bin");
        for version in ["2.0.8", "2.0.9"] {
            executable(
                &root.path().join(format!(
                    "home/.grok/downloads/agent-host-{version}-macos-arm64"
                )),
                "fixture",
            );
        }
        std::os::unix::fs::symlink(
            "../downloads/agent-host-2.0.9-macos-arm64",
            bin.join("agent-host"),
        )
        .expect("link");
        std::os::unix::fs::symlink("agent-host", bin.join("grok")).expect("link");
        let relinked = bin.join("agent-host");
        let system: Arc<dyn System> = FakeSystem::answering(move |spec| {
            let words: Vec<String> = spec
                .argv
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            match words.get(1).map(String::as_str) {
                Some("print") if words[2].matches('/').count() == 1 => Ok(CommandOutput::default()),
                Some("print") => Ok(CommandOutput {
                    stdout: "\tstate = not running\n\tlast exit code = 0\n".into(),
                }),
                Some("bootstrap") => {
                    let folder = Path::new(&words[3]).parent().expect("folder");
                    std::fs::write(
                        folder.join("stdout"),
                        "warning: kept 2.0.8 after a failed swap\n",
                    )
                    .expect("stdout");
                    std::fs::remove_file(&relinked).expect("unlink");
                    std::os::unix::fs::symlink(
                        "../downloads/agent-host-2.0.8-macos-arm64",
                        &relinked,
                    )
                    .expect("relink");
                    Ok(CommandOutput::default())
                }
                Some("bootout") => Ok(CommandOutput::default()),
                other => panic!("only launchctl may run: {other:?}"),
            }
        });
        let cx = context(root.path(), Platform::Mac, system);
        let row = attempt(&GROK, &cx).await.to_value();
        assert_eq!(
            (
                row["status"].as_str(),
                row["messageCode"].as_str(),
                row["previousVersion"].as_str(),
                row["version"].as_str()
            ),
            (
                Some("failed"),
                Some("version_went_down"),
                Some("2.0.9"),
                Some("2.0.8")
            )
        );
        assert!(row["diagnostics"].get("output").is_none(), "{row}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn grok_on_path_outside_the_standard_entry_is_not_installed_and_never_runs() {
        let root = tempfile::tempdir().expect("root");
        let download = root
            .path()
            .join("home/.grok/downloads/agent-host-2.0.9-linux-x86_64");
        executable(&download, "fixture");
        std::fs::create_dir_all(root.path().join("home/.grok/bin")).expect("bin");
        let inside = root.path().join("home/opt/bin");
        std::fs::create_dir_all(&inside).expect("bin");
        std::os::unix::fs::symlink(&download, inside.join("grok")).expect("link");
        let outside = root.path().join("home/other/bin");
        executable(&outside.join("grok"), "fixture");
        for platform in [Platform::Ubuntu, Platform::Mac] {
            let mut owner = Arc::into_inner(host(root.path(), platform)).expect("host");
            owner.path = vec![inside.clone(), outside.clone()];
            let cx = context_with(
                platform,
                Arc::new(owner),
                FakeSystem::answering(|spec| panic!("nothing runs: {:?}", spec.argv)),
                root.path(),
            );
            let row = attempt(&GROK, &cx).await.to_value();
            assert_eq!(
                (row["status"].as_str(), row["messageCode"].as_str()),
                (Some("not_installed"), Some("not_installed")),
                "{platform:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_windows_grok_outside_the_standard_entry_is_not_installed_and_never_runs() {
        for (folder, name, text) in [
            (".grok/downloads", "grok.exe", "fixture"),
            (".grok/shims", "grok.cmd", HOST_COMMAND),
            (".grok/shims", "grok.ps1", HOST_SHIM),
            ("AppData/Local/cursor-agent", "grok.ps1", HOST_SHIM),
        ] {
            let root = tempfile::tempdir().expect("root");
            let home = root.path().join("home");
            executable(&home.join(".grok/bin/agent-host.version"), "2.0.9\n");
            executable(&home.join(".grok/bin/grok.exe"), "fixture");
            executable(&home.join(folder).join(name), text);
            let cx = on_path(
                root.path(),
                home.join(folder),
                FakeSystem::answering(|spec| panic!("nothing runs: {:?}", spec.argv)),
            );
            let row = attempt(&GROK, &cx).await.to_value();
            assert_eq!(
                (row["status"].as_str(), row["messageCode"].as_str()),
                (Some("not_installed"), Some("not_installed")),
                "{folder}/{name}"
            );
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_standard_link_moving_between_versioned_downloads_still_verifies() {
        let root = tempfile::tempdir().expect("root");
        let downloads = root.path().join("home/.grok/downloads");
        for version in ["2.0.9", "2.0.10"] {
            executable(
                &downloads.join(format!("agent-host-{version}-linux-x86_64")),
                "fixture",
            );
        }
        let bin = root.path().join("home/.grok/bin");
        std::fs::create_dir_all(&bin).expect("bin");
        let standard = bin.join("agent-host");
        std::os::unix::fs::symlink("../downloads/agent-host-2.0.9-linux-x86_64", &standard)
            .expect("link");
        let runs = Arc::new(Mutex::new(Vec::new()));
        let seen = runs.clone();
        let entry = standard.clone();
        let system: Arc<dyn System> = FakeSystem::answering(move |spec| {
            assert_eq!(
                Path::new(&spec.argv[0]),
                entry.as_path(),
                "the standard entry"
            );
            seen.lock().expect("runs").push(spec.argv.clone());
            if spec.argv[1] == "update" {
                std::fs::remove_file(&entry).expect("unlink");
                std::os::unix::fs::symlink("../downloads/agent-host-2.0.10-linux-x86_64", &entry)
                    .expect("relink");
                return Ok(CommandOutput::default());
            }
            let target = entry.canonicalize().expect("target");
            let name = target
                .file_name()
                .expect("name")
                .to_string_lossy()
                .into_owned();
            let version = name
                .trim_start_matches("agent-host-")
                .trim_end_matches("-linux-x86_64")
                .to_owned();
            Ok(CommandOutput {
                stdout: format!("grok {version} (abc)\n"),
            })
        });
        let cx = context(root.path(), Platform::Ubuntu, system);
        let row = attempt(&GROK, &cx).await.to_value();
        assert_eq!(
            (
                row["status"].as_str(),
                row["messageCode"].as_str(),
                row["previousVersion"].as_str(),
                row["version"].as_str()
            ),
            (
                Some("updated"),
                Some("grok_updated"),
                Some("2.0.9"),
                Some("2.0.10")
            )
        );
        assert_eq!(
            words(&runs.lock().expect("runs")),
            ["--version", "update", "--version"]
        );
    }
}
