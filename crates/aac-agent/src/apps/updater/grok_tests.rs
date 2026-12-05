use super::*;
use crate::apps::updater::tests::{FakeSystem, host};
use base64::Engine as _;
use std::ffi::OsString;
use std::sync::{Arc, Mutex};

const OLD: &str = "2.0.8";
const NEW: &str = "2.0.9";
#[cfg(unix)]
const OFFLINE: &str = "Error: couldn't reach a Grok update source:\n  http://127.0.0.1:1: GET http://127.0.0.1:1/latest?nocache: error sending request for url (http://127.0.0.1:1/latest?nocache): client error (Connect): tcp connect error: Connection refused (os error 111)";

type Script = Arc<Mutex<Vec<Vec<OsString>>>>;

fn grok() -> &'static dyn AppUpdater {
    updater("grok-build").expect("Grok Build has an updater")
}

fn executable(path: &Path, text: &str) {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).expect("folder");
    }
    std::fs::write(path, text).expect("write");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("mode");
    }
}

#[cfg(unix)]
fn link(target: impl AsRef<Path>, link: &Path) {
    if let Some(folder) = link.parent() {
        std::fs::create_dir_all(folder).expect("folder");
    }
    let _ = std::fs::remove_file(link);
    std::os::unix::fs::symlink(target.as_ref(), link).expect("link");
}

#[cfg(unix)]
fn migrated(root: &Path) -> PathBuf {
    let download = root.join("home/.grok/downloads/agent-host-2.0.8-linux-x86_64");
    executable(&download, "fixture");
    link(
        "../downloads/agent-host-2.0.8-linux-x86_64",
        &root.join("home/.grok/bin/agent-host"),
    );
    for name in ["agent", "cursor-agent", "grok"] {
        link(
            root.join("home/.grok/bin/agent-host"),
            &root.join("home/.local/bin").join(name),
        );
    }
    download
}

#[cfg(unix)]
fn installed(root: &Path) -> PathBuf {
    let download = root.join("home/.grok/downloads/agent-host-2.0.9-macos-arm64");
    executable(&download, "fixture");
    link(
        "../downloads/agent-host-2.0.9-macos-arm64",
        &root.join("home/.grok/bin/agent-host"),
    );
    for name in ["grok", "agent"] {
        link("agent-host", &root.join("home/.grok/bin").join(name));
    }
    for name in ["agent-host", "grok", "agent"] {
        link(
            root.join("home/.grok/bin").join(name),
            &root.join("home/.local/bin").join(name),
        );
    }
    download
}

fn windows(root: &Path) -> (PathBuf, PathBuf) {
    let bin = root.join("home").join(".grok/bin");
    for name in ["agent-host.exe", "grok.exe", "agent.exe"] {
        executable(&bin.join(name), "fixture");
    }
    executable(&bin.join("agent-host.version"), "2.0.8\n");
    (bin.join("agent-host.exe"), bin.join("agent-host.version"))
}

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

fn words(argv: &[OsString]) -> String {
    let Some(at) = argv.iter().position(|arg| arg == "-EncodedCommand") else {
        return argv
            .iter()
            .map(|arg| arg.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ");
    };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(argv[at + 1].to_string_lossy().as_bytes())
        .expect("encoded command");
    let units: Vec<u16> = bytes
        .chunks(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    String::from_utf16(&units).expect("script")
}

fn system(
    version: Arc<Mutex<String>>,
    update: impl Fn(&Arc<Mutex<String>>, &str) -> Result<(), UpdateFailure> + Send + Sync + 'static,
) -> (Arc<dyn System>, Script) {
    let runs: Script = Arc::new(Mutex::new(Vec::new()));
    let seen = runs.clone();
    let inner: Arc<dyn System> = FakeSystem::answering(move |spec| {
        let text = words(&spec.argv);
        seen.lock().expect("runs").push(spec.argv.clone());
        if text.ends_with("--version") {
            return Ok(CommandOutput {
                stdout: format!(
                    "grok {} (a43f92cc35ed, public 1.0.100) [unified]\n",
                    *version.lock().expect("version")
                ),
            });
        }
        if text.contains("update") {
            return update(&version, &text).map(|_| CommandOutput::default());
        }
        Ok(CommandOutput::default())
    });
    (inner, runs)
}

#[cfg(unix)]
fn mac_session(seen: Script) -> Arc<dyn System> {
    FakeSystem::answering(move |spec| {
        let words: Vec<String> = spec
            .argv
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        seen.lock().expect("runs").push(spec.argv.clone());
        assert_eq!(
            words[0], "/bin/launchctl",
            "the Grok Build launcher itself never runs on the Mac"
        );
        match words.get(1).map(String::as_str) {
            Some("print") if words[2].matches('/').count() == 1 => Ok(CommandOutput::default()),
            Some("print") => Ok(CommandOutput {
                stdout: "\tstate = not running\n\tlast exit code = 0\n".into(),
            }),
            Some("bootstrap" | "bootout") => Ok(CommandOutput::default()),
            other => panic!("only launchctl may run: {other:?}"),
        }
    })
}

fn pair(row: &Value, left: &str, right: &str) -> (Option<String>, Option<String>) {
    (
        row[left].as_str().map(str::to_owned),
        row[right].as_str().map(str::to_owned),
    )
}

#[cfg(unix)]
#[tokio::test]
async fn a_migrated_grok_build_on_ubuntu_is_found_inside_its_own_folder() {
    let root = tempfile::tempdir().expect("root");
    let download = migrated(root.path());
    let version = Arc::new(Mutex::new(NEW.to_owned()));
    let (fake, runs) = system(version, |_, _| Ok(()));
    let cx = context(root.path(), Platform::Ubuntu, fake);
    let row = attempt(grok(), &cx).await.to_value();
    assert_eq!(
        pair(&row, "status", "messageCode"),
        (Some("current".into()), Some("current".into()))
    );
    assert_eq!(
        pair(&row, "version", "manager"),
        (Some(NEW.into()), Some("native".into()))
    );
    assert_eq!(row["diagnostics"]["cause"], "none");
    let runs = runs.lock().expect("runs").clone();
    let probed: Vec<_> = runs
        .iter()
        .filter(|argv| argv.last().is_some_and(|arg| arg == "--version"))
        .map(|argv| std::fs::canonicalize(&argv[0]).expect("launcher"))
        .collect();
    assert!(
        !probed.is_empty(),
        "the version came from the vendor's own command"
    );
    assert!(probed.iter().all(|path| *path == download));
}

#[cfg(unix)]
#[tokio::test]
async fn a_grok_build_on_the_mac_is_read_from_its_link_without_running_the_launcher() {
    let root = tempfile::tempdir().expect("root");
    installed(root.path());
    let runs: Script = Arc::new(Mutex::new(Vec::new()));
    let cx = context(root.path(), Platform::Mac, mac_session(runs.clone()));
    let row = attempt(grok(), &cx).await.to_value();
    assert_eq!(
        pair(&row, "status", "version"),
        (Some("current".into()), Some(NEW.into()))
    );
    let words: Vec<String> = runs
        .lock()
        .expect("runs")
        .iter()
        .map(|argv| argv[1].to_string_lossy().into_owned())
        .collect();
    assert_eq!(words, ["print", "bootstrap", "print", "bootout"]);
}

#[tokio::test]
async fn a_grok_build_on_windows_reads_the_vendors_version_file_and_updates_its_binary_directly() {
    let root = tempfile::tempdir().expect("root");
    let (binary, version_file) = windows(root.path());
    let version = Arc::new(Mutex::new(OLD.to_owned()));
    let (fake, runs) = system(version, move |version, text| {
        assert!(
            text.contains("agent-host.exe"),
            "update ran the binary: {text}"
        );
        assert!(
            !text.contains("powershell") && !text.contains(".ps1") && !text.contains(".cmd"),
            "no script runs for Grok Build on Windows: {text}"
        );
        executable(&version_file, "2.0.9\n");
        *version.lock().expect("version") = NEW.to_owned();
        Ok(())
    });
    let cx = context(root.path(), Platform::Windows, fake);
    let row = attempt(grok(), &cx).await.to_value();
    assert_eq!(
        pair(&row, "status", "messageCode"),
        (Some("updated".into()), Some("grok_updated".into()))
    );
    assert_eq!(
        pair(&row, "previousVersion", "version"),
        (Some(OLD.into()), Some(NEW.into()))
    );
    assert_eq!(
        (
            row["updateAttempted"].as_bool(),
            row["manager"].as_str(),
            row["diagnostics"]["owner"]["executable"].as_str(),
        ),
        (
            Some(true),
            Some("native"),
            Some(shared::display_path(&cx.host, &binary).as_str())
        )
    );
    let runs = runs.lock().expect("runs").clone();
    assert_eq!(
        runs.len(),
        1,
        "the installed version came from the vendor's version file"
    );
    assert_eq!(Path::new(&runs[0][0]), binary.as_path());
    assert_eq!(runs[0][1], "update");
}

#[tokio::test]
async fn without_grok_build_the_row_is_not_installed_on_three_platforms() {
    for platform in [Platform::Ubuntu, Platform::Mac, Platform::Windows] {
        let root = tempfile::tempdir().expect("root");
        let cx = context(
            root.path(),
            platform,
            FakeSystem::answering(|_| panic!("nothing may run")),
        );
        let row = attempt(grok(), &cx).await.to_value();
        assert_eq!(
            pair(&row, "status", "messageCode"),
            (Some("not_installed".into()), Some("not_installed".into()))
        );
        assert_eq!(row["diagnostics"], json!({"cause": "none"}));
    }
}

#[cfg(unix)]
#[tokio::test]
async fn grok_build_updates_and_keeps_its_version_when_there_is_nothing_new() {
    let root = tempfile::tempdir().expect("root");
    migrated(root.path());
    let version = Arc::new(Mutex::new(OLD.to_owned()));
    let (fake, runs) = system(version, |version, _| {
        *version.lock().expect("version") = NEW.to_owned();
        Ok(())
    });
    let cx = context(root.path(), Platform::Ubuntu, fake);
    let row = attempt(grok(), &cx).await.to_value();
    assert_eq!(
        pair(&row, "status", "messageCode"),
        (Some("updated".into()), Some("grok_updated".into()))
    );
    assert_eq!(
        pair(&row, "previousVersion", "version"),
        (Some(OLD.into()), Some(NEW.into()))
    );
    assert_eq!(row["updateAttempted"], true);
    let updates: Vec<_> = runs
        .lock()
        .expect("runs")
        .iter()
        .filter(|argv| argv.last().is_some_and(|arg| arg == "update"))
        .cloned()
        .collect();
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].len(), 2);
    let launcher = std::fs::canonicalize(&updates[0][0]).expect("launcher");
    let own = std::fs::canonicalize(root.path().join("home/.grok")).expect("Grok folder");
    assert!(launcher.starts_with(own));
}

#[cfg(unix)]
#[tokio::test]
async fn a_grok_build_version_that_went_down_is_a_failure_with_both_versions() {
    let root = tempfile::tempdir().expect("root");
    migrated(root.path());
    let version = Arc::new(Mutex::new(NEW.to_owned()));
    let (fake, _) = system(version, |version, _| {
        *version.lock().expect("version") = OLD.to_owned();
        Ok(())
    });
    let cx = context(root.path(), Platform::Ubuntu, fake);
    let row = attempt(grok(), &cx).await.to_value();
    assert_eq!(
        pair(&row, "status", "messageCode"),
        (Some("failed".into()), Some("version_went_down".into()))
    );
    assert_eq!(
        pair(&row, "previousVersion", "version"),
        (Some(NEW.into()), Some(OLD.into()))
    );
    assert_eq!(row["updateAttempted"], true);
}

#[cfg(unix)]
#[tokio::test]
async fn a_grok_update_that_cannot_reach_its_source_fails_and_keeps_the_output() {
    let root = tempfile::tempdir().expect("root");
    migrated(root.path());
    let version = Arc::new(Mutex::new(OLD.to_owned()));
    let (fake, _) = system(version, |_, _| {
        Err(UpdateFailure {
            output: OFFLINE.into(),
            exit_code: Some(1),
            ..UpdateFailure::failed()
        })
    });
    let cx = context(root.path(), Platform::Ubuntu, fake);
    let row = attempt(grok(), &cx).await.to_value();
    assert_eq!(
        pair(&row, "status", "messageCode"),
        (Some("failed".into()), Some("update_failed".into()))
    );
    assert_eq!(
        pair(&row, "previousVersion", "version"),
        (Some(OLD.into()), Some(OLD.into()))
    );
    assert_eq!(row["updateAttempted"], true);
    let diagnostics = &row["diagnostics"];
    let output = diagnostics["output"]
        .as_str()
        .expect("the vendor's words are kept");
    assert_eq!(output, "Error: couldn't reach a Grok update source:");
    let shown = crate::apps::updater::runner::sanitize(row.clone());
    assert_eq!(shown["diagnostics"]["output"], output, "{shown}");
    assert_eq!(diagnostics["tool"], "grok");
    assert_eq!(diagnostics["exitCode"], 1);
    assert_eq!(diagnostics["cause"], "installer_failed");
}

#[cfg(unix)]
#[tokio::test]
async fn a_version_that_is_not_grok_builds_own_is_an_unknown_not_a_version() {
    let root = tempfile::tempdir().expect("root");
    migrated(root.path());
    for stdout in [
        "grok 2.0\n",
        "v2.0.9\n",
        "grok 2026.12.02-8b70b6c\n",
        "agent 2.0.9\n",
    ] {
        let cx = context(
            root.path(),
            Platform::Ubuntu,
            FakeSystem::answering(move |_| {
                Ok(CommandOutput {
                    stdout: stdout.into(),
                })
            }),
        );
        let row = attempt(grok(), &cx).await.to_value();
        assert_eq!(
            pair(&row, "status", "messageCode"),
            (Some("unknown".into()), Some("readiness_unknown".into())),
            "{stdout}"
        );
        assert_eq!(
            row["diagnostics"]["reason"], "version_probe_failed",
            "{stdout}"
        );
    }
}
