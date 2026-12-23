#![cfg(test)]
#[cfg_attr(not(unix), allow(unused_imports))]
use super::rpc::Origin;
use super::*;
use crate::apps::updater::{
    CommandOutput, Diagnostics, Downloaded, Fingerprint, ProcessTable, System, attempt,
    tests::FakeSystem, updater,
};
use base64::Engine as _;
use std::{
    collections::VecDeque,
    io::{Read as _, Write as _},
    net::TcpListener,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

const OLD: &str = "0.0.46-nightly.20261006.2735";
const NEW: &str = "0.0.46-nightly.20261007.2774";
const SELF_OLD: &str = "0.1.12-nightly.20261120.4994";
const SELF_NEW: &str = "0.1.12-nightly.20261120.5009";
const TOKEN: &str = "private-rpc-fixture-secret";

#[cfg_attr(not(unix), allow(dead_code))]
fn named(number: u32) -> String {
    format!("0.0.46-nightly.20261007.{number}")
}

fn write_plist(bundle: &Path, bundle_id: &str, version: &str) {
    let contents = bundle.join("Contents");
    std::fs::create_dir_all(&contents).expect("contents dir");
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<dict>\n\
         <key>Nested</key><dict><key>CFBundleShortVersionString</key><string>9.9.9-nightly.20990101.9999</string></dict>\n\
         <key>CFBundleIdentifier</key><string>{bundle_id}</string>\n\
         <key>CFBundleShortVersionString</key><string>{version}</string>\n\
         </dict>\n</plist>\n"
    );
    std::fs::write(contents.join("Info.plist"), xml).expect("plist");
}

fn write_asar(executable: &Path, version: &str, name: &str) {
    std::fs::create_dir_all(executable.parent().expect("parent")).expect("parent dir");
    std::fs::write(executable, b"").expect("exe");
    let package = serde_json::to_vec(&json!({"name": name, "version": version})).expect("pkg");
    let header = serde_json::to_vec(&json!({
        "files": {"package.json": {"size": package.len(), "offset": "0"}}
    }))
    .expect("header");
    let pad = (4 - (header.len() % 4)) % 4;
    let mut padded = header.clone();
    padded.resize(header.len() + pad, 0);
    let mut raw = Vec::new();
    for word in [
        4_u32,
        (8 + padded.len()) as u32,
        (4 + padded.len()) as u32,
        header.len() as u32,
    ] {
        raw.extend_from_slice(&word.to_le_bytes());
    }
    raw.extend_from_slice(&padded);
    raw.extend_from_slice(&package);
    let resources = executable.parent().expect("parent").join("resources");
    std::fs::create_dir_all(&resources).expect("resources");
    std::fs::write(resources.join("app.asar"), raw).expect("asar");
}

fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
    let mut body = Vec::new();
    let mut directory = Vec::new();
    for (name, data) in entries {
        let mut crc = 0xffff_ffff_u32;
        for byte in *data {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xedb8_8320
                } else {
                    crc >> 1
                };
            }
        }
        crc = !crc;
        let offset = u32::try_from(body.len()).expect("offset");
        let size = u32::try_from(data.len()).expect("size");
        let name_len = u16::try_from(name.len()).expect("name");
        body.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04, 20, 0, 0, 8, 0, 0, 0, 0, 0, 0]);
        body.extend_from_slice(&crc.to_le_bytes());
        body.extend_from_slice(&size.to_le_bytes());
        body.extend_from_slice(&size.to_le_bytes());
        body.extend_from_slice(&name_len.to_le_bytes());
        body.extend_from_slice(&0_u16.to_le_bytes());
        body.extend_from_slice(name.as_bytes());
        body.extend_from_slice(data);
        directory
            .extend_from_slice(&[0x50, 0x4b, 0x01, 0x02, 20, 3, 20, 0, 0, 8, 0, 0, 0, 0, 0, 0]);
        directory.extend_from_slice(&crc.to_le_bytes());
        directory.extend_from_slice(&size.to_le_bytes());
        directory.extend_from_slice(&size.to_le_bytes());
        directory.extend_from_slice(&name_len.to_le_bytes());
        directory.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0]);
        directory.extend_from_slice(&(0o100_644_u32 << 16).to_le_bytes());
        directory.extend_from_slice(&offset.to_le_bytes());
        directory.extend_from_slice(name.as_bytes());
    }
    let start = u32::try_from(body.len()).expect("start");
    let count = u16::try_from(entries.len()).expect("count");
    let size = u32::try_from(directory.len()).expect("size");
    body.extend_from_slice(&directory);
    body.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0]);
    body.extend_from_slice(&count.to_le_bytes());
    body.extend_from_slice(&count.to_le_bytes());
    body.extend_from_slice(&size.to_le_bytes());
    body.extend_from_slice(&start.to_le_bytes());
    body.extend_from_slice(&0_u16.to_le_bytes());
    std::fs::write(path, body).expect("zip");
}

type RunFn = Box<dyn Fn(&CommandSpec) -> Result<CommandOutput, UpdateFailure> + Send + Sync>;
type FetchFn = Box<dyn Fn(&str) -> Result<Vec<u8>, UpdateFailure> + Send + Sync>;
type DownloadFn = Box<dyn Fn(&str, &Path, u64) -> Result<Downloaded, UpdateFailure> + Send + Sync>;
type ProcessesFn = Box<dyn Fn(Platform) -> Result<ProcessTable, UpdateFailure> + Send + Sync>;

struct MockSystem {
    runs: Mutex<Vec<Vec<OsString>>>,
    run_fn: RunFn,
    fetch_fn: FetchFn,
    download_fn: DownloadFn,
    processes_fn: ProcessesFn,
}

impl MockSystem {
    fn new() -> Self {
        Self {
            runs: Mutex::new(Vec::new()),
            run_fn: Box::new(|_| Ok(CommandOutput::default())),
            fetch_fn: Box::new(|_| Err(UpdateFailure::failed())),
            download_fn: Box::new(|_, _, _| Err(UpdateFailure::failed())),
            processes_fn: Box::new(|_| Ok(ProcessTable::default())),
        }
    }

    fn on_run(
        mut self,
        f: impl Fn(&CommandSpec) -> Result<CommandOutput, UpdateFailure> + Send + Sync + 'static,
    ) -> Self {
        self.run_fn = Box::new(f);
        self
    }

    fn on_fetch(
        mut self,
        f: impl Fn(&str) -> Result<Vec<u8>, UpdateFailure> + Send + Sync + 'static,
    ) -> Self {
        self.fetch_fn = Box::new(f);
        self
    }

    fn on_download(
        mut self,
        f: impl Fn(&str, &Path, u64) -> Result<Downloaded, UpdateFailure> + Send + Sync + 'static,
    ) -> Self {
        self.download_fn = Box::new(f);
        self
    }

    fn runs(&self) -> Vec<Vec<String>> {
        self.runs
            .lock()
            .expect("runs")
            .iter()
            .map(|argv| {
                argv.iter()
                    .map(|word| word.to_string_lossy().into_owned())
                    .collect()
            })
            .collect()
    }
}

impl System for MockSystem {
    fn run<'a>(
        &'a self,
        spec: &'a CommandSpec,
        diagnostics: &'a Mutex<Diagnostics>,
    ) -> BoxFuture<'a, Result<CommandOutput, UpdateFailure>> {
        Box::pin(async move {
            self.runs.lock().expect("runs").push(spec.argv.clone());
            let answer = (self.run_fn)(spec);
            if !spec.quiet {
                let exit = match &answer {
                    Ok(_) => Some(0),
                    Err(failure) => failure.exit_code,
                };
                diagnostics.lock().expect("record").ran(
                    &spec.argv,
                    spec.label,
                    exit,
                    Some(answer.is_err()),
                );
            }
            answer
        })
    }

    fn processes(&self, platform: Platform) -> BoxFuture<'_, Result<ProcessTable, UpdateFailure>> {
        Box::pin(async move { (self.processes_fn)(platform) })
    }

    fn download<'a>(
        &'a self,
        url: &'a str,
        destination: &'a Path,
        maximum: u64,
        _timeout: Duration,
    ) -> BoxFuture<'a, Result<Downloaded, UpdateFailure>> {
        Box::pin(async move { (self.download_fn)(url, destination, maximum) })
    }

    fn fetch<'a>(
        &'a self,
        url: &'a str,
        _prefix: &'a str,
        _maximum: u64,
        _timeout: Duration,
    ) -> BoxFuture<'a, Result<Vec<u8>, UpdateFailure>> {
        Box::pin(async move { (self.fetch_fn)(url) })
    }

    fn fingerprint<'a>(&'a self, _: &'a str, _: Duration) -> BoxFuture<'a, Option<Fingerprint>> {
        Box::pin(async { None })
    }
}

fn make_host(
    root: &Path,
    home: PathBuf,
    platform: Platform,
    arch: &'static str,
) -> Arc<crate::apps::Host> {
    Arc::new(crate::apps::Host {
        platform,
        local: home.join("AppData/Local"),
        roaming: home.join("AppData/Roaming"),
        home,
        program_files: root.join("Program Files"),
        path: Vec::new(),
        path_ext: vec![".EXE".into()],
        powershell: None,
        npm_prefix: None,
        arch,
        system_root: Some(root.join("system")),
    })
}

fn context_with_arch(
    root: &Path,
    platform: Platform,
    arch: &'static str,
    system: Arc<dyn System>,
) -> Context {
    Context::new(
        platform,
        make_host(root, root.join("home"), platform, arch),
        system,
        Arc::new(Shared::default()),
        Instant::now() + Duration::from_secs(600),
        root.join("stage"),
        root.join("state"),
        || false,
        |_| {},
    )
}

fn create_runtime(home: &Path, version: &str) -> PathBuf {
    let binary = home.join(".t3/runtime/versions").join(version).join("t3");
    std::fs::create_dir_all(binary.parent().expect("parent")).expect("dir");
    std::fs::write(&binary, b"").expect("binary");
    binary
}

#[cfg(unix)]
type ProcEntry<'a> = (&'a str, Option<&'a Path>, &'a [&'a str], &'a [&'a str]);

#[cfg(unix)]
fn create_fake_proc(root: &Path, entries: &[ProcEntry<'_>]) -> PathBuf {
    let proc = tempfile::Builder::new()
        .prefix("proc-")
        .tempdir_in(root)
        .expect("proc")
        .keep();
    for (pid, exe, argv, children) in entries {
        let task = proc.join(pid).join("task").join(pid);
        std::fs::create_dir_all(&task).expect("task");
        if let Some(exe) = exe {
            let target = exe.canonicalize().unwrap_or_else(|_| exe.to_path_buf());
            std::os::unix::fs::symlink(target, proc.join(pid).join("exe")).expect("exe");
        }
        let mut cmdline = Vec::new();
        for item in *argv {
            cmdline.extend_from_slice(item.as_bytes());
            cmdline.push(0);
        }
        std::fs::write(proc.join(pid).join("cmdline"), cmdline).expect("cmdline");
        let text: String = children.iter().map(|c| format!("{c} ")).collect();
        std::fs::write(task.join("children"), text).expect("children");
    }
    proc
}

#[cfg(unix)]
fn runtime_layout(home: &Path, numbers: &[u32], active: u32) -> PathBuf {
    let versions = home.join(".t3/runtime/versions");
    for &number in numbers {
        create_runtime(home, &named(number));
    }
    let versions = versions.canonicalize().expect("versions");
    common::write_private_json(
        &home.join(".t3/runtime/service-state.json"),
        &json!({"protocol": 3, "activeVersion": named(active)}),
    )
    .expect("service-state");
    let local_bin = home.join(".local/bin");
    std::fs::create_dir_all(&local_bin).expect("local bin");
    let _ = std::fs::remove_file(local_bin.join("t3"));
    std::os::unix::fs::symlink(
        versions.join(named(active)).join("t3"),
        local_bin.join("t3"),
    )
    .expect("launcher");
    versions
}

#[tokio::test]
async fn t3_updater_is_ported() {
    let root = tempfile::tempdir().expect("root");
    for platform in [Platform::Ubuntu, Platform::Mac, Platform::Windows] {
        let sys = FakeSystem::answering(|_| Ok(CommandOutput::default()));
        let cx = context_with_arch(root.path(), platform, "x86_64", sys);
        let row = attempt(updater("t3-code").expect("t3-code"), &cx)
            .await
            .to_value();
        assert_eq!(
            (row["status"].as_str(), row["messageCode"].as_str()),
            (Some("not_installed"), Some("not_installed")),
            "platform {platform:?}"
        );
    }
}

#[tokio::test]
async fn windows_detects_full_nightly_from_asar_and_rejects_impostor() {
    let root = tempfile::tempdir().expect("root");
    let sys = Arc::new(MockSystem::new());
    let cx = context_with_arch(root.path(), Platform::Windows, "x86_64", sys);
    let executable = cx.host.local.join("Programs/t3code").join(WINDOWS_NAME);
    write_asar(&executable, NEW, "t3code");
    let install = detect_t3(&cx).await.expect("windows install");
    assert_eq!(install.version.as_deref(), Some(NEW));
    assert_eq!(install.package_root.as_deref(), executable.parent());
    assert_eq!(install.manager, "official-download");

    write_asar(&executable, NEW, "impostor");
    let impostor = detect_t3(&cx).await.expect("impostor install");
    assert_eq!(impostor.version, None);
}

#[tokio::test]
async fn mac_detects_full_nightly_from_xml_plist_without_shelling_out() {
    let root = tempfile::tempdir().expect("root");
    let sys = Arc::new(MockSystem::new());
    let cx = context_with_arch(root.path(), Platform::Mac, "aarch64", sys.clone());
    let bundle = cx.host.system(processes::T3_MAC_BUNDLE);
    write_plist(&bundle, MAC_ID, NEW);
    let install = detect_t3(&cx).await.expect("mac install");
    assert_eq!(install.version.as_deref(), Some(NEW));
    assert_eq!(install.identity.as_deref(), Some(MAC_ID));
    assert_eq!(install.publisher.as_deref(), Some(MAC_TEAM));
    assert!(sys.runs().is_empty(), "XML plist needs no plutil call");

    write_plist(&bundle, "com.other.app", NEW);
    let wrong = detect_t3(&cx).await.expect("wrong id");
    assert_eq!(wrong.version, None);
}

#[tokio::test]
async fn absent_installations_never_probe() {
    let root = tempfile::tempdir().expect("root");
    let sys = Arc::new(MockSystem::new());
    for platform in [Platform::Ubuntu, Platform::Mac, Platform::Windows] {
        let cx = context_with_arch(root.path(), platform, "x86_64", sys.clone());
        assert!(detect_t3(&cx).await.is_none());
    }
    assert!(sys.runs().is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn unix_symlink_runtime_detection_uses_launcher_rejects_unselected_versions_and_propagates_timeout()
 {
    let root = tempfile::tempdir().expect("root");
    let home = root.path().join("home");
    let old_bin = create_runtime(&home, OLD);
    let _new_bin = create_runtime(&home, NEW);
    let sys_idle = Arc::new(MockSystem::new());
    let cx_idle = context_with_arch(root.path(), Platform::Ubuntu, "x86_64", sys_idle);
    assert!(detect_t3(&cx_idle).await.is_none());

    let launcher = home.join(".local/bin/t3");
    std::fs::create_dir_all(launcher.parent().expect("bin")).expect("bin");
    std::os::unix::fs::symlink(&old_bin, &launcher).expect("symlink");

    let sys = Arc::new(MockSystem::new().on_run(|_| Err(UpdateFailure::new("timeout"))));
    let cx = context_with_arch(root.path(), Platform::Ubuntu, "x86_64", sys);
    let install = detect_t3(&cx).await.expect("runtime");
    assert_eq!(install.path, launcher);
    assert_eq!(install.probe, Probe::Timeout);
    assert_eq!(install.version, None);
}

#[tokio::test]
async fn release_selection_ignores_drafts_and_stable_and_paginates() {
    let root = tempfile::tempdir().expect("root");
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_ref = Arc::clone(&calls);
    let sys = Arc::new(MockSystem::new().on_fetch(move |url| {
        calls_ref.fetch_add(1, Ordering::SeqCst);
        if url == RELEASES {
            Ok(serde_json::to_vec(&json!([
                {"tag_name": "v99.0.0"},
                {"tag_name": "v9.0.0-nightly.20261007.9999", "draft": true},
            ]))
            .expect("json"))
        } else if url == format!("{RELEASES}&page=2") {
            Ok(serde_json::to_vec(&json!([
                {"tag_name": format!("v{OLD}")},
                {"tag_name": format!("v{NEW}")},
            ]))
            .expect("json"))
        } else {
            Err(UpdateFailure::failed())
        }
    }));
    let cx = context_with_arch(root.path(), Platform::Ubuntu, "x86_64", sys);
    assert_eq!(latest_release(&cx).await.expect("latest"), NEW);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn checksum_failure_never_executes_installer_or_stops_processes() {
    let root = tempfile::tempdir().expect("root");
    let max_seen = Arc::new(Mutex::new(Vec::new()));
    let max_ref = Arc::clone(&max_seen);
    let sys = Arc::new(
        MockSystem::new()
            .on_fetch(|_| {
                Ok(serde_json::to_vec(&json!([{"tag_name": format!("v{NEW}")}])).expect("json"))
            })
            .on_download(move |url, dest, max| {
                max_ref.lock().expect("max").push(max);
                if url.ends_with("nightly.yml") {
                    let asset = format!("T3-Code-{NEW}-x64.exe");
                    let checksum = base64::engine::general_purpose::STANDARD.encode([b'x'; 64]);
                    std::fs::write(
                        dest,
                        format!(
                            "version: {NEW}\nfiles:\n  - url: {asset}\n    sha512: {checksum}\n"
                        ),
                    )
                    .expect("manifest");
                } else {
                    std::fs::write(dest, b"untrusted fixture").expect("pkg");
                }
                Ok(Downloaded {
                    bytes: 17,
                    url: url.into(),
                })
            }),
    );
    let cx = context_with_arch(root.path(), Platform::Windows, "x86_64", sys.clone());
    let exe = cx.host.local.join("Programs/t3code").join(WINDOWS_NAME);
    write_asar(&exe, OLD, "t3code");
    let mut install = Installed::new(
        "t3-code",
        Platform::Windows,
        exe.clone(),
        Some(OLD.into()),
        "official-download",
    );
    install.package_root = exe.parent().map(Path::to_path_buf);
    let row = update_t3_with(
        &cx,
        &install,
        Path::new("/proc"),
        |_| async { false },
        |_| async { Err(Fault::generic()) },
        |_| async { false },
    )
    .await
    .to_value();
    assert_eq!(row["status"], "failed");
    assert_eq!(row["messageCode"], "signature_failed");
    assert_eq!(
        max_seen.lock().expect("max").as_slice(),
        &[65_536, MAX_PACKAGE]
    );
    assert!(sys.runs().is_empty());
}

#[tokio::test]
async fn download_blocked_maps_to_update_failed_and_current_skips_downloads() {
    let root = tempfile::tempdir().expect("root");
    let downloads = Arc::new(AtomicUsize::new(0));
    let dl_ref = Arc::clone(&downloads);
    let sys = Arc::new(
        MockSystem::new()
            .on_fetch(|_| {
                Ok(serde_json::to_vec(&json!([{"tag_name": format!("v{NEW}")}])).expect("json"))
            })
            .on_download(move |_, _, _| {
                dl_ref.fetch_add(1, Ordering::SeqCst);
                Err(UpdateFailure::new("download_blocked"))
            }),
    );
    let cx = context_with_arch(root.path(), Platform::Mac, "aarch64", sys);
    let bundle = cx.host.system(processes::T3_MAC_BUNDLE);
    write_plist(&bundle, MAC_ID, NEW);
    let current = Installed::new(
        "t3-code",
        Platform::Mac,
        bundle.clone(),
        Some(NEW.into()),
        "official-download",
    );
    let row = update_t3_with(
        &cx,
        &current,
        Path::new("/proc"),
        |_| async { false },
        |_| async { Err(Fault::generic()) },
        |_| async { false },
    )
    .await
    .to_value();
    assert_eq!(row["status"], "current");
    assert_eq!(row["updateAttempted"], false);
    assert_eq!(downloads.load(Ordering::SeqCst), 0);

    write_plist(&bundle, MAC_ID, OLD);
    let older = Installed::new(
        "t3-code",
        Platform::Mac,
        bundle.clone(),
        Some(OLD.into()),
        "official-download",
    );
    let blocked = update_t3_with(
        &cx,
        &older,
        Path::new("/proc"),
        |_| async { false },
        |_| async { Err(Fault::generic()) },
        |_| async { false },
    )
    .await
    .to_value();
    assert_eq!(blocked["status"], "failed");
    assert_eq!(blocked["messageCode"], "update_failed");

    write_plist(&bundle, MAC_ID, NEW);
    let changed = update_t3_with(
        &cx,
        &older,
        Path::new("/proc"),
        |_| async { false },
        |_| async { Err(Fault::generic()) },
        |_| async { false },
    )
    .await
    .to_value();
    assert_eq!(changed["status"], "restart_failed");
    assert_eq!(changed["messageCode"], "update_failed");
}

#[cfg(unix)]
#[tokio::test]
async fn ubuntu_runtime_update_schedules_detached_worker_and_reloads_stale_unit() {
    let root = tempfile::tempdir().expect("root");
    let acp_unit = root
        .path()
        .join("home/.config/systemd/user")
        .join(shared::ACP_UNIT);
    std::fs::create_dir_all(acp_unit.parent().expect("unit")).expect("unit dir");
    std::fs::write(&acp_unit, "[Unit]\n").expect("unit");

    let sys = Arc::new(
        MockSystem::new()
            .on_fetch(|_| {
                Ok(serde_json::to_vec(&json!([{"tag_name": format!("v{NEW}")}])).expect("json"))
            })
            .on_run(|spec| {
                let words: Vec<String> = spec
                    .argv
                    .iter()
                    .map(|a| a.to_string_lossy().into_owned())
                    .collect();
                if words.iter().any(|w| w == "--version") {
                    return Ok(CommandOutput {
                        stdout: format!("{NEW}\n"),
                    });
                }
                if words.iter().any(|w| w == "--property=NeedDaemonReload") {
                    return Ok(CommandOutput {
                        stdout: "yes\n".into(),
                    });
                }
                Ok(CommandOutput::default())
            }),
    );
    let cx = context_with_arch(root.path(), Platform::Ubuntu, "x86_64", sys.clone());
    let runtime = create_runtime(&cx.host.home, OLD);
    let install = Installed::new(
        "t3-code",
        Platform::Ubuntu,
        runtime,
        Some(OLD.into()),
        "native",
    );
    let proc = create_fake_proc(root.path(), &[]);
    let row = update_t3_with(
        &cx,
        &install,
        &proc,
        |_| async { false },
        |_| async { Err(Fault::generic()) },
        |_| async { false },
    )
    .await
    .to_value();
    assert_eq!(row["status"], "updated");
    assert_eq!(row["messageCode"], "t3_restart_scheduled");
    assert_eq!(row["version"], NEW);
    assert_eq!(row["restartedProcesses"], 0);
    assert_eq!(
        row["restartTargets"],
        json!([{"kind": "systemd", "service": "t3code.service", "delaySeconds": 30}])
    );

    let runs = sys.runs();
    assert!(runs[0].ends_with(&[
        "update".into(),
        NEW.into(),
        "--channel".into(),
        "nightly".into()
    ]));
    assert!(!runs[0].contains(&"--yes".into()));
    assert!(
        runs.iter()
            .any(|argv| argv.ends_with(&["daemon-reload".into()]))
    );
    assert!(!runs.iter().any(|argv| argv.iter().any(|w| w == "restart")));
    let schedule = runs.last().expect("schedule");
    assert!(schedule[0].ends_with("systemd-run"));
    assert!(schedule.contains(&RESTART_FLAG.into()));
    assert!(schedule.contains(&"--restart-service".into()));

    let components: Value = serde_json::from_slice(
        &std::fs::read(cx.state.join(COMPONENTS_RECORD)).expect("components"),
    )
    .expect("json");
    assert_eq!(components["acpUpdater"], "pending");
    assert_eq!(components["daemonReload"], true);
    assert_eq!(components["cursorAgent"], json!({"status": "separate_row"}));
    let keys: HashSet<&str> = components
        .as_object()
        .expect("obj")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, COMPONENT_KEYS.into_iter().collect());
}

#[cfg(unix)]
#[tokio::test]
async fn unix_proc_pending_restart_probe_timeout_retry_and_clear_on_matching_server() {
    let root = tempfile::tempdir().expect("root");
    let sys = Arc::new(
        MockSystem::new()
            .on_fetch(|_| {
                Ok(serde_json::to_vec(&json!([{"tag_name": format!("v{NEW}")}])).expect("json"))
            })
            .on_run(|spec| {
                if spec.argv.iter().any(|w| w == "--version") {
                    return Err(UpdateFailure::new("timeout"));
                }
                Ok(CommandOutput::default())
            }),
    );
    let cx = context_with_arch(root.path(), Platform::Ubuntu, "x86_64", sys);
    let runtime = create_runtime(&cx.host.home, OLD);
    let install = Installed::new(
        "t3-code",
        Platform::Ubuntu,
        runtime,
        Some(OLD.into()),
        "native",
    );
    let proc = create_fake_proc(root.path(), &[]);
    let row = update_t3_with(
        &cx,
        &install,
        &proc,
        |_| async { false },
        |_| async { Err(Fault::generic()) },
        |_| async { false },
    )
    .await
    .to_value();
    assert_eq!(row["status"], "failed");
    assert_eq!(row["messageCode"], "version_unknown");
    assert_eq!(row["updateAttempted"], true);
    assert!(cx.state.join(PENDING_MARKER).exists());

    let new_bin = create_runtime(&cx.host.home, NEW);
    let proc_new = create_fake_proc(
        root.path(),
        &[(
            "4242",
            Some(&new_bin),
            &[&new_bin.to_string_lossy(), "serve"],
            &[],
        )],
    );
    let sys2 = Arc::new(
        MockSystem::new()
            .on_fetch(|_| {
                Ok(serde_json::to_vec(&json!([{"tag_name": format!("v{NEW}")}])).expect("json"))
            })
            .on_run(|spec| {
                if spec.argv.iter().any(|w| w == "--property=MainPID") {
                    return Ok(CommandOutput {
                        stdout: "4242\n".into(),
                    });
                }
                Ok(CommandOutput::default())
            }),
    );
    let cx2 = context_with_arch(root.path(), Platform::Ubuntu, "x86_64", sys2);
    let current = Installed::new(
        "t3-code",
        Platform::Ubuntu,
        new_bin,
        Some(NEW.into()),
        "native",
    );
    let row2 = update_t3_with(
        &cx2,
        &current,
        &proc_new,
        |_| async { false },
        |_| async { Err(Fault::generic()) },
        |_| async { false },
    )
    .await
    .to_value();
    assert_eq!(row2["status"], "current");
    assert!(!cx2.state.join(PENDING_MARKER).exists());
}

#[cfg(unix)]
#[tokio::test]
async fn unix_proc_running_runtime_version_reads_launcher_serve_child_only() {
    let root = tempfile::tempdir().expect("root");
    let sys = Arc::new(MockSystem::new().on_run(|_| {
        Ok(CommandOutput {
            stdout: "4242\n".into(),
        })
    }));
    let cx = context_with_arch(root.path(), Platform::Ubuntu, "x86_64", sys);
    let old = create_runtime(&cx.host.home, OLD);
    let new = create_runtime(&cx.host.home, NEW);
    let outside = root.path().join("other").join(NEW).join("t3");
    std::fs::create_dir_all(outside.parent().expect("p")).expect("p");
    std::fs::write(&outside, b"").expect("out");
    let old_s = old.to_string_lossy().into_owned();
    let new_s = new.to_string_lossy().into_owned();
    let out_s = outside.to_string_lossy().into_owned();

    let cases: &[(&[ProcEntry<'_>], Option<&str>)] = &[
        (
            &[
                (
                    "4242",
                    Some(&old),
                    &[&old_s, "__service-launcher"],
                    &["4343"],
                ),
                ("4343", Some(&new), &[&new_s, "serve"], &[]),
            ],
            Some(NEW),
        ),
        (
            &[
                (
                    "4242",
                    Some(&old),
                    &[&old_s, "__service-launcher"],
                    &["4343"],
                ),
                ("4343", Some(&new), &[&new_s, "doctor"], &[]),
            ],
            None,
        ),
        (
            &[
                (
                    "4242",
                    Some(&old),
                    &[&old_s, "__service-launcher"],
                    &["4343"],
                ),
                ("4343", Some(&outside), &[&out_s, "serve"], &[]),
            ],
            None,
        ),
        (
            &[("4242", Some(&old), &[&old_s, "__service-launcher"], &[])],
            None,
        ),
        (&[("4242", Some(&new), &[&new_s, "serve"], &[])], Some(NEW)),
    ];
    for (entries, expected) in cases {
        let proc = create_fake_proc(root.path(), entries);
        assert_eq!(
            running_runtime_version_at(&cx, &proc).await.as_deref(),
            *expected
        );
    }
}

#[cfg(unix)]
#[test]
fn unix_proc_prune_runtimes_keeps_active_rollback_running_cmdline_symlinks_and_caps_at_20() {
    let root = tempfile::tempdir().expect("root");
    let home = root.path().join("home");
    let versions = runtime_layout(&home, &[2600, 2735, 2752, 2774, 2833, 2849], 2849);
    let v2735 = versions.join(named(2735)).join("node_modules/x.js");
    let v2752 = versions.join(named(2752)).join("resource-monitor");
    let v2774 = versions.join(named(2774));
    let v2735_s = v2735.to_string_lossy().into_owned();
    let v2752_s = v2752.to_string_lossy().into_owned();
    let v2774_s = v2774.to_string_lossy().into_owned();
    let node = Path::new("/usr/bin/node");
    let proc = create_fake_proc(
        root.path(),
        &[
            ("4242", Some(node), &["/usr/bin/node", &v2735_s], &[]),
            ("4243", None, &["/usr/bin/node", &v2752_s], &[]),
            (
                "4244",
                Some(node),
                &["/usr/bin/node", "--runtime-dir", &v2774_s],
                &[],
            ),
        ],
    );
    let real_versions = crate::apps::real(&versions);
    let running = running_runtime_versions(&real_versions, &proc).expect("running");
    assert_eq!(
        running,
        HashSet::from([named(2735), named(2752), named(2774)])
    );
    assert_eq!(prune_runtimes(&home, &proc), vec![named(2600)]);
    assert_eq!(
        running_runtime_versions(&real_versions, &root.path().join("no-proc")),
        None
    );

    let outside = root.path().join("outside");
    std::fs::create_dir_all(&outside).expect("outside");
    std::fs::write(outside.join("keep.txt"), "keep").expect("keep");
    std::os::unix::fs::symlink(&outside, versions.join(named(2500))).expect("symlink");
    let empty_proc = create_fake_proc(root.path(), &[]);
    let _ = prune_runtimes(&home, &empty_proc);
    assert!(
        versions
            .join(named(2500))
            .symlink_metadata()
            .expect("meta")
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        std::fs::read_to_string(outside.join("keep.txt")).expect("keep"),
        "keep"
    );

    let root2 = tempfile::tempdir().expect("root2");
    let home2 = root2.path().join("home");
    let mut nums: Vec<u32> = (1000..1025).collect();
    nums.push(2849);
    let versions2 = runtime_layout(&home2, &nums, 2849);
    let proc2 = create_fake_proc(root2.path(), &[]);
    let deleted = prune_runtimes(&home2, &proc2);
    assert_eq!(deleted, (1000..1020).map(named).collect::<Vec<_>>());
    assert_eq!(std::fs::read_dir(&versions2).expect("dir").count(), 6);
}

#[test]
fn job_finished_and_agent_job_finished_fail_closed() {
    let root = tempfile::tempdir().expect("root");
    assert!(job_finished(root.path(), false));
    assert!(!job_finished(root.path(), true));

    let path = root.path().join("dashboard-job.json");
    let write = |val: Value| common::write_private_json(&path, &val).expect("write");

    write(
        json!({"job": {"state": "running", "hosts": {"ubuntu": {"state": "done"}, "windows": {"state": "running"}}}}),
    );
    assert!(job_finished(root.path(), true));
    assert!(!job_finished(root.path(), false));

    write(
        json!({"job": {"state": "completed", "hosts": {"ubuntu": {"state": "done"}, "nas1": {"state": "running"}}}}),
    );
    assert!(!job_finished(root.path(), false));
    assert!(job_finished(root.path(), true));

    write(
        json!({"job": {"state": "completed", "hosts": {"ubuntu": {"state": "done"}, "nas1": {"state": "done"}}}}),
    );
    assert!(job_finished(root.path(), false));

    write(json!({"job": {"state": "running", "hosts": {"ubuntu": {"state": "running"}}}}));
    assert!(!job_finished(root.path(), true));

    write(json!({"job": {"state": "completed"}}));
    assert!(job_finished(root.path(), true));
    assert!(job_finished(root.path(), false));

    for bad in [
        json!({}),
        json!([]),
        json!("done"),
        json!({"ubuntu": "done"}),
    ] {
        write(json!({"job": {"state": "completed", "hosts": bad}}));
        assert!(!job_finished(root.path(), true));
        assert!(!job_finished(root.path(), false));
    }

    let job_id = "0123456789abcdef0123456789abcdef";
    let other = "ffffffffffffffffffffffffffffffff";
    let journal = |apps: Option<Vec<&str>>, finished: &[&str], running: &[&str], platform: &str| {
        let results: Map<String, Value> = finished
            .iter()
            .map(|app| ((*app).to_owned(), json!({"status": "current"})))
            .collect();
        let mut value =
            json!({"job": job_id, "platform": platform, "running": running, "results": results});
        if let Some(apps) = apps {
            value["apps"] = json!(apps);
        }
        common::write_private_json(&root.path().join("agent-journal.json"), &value)
            .expect("journal");
    };
    let catalog: Vec<&str> = aac_providers::app_inventory().collect();
    let dashboard: Vec<&str> = catalog
        .iter()
        .copied()
        .filter(|app| *app != "cursor-cli")
        .collect();
    let release_76: Vec<&str> = catalog
        .iter()
        .copied()
        .filter(|app| *app != "grok-build" && *app != "mistral-vibe")
        .chain([aac_providers::RETIRED_APP_UPDATE])
        .collect();
    assert_eq!(
        (catalog.len(), dashboard.len(), release_76.len()),
        (13, 12, 12)
    );
    let release_79: Vec<&str> = dashboard
        .iter()
        .copied()
        .filter(|app| *app != "mistral-vibe")
        .chain([aac_providers::RETIRED_APP_UPDATE])
        .collect();
    journal(Some(release_79.clone()), &release_79, &[], "ubuntu");
    assert!(
        finished_agent_job(root.path(), job_id).is_some(),
        "release 79 restart checkpoint"
    );

    journal(Some(dashboard.clone()), &dashboard, &[], "ubuntu");
    assert!(
        finished_agent_job(root.path(), job_id).is_some(),
        "the current dashboard's twelve apps"
    );
    assert!(finished_agent_job(root.path(), other).is_none());

    journal(Some(catalog.clone()), &catalog, &[], "ubuntu");
    assert!(
        finished_agent_job(root.path(), job_id).is_some(),
        "the whole catalog"
    );

    journal(None, &release_76, &[], "ubuntu");
    assert!(
        finished_agent_job(root.path(), job_id).is_some(),
        "a release 76 journal at its own twelve"
    );
    journal(None, &catalog, &[], "ubuntu");
    assert!(
        finished_agent_job(root.path(), job_id).is_none(),
        "a release 76 journal never holds Grok Build or Mistral Vibe"
    );

    let mut short = dashboard.clone();
    short.retain(|app| *app != "zcode");
    for (apps, finished, running, platform, why) in [
        (
            Some(dashboard.clone()),
            short.clone(),
            vec![],
            "ubuntu",
            "one row missing",
        ),
        (
            None,
            short.clone(),
            vec![],
            "ubuntu",
            "a release 76 journal missing a row",
        ),
        (
            Some(dashboard.clone()),
            short.clone(),
            vec!["zcode"],
            "ubuntu",
            "still running",
        ),
        (
            Some(dashboard.clone()),
            dashboard.clone(),
            vec![],
            "mac",
            "another platform",
        ),
        (
            Some(short.clone()),
            dashboard.clone(),
            vec![],
            "ubuntu",
            "a row outside the list",
        ),
        (
            Some(vec!["zcode", "zcode"]),
            vec!["zcode"],
            vec![],
            "ubuntu",
            "a repeated app",
        ),
        (
            Some(vec!["zcode", "not-an-app"]),
            vec!["zcode", "not-an-app"],
            vec![],
            "ubuntu",
            "an unknown app",
        ),
    ] {
        journal(apps, &finished, &running, platform);
        assert!(finished_agent_job(root.path(), job_id).is_none(), "{why}");
    }
}

#[test]
fn an_empty_recorded_app_list_never_completes_an_agent_job() {
    let job = "0123456789abcdef0123456789abcdef";
    let raw = json!({"job":job, "platform":"ubuntu", "running":[], "results":{}, "apps":[]});
    assert!(
        crate::apps::update::finished_ubuntu_job(&serde_json::to_vec(&raw).expect("journal JSON"),)
            .is_none()
    );
}

#[test]
fn a_different_journal_predating_the_pending_marker_cannot_restart_t3() {
    use std::time::SystemTime;

    let root = tempfile::tempdir().expect("root");
    let journal = root.path().join("agent-journal.json");
    let marker = root.path().join(PENDING_MARKER);
    let original = "0123456789abcdef0123456789abcdef";
    let other = "abcdef0123456789abcdef0123456789";
    common::write_private_json(&marker, &json!({"version": NEW})).expect("marker");
    common::write_private_json(
        &journal,
        &json!({
            "job":other, "platform":"ubuntu", "running":[],
            "results":{"zcode":{"status":"current"}}, "apps":["zcode"],
        }),
    )
    .expect("journal");
    std::fs::File::options()
        .write(true)
        .open(&journal)
        .expect("open journal")
        .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000))
        .expect("mark journal older");
    assert!(finished_agent_job(root.path(), original).is_none());
}

#[cfg(unix)]
#[test]
fn unix_proc_restart_lock_owner_alive_and_claim_recover_dead_markers() {
    let root = tempfile::tempdir().expect("root");
    let path = root.path().join("t3-restart.lock");
    common::write_private_json(&path, &json!({"pid": true})).expect("bool pid");
    assert!(restart_lock_owner_alive(&path, &shared::process_identity));

    let my_pid = std::process::id();
    common::write_private_json(&path, &json!({"pid": my_pid, "identity": "unmatchable"}))
        .expect("mismatch");
    assert!(restart_lock_owner_alive(&path, &|_| None));
    assert!(!restart_lock_owner_alive(&path, &|_| Some(
        "other:1".into()
    )));

    common::write_private_json(&path, &json!({"pid": 999_999_999})).expect("dead");
    let claimed = claim_restart_lock(&path, &|p| restart_lock_owner_alive(p, &|_| None));
    assert!(claimed.is_some());
    drop(claimed);
    common::write_private_json(&path, &json!({"pid": my_pid})).expect("live");
    assert!(claim_restart_lock(&path, &|p| restart_lock_owner_alive(p, &|_| None)).is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn unix_proc_the_restart_helper_restarts_t3_after_the_dashboards_twelve_app_agent_job() {
    dashboard_restart(None).await;
}

#[cfg(unix)]
#[tokio::test]
async fn unix_proc_the_restart_helper_waits_for_a_quick_retry_then_restarts_once() {
    for finishes_at in [10, 14] {
        dashboard_restart(Some(finishes_at)).await;
    }
}

#[cfg(unix)]
async fn dashboard_restart(retry_finishes_at: Option<usize>) {
    let root = tempfile::tempdir().expect("root");
    let state = root.path().join("state");
    std::fs::create_dir_all(&state).expect("state");
    let new_bin = create_runtime(&root.path().join("home"), NEW);
    let proc = create_fake_proc(
        root.path(),
        &[(
            "4242",
            Some(&new_bin),
            &[&new_bin.to_string_lossy(), "serve"],
            &[],
        )],
    );
    common::write_private_json(&state.join(PENDING_MARKER), &json!({"version": NEW}))
        .expect("marker");
    let job = "0123456789abcdef0123456789abcdef";
    let apps: Vec<&str> = aac_providers::app_inventory()
        .filter(|app| *app != "cursor-cli")
        .collect();
    let results: Map<String, Value> = apps
        .iter()
        .map(|app| ((*app).to_owned(), json!({"status": "current"})))
        .collect();
    let journal_path = state.join("agent-journal.json");
    common::write_private_json(
        &journal_path,
        &json!({"job": job, "platform": "ubuntu", "running": [], "results": results, "apps": apps}),
    )
    .expect("journal");
    let now = Arc::new(AtomicUsize::new(0));
    let restart_times = Arc::new(Mutex::new(Vec::new()));
    let observed_now = Arc::clone(&now);
    let observed_restarts = Arc::clone(&restart_times);
    let sys = Arc::new(MockSystem::new().on_run(move |spec| {
        if spec.argv.get(2).is_some_and(|word| word == "restart") {
            observed_restarts
                .lock()
                .expect("restart times")
                .push(observed_now.load(Ordering::SeqCst));
        }
        if spec.argv.iter().any(|w| w == "--property=MainPID") {
            return Ok(CommandOutput {
                stdout: "4242\n".into(),
            });
        }
        Ok(CommandOutput::default())
    }));
    let cx = context_with_arch(root.path(), Platform::Ubuntu, "x86_64", sys);
    let retry = "abcdef0123456789abcdef0123456789";
    let outcome = tokio::time::timeout(
        Duration::from_secs(10),
        deferred_restart_core(
            &cx,
            12345,
            &state,
            false,
            Some(job),
            &proc,
            |_| Some(false),
            |_, _| async { Ok(()) },
            || now.load(Ordering::SeqCst) as u64,
            |delay| {
                let at = now.fetch_add(delay.as_secs() as usize, Ordering::SeqCst)
                    + delay.as_secs() as usize;
                assert!(
                    at <= 120,
                    "restart did not finish within 120 simulated seconds"
                );
                if let Some(finish_at) = retry_finishes_at {
                    let journal = match at {
                        10 if finish_at > 10 => Some(json!({
                            "job": retry, "platform":"ubuntu", "running":["zcode"],
                            "results":{}, "apps":["zcode"],
                        })),
                        at if at == finish_at => Some(json!({
                            "job": retry, "platform":"ubuntu", "running":[],
                            "results":{"zcode":{"status":"current"}}, "apps":["zcode"],
                        })),
                        _ => None,
                    };
                    if let Some(journal) = journal {
                        common::write_private_json(&journal_path, &journal).expect("retry journal");
                    }
                }
                tokio::time::sleep(Duration::from_millis(1))
            },
        ),
    )
    .await
    .expect("helper failed to finish within ten seconds");
    assert!(outcome.is_ok(), "the helper gave up");
    assert!(!state.join(PENDING_MARKER).exists());
    let times = restart_times.lock().expect("restart times");
    assert_eq!(times.len(), 1, "T3 Code restarts once");
    assert!(
        times[0] >= retry_finishes_at.unwrap_or(0) + 30,
        "T3 Code restarted at {} before the journal was quiet for 30 seconds",
        times[0]
    );
}

#[cfg(unix)]
#[tokio::test]
async fn unix_proc_deferred_restart_waits_for_grace_reloads_restarts_and_handles_failures() {
    let root = tempfile::tempdir().expect("root");
    let state = root.path().join("state");
    std::fs::create_dir_all(&state).expect("state");
    let new_bin = create_runtime(&root.path().join("home"), NEW);
    let proc = create_fake_proc(
        root.path(),
        &[(
            "4242",
            Some(&new_bin),
            &[&new_bin.to_string_lossy(), "serve"],
            &[],
        )],
    );
    common::write_private_json(&state.join(PENDING_MARKER), &json!({"version": NEW}))
        .expect("marker");
    common::write_private_json(
        &state.join("dashboard-job.json"),
        &json!({"job": {"state": "running", "hosts": {"ubuntu": {"state": "done"}, "windows": {"state": "running"}}}}),
    )
    .expect("job");
    std::fs::write(state.join("dashboard-update.lock"), r#"{"pid":1}"#).expect("dash lock");

    let sys = Arc::new(MockSystem::new().on_run(|spec| {
        if spec.argv.iter().any(|w| w == "--property=NeedDaemonReload") {
            return Ok(CommandOutput {
                stdout: "yes\n".into(),
            });
        }
        if spec.argv.iter().any(|w| w == "--property=MainPID") {
            return Ok(CommandOutput {
                stdout: "4242\n".into(),
            });
        }
        Ok(CommandOutput::default())
    }));
    let cx = context_with_arch(root.path(), Platform::Ubuntu, "x86_64", sys.clone());
    let now = Arc::new(AtomicUsize::new(0));
    let health_waits = Arc::new(Mutex::new(Vec::new()));
    let now_r = Arc::clone(&now);
    let now_s = Arc::clone(&now);
    let hw_ref = Arc::clone(&health_waits);

    deferred_restart_core(
        &cx,
        12345,
        &state,
        true,
        None,
        &proc,
        |_| Some(false),
        move |secs, svc| {
            hw_ref.lock().expect("hw").push((secs, svc.to_owned()));
            async { Ok(()) }
        },
        move || now_r.load(Ordering::SeqCst) as u64,
        move |d| {
            now_s.fetch_add(d.as_secs() as usize, Ordering::SeqCst);
            async {}
        },
    )
    .await
    .expect("deferred restart");

    assert!(now.load(Ordering::SeqCst) >= 30);
    assert_eq!(
        health_waits.lock().expect("hw").as_slice(),
        &[(UBUNTU_READY_SECONDS, SERVICE.to_owned())]
    );
    assert!(!state.join(PENDING_MARKER).exists());
    assert!(!state.join("t3-restart.lock").exists());
    assert!(
        state.join("dashboard-update.lock").exists(),
        "dashboard lock untouched"
    );
    let subcommands: Vec<String> = sys
        .runs()
        .iter()
        .filter_map(|a| a.get(2).cloned())
        .collect();
    assert_eq!(subcommands, ["show", "daemon-reload", "restart", "show"]);

    std::fs::write(state.join(PENDING_MARKER), "not json").expect("bad");
    let sys_bad = Arc::new(MockSystem::new());
    let cx_bad = context_with_arch(root.path(), Platform::Ubuntu, "x86_64", sys_bad.clone());
    let clock = Arc::new(AtomicUsize::new(0));
    let cr = Arc::clone(&clock);
    let cs = Arc::clone(&clock);
    let err = deferred_restart_core(
        &cx_bad,
        12345,
        &state,
        true,
        None,
        &proc,
        |_| Some(false),
        |_, _| async { Ok(()) },
        move || cr.load(Ordering::SeqCst) as u64,
        move |d| {
            cs.fetch_add(d.as_secs() as usize, Ordering::SeqCst);
            async {}
        },
    )
    .await
    .expect_err("unreadable marker");
    assert_eq!(err.code, "restart_failed");
    assert!(sys_bad.runs().is_empty());

    common::write_private_json(&state.join(PENDING_MARKER), &json!({"version": NEW})).expect("m");
    let sys_perm = Arc::new(MockSystem::new());
    let cx_perm = context_with_arch(root.path(), Platform::Ubuntu, "x86_64", sys_perm.clone());
    let clock2 = Arc::new(AtomicUsize::new(0));
    let c2r = Arc::clone(&clock2);
    let c2s = Arc::clone(&clock2);
    let err2 = deferred_restart_core(
        &cx_perm,
        12345,
        &state,
        true,
        None,
        &proc,
        |_| Some(true),
        |_, _| async { Ok(()) },
        move || c2r.load(Ordering::SeqCst) as u64,
        move |_| {
            c2s.fetch_add(1200, Ordering::SeqCst);
            async {}
        },
    )
    .await
    .expect_err("parent alive");
    assert_eq!(err2.code, "restart_failed");
    assert!(sys_perm.runs().is_empty());
}

#[test]
fn worker_arguments_validates_fields() {
    let args = |words: &[&str]| words.iter().map(OsString::from).collect::<Vec<_>>();
    let state = if cfg!(windows) {
        r"C:\tmp\aac-state"
    } else {
        "/tmp/aac-state"
    };
    let short = if cfg!(windows) { r"C:\tmp" } else { "/tmp" };
    let ok = WorkerArguments::parse(&args(&[
        "--restart-service",
        "4242",
        "--state-dir",
        state,
        "--dashboard-job",
    ]))
    .expect("valid");
    assert_eq!(ok.parent, 4242);
    assert!(ok.dashboard);
    assert!(
        WorkerArguments::parse(&args(&["--restart-service", "1", "--state-dir", short])).is_none()
    );
    assert!(
        WorkerArguments::parse(&args(&[
            "--restart-service",
            "42",
            "--state-dir",
            "relative"
        ]))
        .is_none()
    );
    assert!(
        WorkerArguments::parse(&args(&[
            "--restart-service",
            "42",
            "--state-dir",
            short,
            "--agent-job",
            "not-hex"
        ]))
        .is_none()
    );
}

#[tokio::test]
async fn service_health_waits_11_min_migration_and_fails_fast_on_bad_unit_state() {
    let root = tempfile::tempdir().expect("root");
    let sys = Arc::new(MockSystem::new().on_run(|_| {
        Ok(CommandOutput {
            stdout: "ActiveState=active\nNRestarts=0\n".into(),
        })
    }));
    let cx = context_with_arch(root.path(), Platform::Ubuntu, "x86_64", sys);
    let now_ms = Arc::new(AtomicUsize::new(0));
    let nr = Arc::clone(&now_ms);
    let np = Arc::clone(&now_ms);
    let ns = Arc::clone(&now_ms);
    health_check_core(
        &cx,
        UBUNTU_READY_SECONDS,
        Some(SERVICE),
        false,
        || async { true },
        move |_| {
            let ready = np.load(Ordering::SeqCst) >= 11 * 60 * 1000;
            async move { ready }
        },
        move || nr.load(Ordering::SeqCst) as u64,
        move |d| {
            ns.fetch_add(d.as_millis() as usize, Ordering::SeqCst);
            async {}
        },
    )
    .await
    .expect("11 min migration ok");
    assert!(now_ms.load(Ordering::SeqCst) >= 11 * 60 * 1000);

    for (state, restarts) in [("failed", "0"), ("inactive", "0"), ("active", "1")] {
        let count = Arc::new(AtomicUsize::new(0));
        let count_ref = Arc::clone(&count);
        let sys = Arc::new(MockSystem::new().on_run(move |_| {
            let n = count_ref.fetch_add(1, Ordering::SeqCst);
            Ok(CommandOutput {
                stdout: if n == 0 {
                    "ActiveState=active\nNRestarts=0\n".into()
                } else {
                    format!("ActiveState={state}\nNRestarts={restarts}\n")
                },
            })
        }));
        let cx = context_with_arch(root.path(), Platform::Ubuntu, "x86_64", sys);
        let clock = Arc::new(AtomicUsize::new(0));
        let cr = Arc::clone(&clock);
        let cs = Arc::clone(&clock);
        let err = health_check_core(
            &cx,
            UBUNTU_READY_SECONDS,
            Some(SERVICE),
            false,
            || async { true },
            |_| async { false },
            move || cr.load(Ordering::SeqCst) as u64,
            move |d| {
                cs.fetch_add(d.as_millis() as usize, Ordering::SeqCst);
                async {}
            },
        )
        .await
        .expect_err("bad state");
        assert_eq!(err.code, "restart_failed");
        assert!(clock.load(Ordering::SeqCst) < 60_000);
    }

    let cx = context_with_arch(
        root.path(),
        Platform::Windows,
        "x86_64",
        Arc::new(MockSystem::new()),
    );
    let clock = Arc::new(AtomicUsize::new(0));
    let cr = Arc::clone(&clock);
    let cs = Arc::clone(&clock);
    let err = health_check_core(
        &cx,
        600,
        None,
        true,
        || async { false },
        |_| async { false },
        move || cr.load(Ordering::SeqCst) as u64,
        move |d| {
            cs.fetch_add(d.as_millis() as usize, Ordering::SeqCst);
            async {}
        },
    )
    .await
    .expect_err("crashed desktop");
    assert_eq!(err.code, "restart_failed");
    assert!(clock.load(Ordering::SeqCst) < 20_000);
}

#[tokio::test]
async fn mac_bundle_swap_succeeds_and_cleans_backup_and_staging() {
    let root = tempfile::tempdir().expect("root");
    let staged_src = root.path().join("staged_src");
    write_plist(&staged_src.join(MAC_NAME), MAC_ID, NEW);
    let zip_path = root.path().join("pkg.zip");
    write_zip(
        &zip_path,
        &[("T3 Code (Nightly).app/Contents/fixture", b"fixture")],
    );
    let zip_bytes = std::fs::read(&zip_path).expect("zip");
    let zip_sha =
        base64::engine::general_purpose::STANDARD.encode(sha2::Sha512::digest(&zip_bytes));

    let staged_ref = staged_src.clone();
    let sys = Arc::new(
        MockSystem::new()
            .on_download(move |url, dest, _| {
                if url.ends_with("nightly-mac.yml") {
                    std::fs::write(
                        dest,
                        format!(
                            "version: {NEW}\nfiles:\n  - url: T3-Code-{NEW}-arm64.zip\n    sha512: {zip_sha}\n"
                        ),
                    )
                    .expect("yml");
                } else {
                    std::fs::write(dest, &zip_bytes).expect("zip");
                }
                Ok(Downloaded {
                    bytes: 1,
                    url: url.into(),
                })
            })
            .on_run(move |spec| {
                let words: Vec<String> = spec
                    .argv
                    .iter()
                    .map(|a| a.to_string_lossy().into_owned())
                    .collect();
                if words[0].ends_with("ditto") && words.contains(&"-x".into()) {
                    copy_tree(&staged_ref, Path::new(words.last().expect("dest"))).expect("extract");
                } else if words[0].ends_with("ditto") {
                    copy_tree(Path::new(&words[1]), Path::new(&words[2])).expect("stage");
                }
                Ok(CommandOutput::default())
            }),
    );
    let cx = context_with_arch(root.path(), Platform::Mac, "aarch64", sys);
    let installed = cx.host.system(processes::T3_MAC_BUNDLE);
    write_plist(&installed, MAC_ID, OLD);
    let mut install = Installed::new(
        "t3-code",
        Platform::Mac,
        installed.clone(),
        Some(OLD.into()),
        "official-download",
    );
    install.package_root = Some(installed.clone());

    let work = tempfile::tempdir().expect("work");
    let (restarted, forced) = update_mac(&cx, &install, NEW, work.path(), |_| async { true })
        .await
        .expect("mac swap succeeded");
    assert_eq!((restarted, forced), (0, 0));
    assert_eq!(
        mac_bundle_version(&cx, &installed).await.as_deref(),
        Some(NEW)
    );
    let leftovers: Vec<_> = std::fs::read_dir(installed.parent().expect("apps"))
        .expect("apps")
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(".aac-t3-"))
        .collect();
    assert!(leftovers.is_empty());
}

#[tokio::test]
async fn mac_swap_rolls_back_immediately_when_open_fails_and_cleans_stage() {
    let root = tempfile::tempdir().expect("root");
    let staged_src = root.path().join("staged_src");
    write_plist(&staged_src.join(MAC_NAME), MAC_ID, NEW);
    let staged_ref = staged_src.clone();
    let zip_path = root.path().join("pkg.zip");
    write_zip(
        &zip_path,
        &[("T3 Code (Nightly).app/Contents/fixture", b"ok")],
    );
    let zip_bytes = std::fs::read(&zip_path).expect("zip");
    let zip_sha =
        base64::engine::general_purpose::STANDARD.encode(sha2::Sha512::digest(&zip_bytes));

    let sys = Arc::new(
        MockSystem::new()
            .on_download(move |url, dest, _| {
                if url.ends_with("nightly-mac.yml") {
                    std::fs::write(
                        dest,
                        format!(
                            "version: {NEW}\nfiles:\n  - url: T3-Code-{NEW}-arm64.zip\n    sha512: {zip_sha}\n"
                        ),
                    )
                    .expect("yml");
                } else {
                    std::fs::write(dest, &zip_bytes).expect("zip");
                }
                Ok(Downloaded {
                    bytes: 1,
                    url: url.into(),
                })
            })
            .on_run(move |spec| {
                let words: Vec<String> = spec
                    .argv
                    .iter()
                    .map(|a| a.to_string_lossy().into_owned())
                    .collect();
                if words[0].ends_with("ditto") && words.contains(&"-x".into()) {
                    copy_tree(&staged_ref, Path::new(words.last().expect("dest"))).expect("extract");
                } else if words[0].ends_with("ditto") {
                    copy_tree(Path::new(&words[1]), Path::new(&words[2])).expect("stage");
                } else if words[0].ends_with("open") {
                    return Err(UpdateFailure::new("restart_failed"));
                }
                Ok(CommandOutput::default())
            }),
    );
    let cx = context_with_arch(root.path(), Platform::Mac, "aarch64", sys);
    let installed = cx.host.system(processes::T3_MAC_BUNDLE);
    write_plist(&installed, MAC_ID, OLD);
    let mut install = Installed::new(
        "t3-code",
        Platform::Mac,
        installed.clone(),
        Some(OLD.into()),
        "official-download",
    );
    install.package_root = Some(installed.clone());
    let work = tempfile::tempdir().expect("work");
    let err = update_mac(&cx, &install, NEW, work.path(), |_| async { true })
        .await
        .expect_err("open failed");
    assert_eq!(err.0.code, "restart_failed");
    assert_eq!(
        mac_bundle_version(&cx, &installed).await.as_deref(),
        Some(OLD)
    );
    let leftovers: Vec<_> = std::fs::read_dir(installed.parent().expect("apps"))
        .expect("apps")
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(".aac-t3-"))
        .collect();
    assert!(leftovers.is_empty());
}

#[tokio::test]
async fn mac_runtime_updates_when_desktop_is_already_current() {
    let root = tempfile::tempdir().expect("root");
    let sys = Arc::new(
        MockSystem::new()
            .on_fetch(|_| {
                Ok(serde_json::to_vec(&json!([{"tag_name": format!("v{NEW}")}])).expect("json"))
            })
            .on_run(|spec| {
                let words: Vec<String> = spec
                    .argv
                    .iter()
                    .map(|a| a.to_string_lossy().into_owned())
                    .collect();
                if words.iter().any(|w| w == "--version") {
                    let version = if words[0].contains(NEW) { NEW } else { OLD };
                    return Ok(CommandOutput {
                        stdout: format!("{version}\n"),
                    });
                }
                Ok(CommandOutput::default())
            }),
    );
    let cx = context_with_arch(root.path(), Platform::Mac, "aarch64", sys.clone());
    let bundle = cx.host.system(processes::T3_MAC_BUNDLE);
    write_plist(&bundle, MAC_ID, NEW);
    let old_rt = create_runtime(&cx.host.home, OLD);
    write_script_launcher(&cx.host.home, &old_rt);
    let install = Installed::new(
        "t3-code",
        Platform::Mac,
        bundle,
        Some(NEW.into()),
        "official-download",
    );
    let proc = root.path().join("proc");
    let row = update_t3_with(
        &cx,
        &install,
        &proc,
        |_| async { false },
        |_| async { Err(Fault::generic()) },
        |_| async { true },
    )
    .await
    .to_value();
    assert_eq!(row["status"], "updated");
    assert_eq!(row["messageCode"], "t3_updated");
    assert_eq!(row["version"], NEW);
    assert_eq!(row["restartTargets"], json!([]));
    assert!(sys.runs().iter().any(|r| r.contains(&"update".into())));
}

#[tokio::test]
async fn windows_signature_failure_and_installer_timeout_restore_old_bundle() {
    let root = tempfile::tempdir().expect("root");
    let pkg_bytes = b"fake-nsis-installer";
    let pkg_sha = base64::engine::general_purpose::STANDARD.encode(sha2::Sha512::digest(pkg_bytes));
    let pkg_sha_sig = pkg_sha.clone();

    let sys_sig = Arc::new(
        MockSystem::new()
            .on_download(move |url, dest, _| {
                if url.ends_with("nightly.yml") {
                    std::fs::write(
                        dest,
                        format!(
                            "version: {NEW}\nfiles:\n  - url: T3-Code-{NEW}-x64.exe\n    sha512: {pkg_sha_sig}\n"
                        ),
                    )
                    .expect("yml");
                } else {
                    std::fs::write(dest, pkg_bytes).expect("exe");
                }
                Ok(Downloaded {
                    bytes: 1,
                    url: url.into(),
                })
            })
            .on_run(|_| Err(UpdateFailure::failed())),
    );
    let cx_sig = context_with_arch(root.path(), Platform::Windows, "x86_64", sys_sig);
    let exe = cx_sig.host.local.join("Programs/t3code").join(WINDOWS_NAME);
    write_asar(&exe, OLD, "t3code");
    let mut install = Installed::new(
        "t3-code",
        Platform::Windows,
        exe.clone(),
        Some(OLD.into()),
        "official-download",
    );
    install.package_root = exe.parent().map(Path::to_path_buf);
    let work = tempfile::tempdir().expect("work");
    let err = update_windows(&cx_sig, &install, NEW, work.path(), |_| async { true })
        .await
        .expect_err("sig failed");
    assert_eq!(err.0.code, "signature_failed");

    let exe_clone = exe.clone();
    let call_num = Arc::new(AtomicUsize::new(0));
    let call_ref = Arc::clone(&call_num);
    let sys_to = Arc::new(
        MockSystem::new()
            .on_download(move |url, dest, _| {
                if url.ends_with("nightly.yml") {
                    std::fs::write(
                        dest,
                        format!(
                            "version: {NEW}\nfiles:\n  - url: T3-Code-{NEW}-x64.exe\n    sha512: {pkg_sha}\n"
                        ),
                    )
                    .expect("yml");
                } else {
                    std::fs::write(dest, pkg_bytes).expect("exe");
                }
                Ok(Downloaded {
                    bytes: 1,
                    url: url.into(),
                })
            })
            .on_run(move |_| {
                let n = call_ref.fetch_add(1, Ordering::SeqCst);
                if n == 0 {
                    Ok(CommandOutput::default())
                } else {
                    write_asar(&exe_clone, NEW, "t3code");
                    Ok(CommandOutput {
                        stdout: "timeout\n".into(),
                    })
                }
            }),
    );
    let cx_to = context_with_arch(root.path(), Platform::Windows, "x86_64", sys_to);
    let work2 = tempfile::tempdir().expect("work2");
    let err2 = update_windows(&cx_to, &install, NEW, work2.path(), |_| async { true })
        .await
        .expect_err("timeout");
    assert_eq!(err2.0.code, "timeout");
    assert_eq!(windows_bundle_version(&exe).as_deref(), Some(OLD));
}

#[test]
fn sha1_matches_rfc6455_and_empty_vectors() {
    let empty_hex: String = rpc::sha1_digest(b"")
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(empty_hex, "da39a3ee5e6b4b0d3255bfef95601890afd80709");

    let accept = base64::engine::general_purpose::STANDARD.encode(rpc::sha1_digest(
        b"dGhlIHNhbXBsZSBub25jZQ==258EAFA5-E914-47DA-95CA-C5AB0DC85B11",
    ));
    assert_eq!(accept, "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
}

#[tokio::test]
async fn discover_covers_unix_layouts_server_version_ipv6_windows_and_fail_closed() {
    let root = tempfile::tempdir().expect("root");
    let cx_empty = context_with_arch(
        root.path(),
        Platform::Ubuntu,
        "x86_64",
        Arc::new(MockSystem::new()),
    );
    let absent = rpc::discover(&cx_empty).await.expect_err("absent");
    assert_eq!(
        (absent.code, absent.cause),
        ("t3_absent", Some(FailureCause::T3Absent))
    );

    let home = root.path().join("home");
    let state = home.join(".t3/userdata/server-runtime.json");
    std::fs::create_dir_all(state.parent().expect("ud")).expect("ud");
    let shim = home.join(".t3").join("bin/t3");
    std::fs::create_dir_all(shim.parent().expect("bin")).expect("bin");
    std::fs::write(&shim, "").expect("shim");
    let rt = create_runtime(&home, "0.1.10-nightly.20261112.4580");

    for origin in [
        "http://example.com:4444",
        "http://user:secret@localhost:4444",
        "https://localhost:4444",
        "http://127.0.0.1:4444/other",
    ] {
        std::fs::write(
            &state,
            json!({"version": 1, "origin": origin, "port": 4444}).to_string(),
        )
        .expect("state");
        let err = rpc::discover_with(&cx_empty, Path::new("/proc"), |p, _| Ok(vec![p.into()]))
            .await
            .expect_err("bad origin");
        assert_eq!(err.code, "t3_unreachable", "origin {origin}");
    }

    std::fs::write(
        &state,
        json!({"version": 1, "origin": "http://[::1]:4444", "port": 4444}).to_string(),
    )
    .expect("state");
    let ep = rpc::discover_with(&cx_empty, Path::new("/proc"), |p, _| Ok(vec![p.into()]))
        .await
        .expect("ipv6");
    assert_eq!(
        ep.origin,
        Origin {
            host: "::1".into(),
            port: 4444
        }
    );
    assert_eq!(ep.cli, vec![shim.as_os_str().to_owned()]);

    std::fs::write(
        &state,
        json!({
            "version": 1,
            "origin": "http://localhost:4444",
            "port": 4444,
            "serverVersion": "0.1.10-nightly.20261112.4580"
        })
        .to_string(),
    )
    .expect("state");
    let shim_str = shim.to_string_lossy().into_owned();
    let sys_ver = Arc::new(MockSystem::new().on_run(move |spec| {
        let exe = spec.argv[0].to_string_lossy();
        Ok(CommandOutput {
            stdout: if exe == shim_str {
                "different\n".into()
            } else {
                "0.1.10-nightly.20261112.4580\n".into()
            },
        })
    }));
    let cx_ver = context_with_arch(root.path(), Platform::Ubuntu, "x86_64", sys_ver);
    let ep_rt = rpc::discover_with(&cx_ver, Path::new("/proc"), |p, _| Ok(vec![p.into()]))
        .await
        .expect("matched runtime");
    assert_eq!(ep_rt.cli, vec![rt.as_os_str().to_owned()]);

    let cx_win = context_with_arch(
        root.path(),
        Platform::Windows,
        "x86_64",
        Arc::new(MockSystem::new()),
    );
    let win_exe = cx_win.host.local.join("Programs/t3code").join(WINDOWS_NAME);
    std::fs::create_dir_all(win_exe.parent().expect("p").join("resources")).expect("res");
    std::fs::write(&win_exe, "").expect("exe");
    let archive = win_exe.parent().expect("p").join("resources/server.asar");
    std::fs::write(&archive, "").expect("asar");
    let ep_win = rpc::discover(&cx_win).await.expect("windows");
    assert_eq!(
        ep_win.cli,
        vec![
            win_exe.into_os_string(),
            archive.join("apps/server/dist/bin.mjs").into_os_string()
        ]
    );
}

#[cfg(unix)]
#[test]
fn linux_desktop_cli_resolves_mounted_appimage_and_fails_closed() {
    let root = tempfile::tempdir().expect("root");
    let shim = root.path().join("t3");
    std::fs::write(
        &shim,
        "#!/bin/sh\n# Written by T3 Code: runs the desktop app's bundled t3 CLI.\napp='/missing/T3.AppImage'\n",
    )
    .expect("shim");
    assert_eq!(
        rpc::linux_desktop_cli(&shim, root.path())
            .expect_err("missing")
            .code,
        "t3_issuer_protection_failed"
    );

    let image = root.path().join("T3.AppImage");
    std::fs::write(&image, b"").expect("img");
    let mount = root.path().join("mounted image");
    std::fs::create_dir_all(mount.join("resources")).expect("res");
    let exe = mount.join("t3code");
    aac_test_support::write_executable(&exe, b"#!/bin/sh\n", 0o755).expect("exe");
    std::fs::write(mount.join("resources/app.asar"), b"asar").expect("asar");
    std::fs::write(
        &shim,
        format!(
            "#!/bin/sh\n# Written by T3 Code: runs the desktop app's bundled t3 CLI.\napp='{}'\n",
            image.to_string_lossy()
        ),
    )
    .expect("shim");
    let proc = root.path().join("proc");
    std::fs::create_dir_all(proc.join("123")).expect("123");
    std::fs::write(
        proc.join("123/environ"),
        format!(
            "APPIMAGE={}\0APPDIR={}\0",
            image.to_string_lossy(),
            mount.to_string_lossy()
        ),
    )
    .expect("env");
    std::os::unix::fs::symlink(&exe, proc.join("123/exe")).expect("exe link");

    let resolved = rpc::linux_desktop_cli(&shim, &proc).expect("resolved");
    let real_mount = std::fs::canonicalize(&mount).expect("canon");
    assert_eq!(
        resolved,
        vec![
            real_mount.join("t3code").into_os_string(),
            real_mount
                .join("resources/app.asar/apps/server/dist/bin.mjs")
                .into_os_string()
        ]
    );
}

#[tokio::test]
async fn wait_ready_checks_absent_previous_server_missing_version_and_live_tcp() {
    let root = tempfile::tempdir().expect("root");
    let cx = context_with_arch(
        root.path(),
        Platform::Ubuntu,
        "x86_64",
        Arc::new(MockSystem::new()),
    );
    let absent = rpc::wait_ready_attempts(&cx, None, Duration::from_secs(5), |_| async {
        panic!("absent must not sleep");
    })
    .await
    .expect_err("absent");
    assert_eq!(
        (absent.code, absent.cause),
        ("t3_absent", Some(FailureCause::T3Absent))
    );

    let home = root.path().join("home");
    std::fs::create_dir_all(home.join(".t3/bin")).expect("bin");
    std::fs::write(home.join(".t3/bin/t3"), "").expect("shim");
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let state = home.join(".t3/userdata/server-runtime.json");
    std::fs::create_dir_all(state.parent().expect("ud")).expect("ud");

    std::fs::write(
        &state,
        json!({"version": 1, "origin": format!("http://127.0.0.1:{port}"), "port": port})
            .to_string(),
    )
    .expect("state");
    let no_ver = rpc::wait_ready_attempts(&cx, Some(NEW), Duration::from_millis(5), |_| async {
        tokio::time::sleep(Duration::from_millis(10)).await;
    })
    .await
    .expect_err("no version");
    assert_eq!(
        (no_ver.code, no_ver.reason),
        ("t3_not_ready", Some("no_server_version"))
    );

    std::fs::write(
        &state,
        json!({"version": 1, "origin": format!("http://127.0.0.1:{port}"), "port": port, "serverVersion": OLD})
            .to_string(),
    )
    .expect("state");
    let prev = rpc::wait_ready_attempts(&cx, Some(NEW), Duration::from_millis(5), |_| async {
        tokio::time::sleep(Duration::from_millis(10)).await;
    })
    .await
    .expect_err("previous");
    assert_eq!(
        (prev.code, prev.reason),
        ("t3_not_ready", Some("previous_server"))
    );

    std::fs::write(
        &state,
        json!({"version": 1, "origin": format!("http://127.0.0.1:{port}"), "port": port, "serverVersion": NEW})
            .to_string(),
    )
    .expect("state");
    let attempts = rpc::wait_ready_attempts(&cx, Some(NEW), Duration::from_secs(5), |_| async {})
        .await
        .expect("ready");
    assert_eq!(attempts, 1);
    drop(listener);
}

#[tokio::test]
async fn bearer_handles_ttl_retries_protection_lost_reply_and_retire() {
    let now = Instant::now();
    assert_eq!(
        rpc::ttl_argument(now + Duration::from_secs(10_000)).expect("cap"),
        "900s"
    );
    assert_eq!(
        rpc::ttl_argument(now + Duration::from_millis(500))
            .expect_err("subsec")
            .code,
        "t3_install_timeout"
    );

    let issue_calls = Arc::new(AtomicUsize::new(0));
    let ic = Arc::clone(&issue_calls);
    let revoked = Arc::new(Mutex::new(Vec::new()));
    let rv = Arc::clone(&revoked);
    let scopes_seen = Arc::new(Mutex::new(Vec::new()));
    let sc = Arc::clone(&scopes_seen);
    let bearer = rpc::Bearer::issue_with(
        &[OsString::from("t3")],
        Path::new("/unused"),
        Instant::now() + Duration::from_secs(120),
        &["environment:maintain"],
        "aac-t3-update-",
        move |_, _, args, _| {
            let n = ic.fetch_add(1, Ordering::SeqCst);
            let mut s = Vec::new();
            for pair in args.windows(2) {
                if pair[0] == "--scope" {
                    s.push(pair[1].to_owned());
                }
            }
            *sc.lock().expect("sc") = s;
            async move {
                if n == 0 {
                    Err(UpdateFailure::new("t3_cli_not_started"))
                } else {
                    Ok(json!({"sessionId": "sess-1", "token": TOKEN}).to_string())
                }
            }
        },
        move |_, _, id, _| {
            let id = id.to_owned();
            let rv = Arc::clone(&rv);
            async move {
                rv.lock().expect("rv").push(id);
                true
            }
        },
        |_| async {},
    )
    .await
    .expect("issued");
    assert_eq!(issue_calls.load(Ordering::SeqCst), 2);
    assert_eq!(
        scopes_seen.lock().expect("sc").as_slice(),
        &["environment:maintain"]
    );
    assert_eq!(bearer.token, TOKEN);
    let rv2 = Arc::clone(&revoked);
    bearer
        .retire_with(
            move |_, _, id, _| {
                let id = id.to_owned();
                let rv2 = Arc::clone(&rv2);
                async move {
                    rv2.lock().expect("rv2").push(id);
                    true
                }
            },
            |_| async {},
        )
        .await
        .expect("retired");
    assert_eq!(revoked.lock().expect("rv").as_slice(), &["sess-1"]);

    let prot_calls = Arc::new(AtomicUsize::new(0));
    let pc = Arc::clone(&prot_calls);
    let err = rpc::Bearer::issue_with(
        &[OsString::from("t3")],
        Path::new("/unused"),
        Instant::now() + Duration::from_secs(120),
        &["providers:manage"],
        "aac-acp-",
        move |_, _, _, _| {
            pc.fetch_add(1, Ordering::SeqCst);
            async { Err(UpdateFailure::new("t3_issuer_protection_failed")) }
        },
        |_, _, _, _| async { true },
        |_| async {},
    )
    .await
    .err()
    .expect("protection failed");
    assert_eq!(err.code, "t3_issuer_protection_failed");
    assert_eq!(prot_calls.load(Ordering::SeqCst), 1);

    let captured_label = Arc::new(Mutex::new(String::new()));
    let cl = Arc::clone(&captured_label);
    let lost_revoked = Arc::new(Mutex::new(Vec::new()));
    let lr = Arc::clone(&lost_revoked);
    let err_lost = rpc::Bearer::issue_with(
        &[OsString::from("t3")],
        Path::new("/unused"),
        Instant::now() + Duration::from_secs(120),
        &["providers:manage"],
        "aac-acp-",
        move |_, _, args, _| {
            let cl = Arc::clone(&cl);
            let is_issue = args.first() == Some(&"issue");
            if is_issue {
                for pair in args.windows(2) {
                    if pair[0] == "--label" {
                        *cl.lock().expect("cl") = pair[1].to_owned();
                    }
                }
            }
            async move {
                if is_issue {
                    Ok(String::new())
                } else {
                    let lbl = cl.lock().expect("cl").clone();
                    Ok(json!([{"sessionId": "found-1", "client": {"label": lbl}}]).to_string())
                }
            }
        },
        move |_, _, id, _| {
            let id = id.to_owned();
            let lr = Arc::clone(&lr);
            async move {
                lr.lock().expect("lr").push(id);
                true
            }
        },
        |_| async {},
    )
    .await
    .err()
    .expect("lost reply");
    assert_eq!(
        (err_lost.code, err_lost.cause, err_lost.reason),
        (
            "t3_session_reply_lost",
            Some(FailureCause::LostSessionReply),
            Some("reply_empty")
        )
    );
    assert_eq!(lost_revoked.lock().expect("lr").as_slice(), &["found-1"]);

    let bad_revoked = Arc::new(Mutex::new(Vec::new()));
    let br = Arc::clone(&bad_revoked);
    let err_bad = rpc::Bearer::issue_with(
        &[OsString::from("t3")],
        Path::new("/unused"),
        Instant::now() + Duration::from_secs(120),
        &["providers:manage"],
        "aac-acp-",
        |_, _, _, _| async {
            Ok(json!({"sessionId": "known-bad", "token": format!("\r{TOKEN}")}).to_string())
        },
        move |_, _, id, _| {
            let id = id.to_owned();
            let br = Arc::clone(&br);
            async move {
                br.lock().expect("br").push(id);
                true
            }
        },
        |_| async {},
    )
    .await
    .err()
    .expect("bad token");
    assert_eq!(err_bad.code, "t3_auth_failed");
    assert_eq!(bad_revoked.lock().expect("br").as_slice(), &["known-bad"]);
}

struct MockWs {
    incoming: VecDeque<u8>,
    sent: Arc<Mutex<Vec<Vec<u8>>>>,
    closed: Arc<AtomicBool>,
}

type MockWsParts = (MockWs, Arc<Mutex<Vec<Vec<u8>>>>, Arc<AtomicBool>);

impl MockWs {
    fn new(status: &str, accept_valid: bool, frames: &[u8]) -> MockWsParts {
        let key = base64::engine::general_purpose::STANDARD.encode([b'f'; 16]);
        let digest = base64::engine::general_purpose::STANDARD.encode(rpc::sha1_digest(
            format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(),
        ));
        let accept = if accept_valid { digest } else { "bad".into() };
        let mut raw = format!(
            "HTTP/1.1 {status}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
        )
        .into_bytes();
        raw.extend_from_slice(frames);
        let sent = Arc::new(Mutex::new(Vec::new()));
        let closed = Arc::new(AtomicBool::new(false));
        (
            Self {
                incoming: raw.into(),
                sent: Arc::clone(&sent),
                closed: Arc::clone(&closed),
            },
            sent,
            closed,
        )
    }
}

impl rpc::WsTransport for MockWs {
    fn set_timeout(&mut self, _timeout: Duration) -> std::io::Result<()> {
        Ok(())
    }

    fn read_once(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let mut n = 0;
        while n < buf.len() {
            let Some(byte) = self.incoming.pop_front() else {
                break;
            };
            buf[n] = byte;
            n += 1;
        }
        Ok(n)
    }

    fn write_all(&mut self, data: &[u8]) -> std::io::Result<()> {
        self.sent.lock().expect("sent").push(data.to_vec());
        Ok(())
    }

    fn close(&mut self) {
        self.closed.store(true, Ordering::SeqCst);
    }
}

fn ws_server_frame(payload: &[u8], opcode: u8, fin: bool) -> Vec<u8> {
    let mut out = Vec::new();
    out.push((if fin { 0x80 } else { 0 }) | opcode);
    if payload.len() < 126 {
        out.push(payload.len() as u8);
    } else {
        out.push(126);
        out.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    }
    out.extend_from_slice(payload);
    out
}

fn client_frames(raw: &[u8]) -> Vec<(u8, Vec<u8>)> {
    let mut frames = Vec::new();
    let mut rest = raw;
    while rest.len() >= 6 {
        let opcode = rest[0] & 0x0f;
        assert!(rest[1] & 0x80 != 0, "client frames must be masked");
        let len_byte = rest[1] & 0x7f;
        let (offset, length) = match len_byte {
            n if n < 126 => (2, n as usize),
            126 if rest.len() >= 4 => (4, u16::from_be_bytes([rest[2], rest[3]]) as usize),
            _ => break,
        };
        if rest.len() < offset + 4 + length {
            break;
        }
        let mask = &rest[offset..offset + 4];
        let payload: Vec<u8> = rest[offset + 4..offset + 4 + length]
            .iter()
            .enumerate()
            .map(|(i, b)| b ^ mask[i % 4])
            .collect();
        frames.push((opcode, payload));
        rest = &rest[offset + 4 + length..];
    }
    frames
}

fn decode_client_frame(raw: &[u8]) -> (u8, Vec<u8>) {
    let opcode = raw[0] & 0x0f;
    assert!(raw[1] & 0x80 != 0, "client frames must be masked");
    let len_byte = raw[1] & 0x7f;
    let offset = if len_byte < 126 {
        2
    } else if len_byte == 126 {
        4
    } else {
        10
    };
    let mask = &raw[offset..offset + 4];
    let payload: Vec<u8> = raw[offset + 4..]
        .iter()
        .enumerate()
        .map(|(i, b)| b ^ mask[i % 4])
        .collect();
    (opcode, payload)
}

#[test]
fn a_read_that_carries_the_ack_and_the_interrupt_decodes_both() {
    let masked = |payload: &[u8], opcode: u8| {
        let mask = [1_u8, 2, 3, 4];
        let mut raw = vec![0x80 | opcode, 0x80 | payload.len() as u8];
        raw.extend_from_slice(&mask);
        raw.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        raw
    };
    let ack = masked(br#"{"_tag":"Ack","requestId":"1"}"#, 1);
    let interrupt = masked(br#"{"_tag":"Interrupt","requestId":"1"}"#, 1);
    let mut one_read = ack.clone();
    one_read.extend_from_slice(&interrupt);

    assert!(String::from_utf8_lossy(&decode_client_frame(&one_read).1).contains("Ack"));
    let frames = client_frames(&one_read);
    assert_eq!(frames.len(), 2);
    assert!(String::from_utf8_lossy(&frames[0].1).contains("Ack"));
    assert!(String::from_utf8_lossy(&frames[1].1).contains("Interrupt"));
}

#[test]
fn ws_effect_chunks_acks_ping_fragmentation_and_error_classification() {
    let origin = Origin {
        host: "127.0.0.1".into(),
        port: 4444,
    };
    let messages = serde_json::to_vec(&json!([
        {"_tag": "Ping"},
        {"_tag": "Chunk", "requestId": "1", "values": [{"phase": "verifying"}]},
        {"_tag": "Chunk", "requestId": "1", "values": [{"phase": "succeeded"}]},
        {"_tag": "Exit", "requestId": "1", "exit": {"_tag": "Success", "value": null}}
    ]))
    .expect("msgs");
    let (ws, sent, _closed) = MockWs::new(
        "101 Switching Protocols",
        true,
        &ws_server_frame(&messages, 1, true),
    );
    let mut client = rpc::Rpc::handshake(
        Box::new(ws),
        &origin,
        TOKEN,
        std::time::Instant::now() + Duration::from_secs(60),
        &[b'f'; 16],
    )
    .expect("handshake");
    let id = client
        .request("provider.install.subscribe", json!({"instanceId": "agy"}))
        .expect("req");
    let mut got = Vec::new();
    while let Some(v) = client.receive_next(&id).expect("next") {
        got.push(v);
    }
    assert_eq!(
        got,
        vec![
            json!({"phase": "verifying"}),
            json!({"phase": "succeeded"}),
            Value::Null
        ]
    );
    let frames = sent.lock().expect("sent");
    let req_text = String::from_utf8_lossy(&frames[0]);
    assert!(req_text.contains("/ws?orchestrationProtocol=2"));
    assert!(req_text.contains(&format!("Authorization: Bearer {TOKEN}")));
    let tags: Vec<String> = frames[1..]
        .iter()
        .map(|f| {
            let (_, body) = decode_client_frame(f);
            let val: Value = serde_json::from_slice(&body).expect("json");
            val["_tag"].as_str().expect("tag").to_owned()
        })
        .collect();
    assert_eq!(tags, ["Request", "Pong", "Ack", "Ack"]);

    let mut frag = ws_server_frame(br#"{"_tag":"#, 1, false);
    frag.extend(ws_server_frame(b"pulse", 9, true));
    frag.extend(ws_server_frame(br#""Pong"}"#, 0, true));
    let (ws2, sent2, _) = MockWs::new("101 Switching Protocols", true, &frag);
    let mut c2 = rpc::Rpc::handshake(
        Box::new(ws2),
        &origin,
        TOKEN,
        std::time::Instant::now() + Duration::from_secs(60),
        &[b'f'; 16],
    )
    .expect("hs2");
    assert_eq!(c2.messages().expect("msgs"), vec![json!({"_tag": "Pong"})]);
    let last_frame = sent2.lock().expect("s2").last().expect("pong").clone();
    assert_eq!(last_frame[0], 0x8a);

    for (err_tag, expected_code) in [
        ("EnvironmentAuthorizationError", "t3_auth_failed"),
        ("ProviderSetupError", "t3_install_failed:rpc"),
    ] {
        let exit = serde_json::to_vec(&json!({
            "_tag": "Exit",
            "requestId": "1",
            "exit": {
                "_tag": "Failure",
                "cause": [{"_tag": "Fail", "error": {
                    "_tag": err_tag,
                    "instanceId": "antigravity_login2",
                    "detail": "bad config"
                }}]
            }
        }))
        .expect("exit");
        let (ws3, _, _) = MockWs::new(
            "101 Switching Protocols",
            true,
            &ws_server_frame(&exit, 1, true),
        );
        let mut c3 = rpc::Rpc::handshake(
            Box::new(ws3),
            &origin,
            TOKEN,
            std::time::Instant::now() + Duration::from_secs(60),
            &[b'f'; 16],
        )
        .expect("hs3");
        let err = c3
            .call("provider.install.start", json!({"instanceId": "agy"}))
            .expect_err("exit failure")
            .into_failure();
        assert_eq!(err.code, expected_code);
        assert!(err.output.contains("bad config"));
        assert!(!err.output.contains("antigravity_login2"));
    }

    for (status, accept, code) in [
        ("401 Unauthorized", true, "t3_auth_failed"),
        ("403 Forbidden", true, "t3_auth_failed"),
        ("426 Upgrade Required", true, "t3_unreachable"),
        ("101 Switching Protocols", false, "t3_unreachable"),
    ] {
        let (ws4, _, closed) = MockWs::new(status, accept, &[]);
        let err = rpc::Rpc::handshake(
            Box::new(ws4),
            &origin,
            TOKEN,
            std::time::Instant::now() + Duration::from_secs(30),
            &[b'f'; 16],
        )
        .err()
        .expect("hs fail")
        .into_failure();
        assert_eq!(err.code, code);
        assert!(closed.load(Ordering::SeqCst));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn desktop_rpc_over_real_local_ws_reports_handoff_and_settle_timeout() {
    use futures_util::{SinkExt as _, StreamExt as _};
    use tokio::net::{TcpListener, TcpStream};
    use tokio_tungstenite::{WebSocketStream, accept_async, tungstenite::Message};

    async fn receive(ws: &mut WebSocketStream<TcpStream>) -> Value {
        let message = ws.next().await.expect("fixture frame").expect("read frame");
        serde_json::from_str(message.to_text().expect("fixture text")).expect("fixture JSON")
    }

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let origin = Origin {
        host: "127.0.0.1".into(),
        port: listener.local_addr().expect("addr").port(),
    };
    let prepared = json!({
        "method":"desktop-app","targetVersion":SELF_NEW,"desktopUpdateToken":"fixture"
    });
    let reply = prepared.clone();
    let limit = Duration::from_secs(12);
    let mut server = tokio::task::JoinSet::new();
    server.spawn(async move {
        tokio::time::timeout(limit, async {
            for connection in 0..3 {
                let (stream, _) = listener.accept().await.expect("fixture connection");
                let mut ws = accept_async(stream).await.expect("fixture handshake");
                let request = receive(&mut ws).await;
                if connection == 0 {
                    assert_eq!(request["tag"], "server.updateServer");
                    assert_eq!(request["payload"], json!({"targetVersion":SELF_NEW}));
                    let response = json!({
                        "_tag":"Exit","requestId":request["id"],
                        "exit":{"_tag":"Success","value":reply}
                    });
                    ws.send(Message::Text(response.to_string().into()))
                        .await
                        .expect("send desktop update offer");
                    let commit = receive(&mut ws).await;
                    assert_eq!(commit["tag"], "server.commitDesktopUpdate");
                    assert_eq!(commit["payload"], json!({"requestId":"fixture"}));
                    ws.close(None).await.expect("close for desktop handoff");
                } else if connection == 1 {
                    assert_eq!(request["tag"], "server.updateServer");
                    let response = json!([
                        {"_tag":"Chunk","requestId":request["id"],"values":[{"phase":"succeeded"}]},
                        {"_tag":"Exit","requestId":request["id"],"exit":{"_tag":"Success","value":null}}
                    ]);
                    ws.send(Message::Text(response.to_string().into()))
                        .await
                        .expect("send desktop update progress");
                    let ack = receive(&mut ws).await;
                    assert_eq!(ack["_tag"], "Ack");
                    assert_eq!(ack["requestId"], request["id"]);
                } else {
                    assert_eq!(request["tag"], "server.updateServer");
                    assert!(
                        !matches!(ws.next().await, Some(Ok(Message::Text(_)))),
                        "the quiet connection should receive no other request"
                    );
                }
            }
        })
        .await
        .expect("desktop update fixture did not finish in 12 seconds");
    });

    let deadline = std::time::Instant::now() + limit;
    let mut rpc0 = rpc::Rpc::connect(&origin, TOKEN, deadline).expect("connect 0");
    assert_eq!(
        rpc0.call("server.updateServer", json!({"targetVersion":SELF_NEW}))
            .expect("desktop update offer"),
        prepared
    );
    let dropped = rpc0
        .call("server.commitDesktopUpdate", json!({"requestId":"fixture"}))
        .expect_err("desktop handoff closes the connection");
    assert!(matches!(
        dropped,
        rpc::RpcError::Failure(UpdateFailure {
            code: "t3_unreachable",
            ..
        })
    ));
    rpc0.close();

    let mut rpc1 = rpc::Rpc::connect(&origin, TOKEN, deadline).expect("connect 1");
    let progress = rpc1
        .request("server.updateServer", json!({"targetVersion":SELF_NEW}))
        .expect("desktop update progress request");
    assert_eq!(
        rpc1.receive_next(&progress).expect("chunk"),
        Some(json!({"phase":"succeeded"}))
    );
    assert_eq!(
        rpc1.receive_next(&progress).expect("exit"),
        Some(Value::Null)
    );
    assert_eq!(rpc1.receive_next(&progress).expect("done"), None);
    rpc1.close();

    let mut rpc2 = rpc::Rpc::connect(&origin, TOKEN, deadline).expect("connect 2");
    rpc2.settle = Some(std::time::Instant::now() + Duration::from_millis(80));
    let quiet = rpc2
        .request("server.updateServer", json!({"targetVersion":SELF_NEW}))
        .expect("quiet desktop update request");
    assert!(matches!(
        rpc2.receive_next(&quiet),
        Err(rpc::RpcError::SettleTimeout)
    ));
    rpc2.close();

    tokio::time::timeout(limit, server.join_next())
        .await
        .expect("desktop update fixture thread did not finish in 12 seconds")
        .expect("fixture server task")
        .expect("fixture server result");
}

#[tokio::test]
async fn subcommand_issuer_bootstrap_and_session_signals() {
    assert_eq!(subcommand("--unknown", &[]), None);
    assert_eq!(subcommand(ISSUER_FLAG, &[]), Some(125));
    assert_eq!(subcommand(RESTART_FLAG, &[]), Some(2));
    session_signals().await;
    session_signals().await;
    rpc::terminate_cleanup(|_, _, _, _| true);
}

#[tokio::test]
async fn desktop_updater_offered_and_environment_descriptor_loopback_checks() {
    let desc = |ver: &str, managed: &str, desktop: bool| {
        let mut caps = Map::new();
        caps.insert("serverSelfUpdate".into(), json!(managed));
        caps.insert("serverSelfUpdateProgress".into(), json!(true));
        if desktop {
            caps.insert("desktopAppUpdate".into(), json!(true));
        }
        json!({"serverVersion": ver, "capabilities": caps})
    };
    assert!(rpc::desktop_updater_offered(
        Some(SELF_OLD),
        Some(&desc(SELF_OLD, "desktop-managed", true))
    ));
    assert!(!rpc::desktop_updater_offered(
        Some(SELF_OLD),
        Some(&desc(SELF_OLD, "boot-service", true))
    ));
    assert!(!rpc::desktop_updater_offered(
        Some(SELF_OLD),
        Some(&desc(SELF_OLD, "desktop-managed", false))
    ));
    assert!(!rpc::desktop_updater_offered(
        Some(SELF_OLD),
        Some(&desc(SELF_NEW, "desktop-managed", true))
    ));
    assert!(!rpc::desktop_updater_offered(
        None,
        Some(&desc(SELF_OLD, "desktop-managed", true))
    ));

    let root = tempfile::tempdir().expect("root");
    let home = root.path().join("home");
    let state = home.join(".t3/userdata/server-runtime.json");
    std::fs::create_dir_all(state.parent().expect("ud")).expect("ud");
    std::fs::write(
        &state,
        json!({"version": 1, "origin": "http://example.com:3773", "port": 3773}).to_string(),
    )
    .expect("remote");
    assert!(
        rpc::environment_descriptor(&home, Duration::from_secs(30))
            .await
            .is_none()
    );

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let payload = desc(SELF_OLD, "desktop-managed", true);
    let body = serde_json::to_vec(&payload).expect("body");
    let srv = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut req = [0_u8; 1024];
            let _ = stream.read(&mut req);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    std::fs::write(
        &state,
        json!({"version": 1, "origin": format!("http://127.0.0.1:{port}"), "port": port})
            .to_string(),
    )
    .expect("local");
    let got = rpc::environment_descriptor(&home, Duration::from_secs(30))
        .await
        .expect("descriptor");
    assert_eq!(got, payload);
    let _ = srv.join();
}

#[tokio::test]
async fn desktop_self_update_covers_handoff_refusal_answered_bad_reply_and_revoke_failures() {
    let root = tempfile::tempdir().expect("root");
    let cx = context_with_arch(
        root.path(),
        Platform::Mac,
        "aarch64",
        Arc::new(MockSystem::new()),
    );
    let accept = |v: &str| exact_version(v).is_some_and(|v| newer(v, SELF_OLD));

    let installed = rpc::desktop_self_update_core(
        &cx,
        SELF_NEW,
        accept,
        30,
        |method, _| async move {
            if method == "server.updateServer" {
                Ok(json!({"targetVersion": SELF_NEW, "method": "desktop-app", "desktopUpdateToken": "req-1"}))
            } else {
                Err(rpc::RpcError::Failure(UpdateFailure::new("t3_unreachable")))
            }
        },
        |expected, _| {
            assert_eq!(expected, SELF_NEW);
            async { Ok(()) }
        },
        || async { Ok(()) },
    )
    .await
    .expect("self updated");
    assert_eq!(installed, SELF_NEW);

    let err_refused = rpc::desktop_self_update_core(
        &cx,
        SELF_NEW,
        accept,
        30,
        |method, _| async move {
            if method == "server.updateServer" {
                Ok(json!({"targetVersion": SELF_NEW, "method": "desktop-app", "desktopUpdateToken": "req-1"}))
            } else {
                Err(rpc::RpcError::Failure(UpdateFailure::new("t3_install_failed:rpc")))
            }
        },
        |_, _| async { panic!("must not wait_ready on refused commit") },
        || async { Ok(()) },
    )
    .await
    .expect_err("refused");
    assert_eq!(
        (err_refused.code, err_refused.reason),
        (
            "update_failed",
            Some("t3_self_update:t3_install_failed:rpc")
        )
    );

    let err_ans = rpc::desktop_self_update_core(
        &cx,
        SELF_NEW,
        accept,
        30,
        |method, _| async move {
            if method == "server.updateServer" {
                Ok(json!({"targetVersion": SELF_NEW, "method": "desktop-app", "desktopUpdateToken": "req-1"}))
            } else {
                Ok(json!({"method": "desktop-app"}))
            }
        },
        |_, _| async { panic!("must not wait_ready") },
        || async { Ok(()) },
    )
    .await
    .expect_err("answered");
    assert_eq!(
        (err_ans.code, err_ans.reason),
        ("update_failed", Some("t3_self_update_commit"))
    );

    for bad in [
        json!({"targetVersion": SELF_NEW, "method": "boot-service", "desktopUpdateToken": "req-1"}),
        json!({"targetVersion": SELF_OLD, "method": "desktop-app", "desktopUpdateToken": "req-1"}),
        json!({"targetVersion": "latest", "method": "desktop-app", "desktopUpdateToken": "req-1"}),
    ] {
        let err = rpc::desktop_self_update_core(
            &cx,
            SELF_NEW,
            accept,
            30,
            |method, _| {
                assert_eq!(method, "server.updateServer");
                let bad = bad.clone();
                async move { Ok(bad) }
            },
            |_, _| async { panic!("must not wait") },
            || async { Ok(()) },
        )
        .await
        .expect_err("bad reply");
        assert_eq!(
            (err.code, err.reason),
            ("update_failed", Some("t3_self_update_reply"))
        );
    }

    let ok_revoke_fail = rpc::desktop_self_update_core(
        &cx,
        SELF_NEW,
        accept,
        30,
        |method, _| async move {
            if method == "server.updateServer" {
                Ok(json!({"targetVersion": SELF_NEW, "method": "desktop-app", "desktopUpdateToken": "req-1"}))
            } else {
                Err(rpc::RpcError::Io)
            }
        },
        |_, _| async { Ok(()) },
        || async { Err(UpdateFailure::new("t3_session_revoke_failed")) },
    )
    .await
    .expect("confirmed despite revoke fail");
    assert_eq!(ok_revoke_fail, SELF_NEW);

    let err_not_ready = rpc::desktop_self_update_core(
        &cx,
        SELF_NEW,
        accept,
        30,
        |method, _| async move {
            if method == "server.updateServer" {
                Ok(json!({"targetVersion": SELF_NEW, "method": "desktop-app", "desktopUpdateToken": "req-1"}))
            } else {
                Err(rpc::RpcError::Io)
            }
        },
        |_, _| async {
            Err(UpdateFailure::new("t3_not_ready")
                .with_cause(FailureCause::T3NotReady, Some("previous_server")))
        },
        || async { Err(UpdateFailure::new("t3_session_revoke_failed")) },
    )
    .await
    .expect_err("not ready");
    assert_eq!(
        (
            err_not_ready.code,
            err_not_ready.cause,
            err_not_ready.reason
        ),
        (
            "restart_failed",
            Some(FailureCause::T3NotReady),
            Some("t3_not_ready")
        )
    );
}

#[tokio::test]
async fn update_t3_takes_self_update_when_offered_and_reports_updated_row() {
    let root = tempfile::tempdir().expect("root");
    let sys = Arc::new(MockSystem::new().on_fetch(|_| {
        Ok(serde_json::to_vec(&json!([{"tag_name": format!("v{SELF_NEW}")}])).expect("json"))
    }));
    let cx = context_with_arch(root.path(), Platform::Mac, "aarch64", sys);
    let bundle = cx.host.system(processes::T3_MAC_BUNDLE);
    write_plist(&bundle, MAC_ID, SELF_OLD);
    let mut install = Installed::new(
        "t3-code",
        Platform::Mac,
        bundle.clone(),
        Some(SELF_OLD.into()),
        "official-download",
    );
    install.package_root = Some(bundle.clone());
    let bundle_clone = bundle.clone();
    let row = update_t3_with(
        &cx,
        &install,
        Path::new("/proc"),
        |_| async { true },
        move |target| {
            let bundle_clone = bundle_clone.clone();
            let target = target.to_owned();
            async move {
                write_plist(&bundle_clone, MAC_ID, &target);
                Ok(target)
            }
        },
        |_| async { true },
    )
    .await
    .to_value();
    assert_eq!(row["status"], "updated");
    assert_eq!(row["messageCode"], "t3_updated");
    assert_eq!(row["previousVersion"], SELF_OLD);
    assert_eq!(row["version"], SELF_NEW);
    assert_eq!(row["restartedProcesses"], 1);
    assert_eq!(row["forcedStops"], 0);
    assert_eq!(row["restartTargets"], json!([{"kind": "desktop"}]));
}

#[cfg(unix)]
const STAGED_PREV: &str = "0.1.18-nightly.20261217.6386";
#[cfg(unix)]
const STAGED_OLD: &str = "0.1.18-nightly.20261220.6517";
#[cfg(unix)]
const STAGED_NEW: &str = "0.1.18-nightly.20261221.6587";

fn write_script_launcher(home: &Path, target: &Path) -> PathBuf {
    let launcher = home.join(".local/bin/t3");
    std::fs::create_dir_all(launcher.parent().expect("bin")).expect("bin");
    let escaped = target.to_string_lossy().replace('\'', "'\\''");
    std::fs::write(&launcher, format!("#!/bin/sh\nexec '{escaped}' \"$@\"\n")).expect("launcher");
    launcher
}

#[cfg(unix)]
fn write_service_state_v4(home: &Path, active: &str, from: &str, target: &str, status: &str) {
    common::write_private_json(
        &home.join(".t3/runtime/service-state.json"),
        &json!({
            "protocol": 4,
            "activeVersion": active,
            "update": {
                "id": "11111111-1111-4111-8111-111111111111",
                "fromVersion": from,
                "targetVersion": target,
                "status": status
            }
        }),
    )
    .expect("service-state");
}

#[cfg(unix)]
fn write_service_unit(home: &Path, version: &str) {
    let unit = home.join(".config/systemd/user/t3code.service");
    std::fs::create_dir_all(unit.parent().expect("unit dir")).expect("unit dir");
    let exec = home.join(".t3/runtime/versions").join(version).join("t3");
    std::fs::write(
        &unit,
        format!(
            "[Service]\nExecStart={} __service-launcher\n",
            exec.display()
        ),
    )
    .expect("unit");
}

#[cfg(unix)]
struct VersionProbe {
    main_pid: Option<String>,
    launcher_version: Option<String>,
}

#[cfg(unix)]
impl crate::apps::Probe for VersionProbe {
    async fn run(&self, program: &Path, args: &[OsString], _: u64) -> crate::apps::ProbeResult {
        let words: Vec<String> = args
            .iter()
            .map(|word| word.to_string_lossy().into_owned())
            .collect();
        if words.iter().any(|word| word == "--property=MainPID") {
            return match &self.main_pid {
                Some(pid) => crate::apps::ProbeResult::Output(format!("{pid}\n")),
                None => crate::apps::ProbeResult::Failed,
            };
        }
        if words.iter().any(|word| word == "--version") {
            let text = program.to_string_lossy();
            if text.contains(STAGED_NEW) {
                return crate::apps::ProbeResult::Output(format!("{STAGED_NEW}\n"));
            }
            if text.contains(STAGED_OLD) {
                return crate::apps::ProbeResult::Output(format!("{STAGED_OLD}\n"));
            }
            if text.contains(NEW) {
                return crate::apps::ProbeResult::Output(format!("{NEW}\n"));
            }
            if text.contains(OLD) {
                return crate::apps::ProbeResult::Output(format!("{OLD}\n"));
            }
            if text.ends_with("/.local/bin/t3")
                && let Some(version) = &self.launcher_version
            {
                return crate::apps::ProbeResult::Output(format!("{version}\n"));
            }
        }
        crate::apps::ProbeResult::Failed
    }
}

#[cfg(unix)]
#[tokio::test]
async fn unix_script_launcher_staged_download_with_script_launcher_and_v4_state_triggers_update() {
    let root = tempfile::tempdir().expect("root");
    let home = root.path().join("home");
    let old_bin = create_runtime(&home, STAGED_OLD);
    let new_bin = create_runtime(&home, STAGED_NEW);
    std::fs::write(
        old_bin.parent().expect("old dir").join(".install-complete"),
        format!("{STAGED_OLD}\n"),
    )
    .expect("old complete");
    std::fs::write(
        new_bin.parent().expect("new dir").join(".install-complete"),
        format!("{STAGED_NEW}\n"),
    )
    .expect("new complete");
    write_script_launcher(&home, &old_bin);
    write_service_state_v4(&home, STAGED_OLD, STAGED_PREV, STAGED_OLD, "committed");
    write_service_unit(&home, STAGED_OLD);

    let old_s = old_bin.to_string_lossy().into_owned();
    let proc = create_fake_proc(
        root.path(),
        &[
            (
                "4242",
                Some(&old_bin),
                &[&old_s, "__service-launcher"],
                &["4343"],
            ),
            ("4343", Some(&old_bin), &[&old_s, "serve"], &[]),
        ],
    );
    let sys = Arc::new(
        MockSystem::new()
            .on_fetch(|_| {
                Ok(
                    serde_json::to_vec(&json!([{"tag_name": format!("v{STAGED_NEW}")}]))
                        .expect("json"),
                )
            })
            .on_run(|spec| {
                let words: Vec<String> = spec
                    .argv
                    .iter()
                    .map(|word| word.to_string_lossy().into_owned())
                    .collect();
                if words.iter().any(|word| word == "--property=MainPID") {
                    return Ok(CommandOutput {
                        stdout: "4242\n".into(),
                    });
                }
                if words
                    .iter()
                    .any(|word| word == "--property=NeedDaemonReload")
                {
                    return Ok(CommandOutput {
                        stdout: "yes\n".into(),
                    });
                }
                if words.iter().any(|word| word == "--version") {
                    let version = if words[0].contains(STAGED_NEW) {
                        STAGED_NEW
                    } else {
                        STAGED_OLD
                    };
                    return Ok(CommandOutput {
                        stdout: format!("{version}\n"),
                    });
                }
                Ok(CommandOutput::default())
            }),
    );
    let cx = context_with_arch(root.path(), Platform::Ubuntu, "x86_64", sys);
    let probe = VersionProbe {
        main_pid: Some("4242".into()),
        launcher_version: Some(STAGED_OLD.into()),
    };
    let dashboard = crate::apps::packages::t3_at(&cx.host, &probe, &proc).await;
    let install = detect_t3_at(&cx, &proc).await.expect("detected");
    let row = update_t3_with(
        &cx,
        &install,
        &proc,
        |_| async { false },
        |_| async { Err(Fault::generic()) },
        |_| async { false },
    )
    .await
    .to_value();

    assert_eq!(
        (
            dashboard.as_ref().and_then(|item| item.version.as_deref()),
            install.version.as_deref(),
            row["status"].as_str(),
            row["previousVersion"].as_str(),
            row["version"].as_str(),
            row["updateAttempted"].as_bool(),
            row["messageCode"].as_str(),
        ),
        (
            Some(STAGED_OLD),
            Some(STAGED_OLD),
            Some("updated"),
            Some(STAGED_OLD),
            Some(STAGED_NEW),
            Some(true),
            Some("t3_restart_scheduled"),
        )
    );
}

#[cfg(unix)]
fn staged_mock_system(
    latest: &'static str,
    main_pid: Option<&'static str>,
    launcher_version: Option<&'static str>,
) -> Arc<MockSystem> {
    Arc::new(
        MockSystem::new()
            .on_fetch(move |_| {
                Ok(serde_json::to_vec(&json!([{"tag_name": format!("v{latest}")}])).expect("json"))
            })
            .on_run(move |spec| {
                let words: Vec<String> = spec
                    .argv
                    .iter()
                    .map(|word| word.to_string_lossy().into_owned())
                    .collect();
                if words.iter().any(|word| word == "--property=MainPID") {
                    return match main_pid {
                        Some(pid) => Ok(CommandOutput {
                            stdout: format!("{pid}\n"),
                        }),
                        None => Err(UpdateFailure::failed()),
                    };
                }
                if words
                    .iter()
                    .any(|word| word == "--property=NeedDaemonReload")
                {
                    return Ok(CommandOutput {
                        stdout: "yes\n".into(),
                    });
                }
                if words.iter().any(|word| word == "--version") {
                    let version = if words[0].contains(STAGED_NEW) {
                        Some(STAGED_NEW)
                    } else if words[0].contains(STAGED_OLD) {
                        Some(STAGED_OLD)
                    } else if words[0].contains(NEW) {
                        Some(NEW)
                    } else if words[0].contains(OLD) {
                        Some(OLD)
                    } else if words[0].ends_with("/.local/bin/t3") {
                        launcher_version
                    } else {
                        None
                    };
                    return match version {
                        Some(version) => Ok(CommandOutput {
                            stdout: format!("{version}\n"),
                        }),
                        None => Err(UpdateFailure::failed()),
                    };
                }
                Ok(CommandOutput::default())
            }),
    )
}

#[cfg(unix)]
#[tokio::test]
async fn unix_t3_runtime_neighbors_agree_between_dashboard_and_updater() {
    {
        let root = tempfile::tempdir().expect("root");
        let home = root.path().join("home");
        let _old_bin = create_runtime(&home, STAGED_OLD);
        let new_bin = create_runtime(&home, STAGED_NEW);
        write_script_launcher(&home, &new_bin);
        write_service_state_v4(&home, STAGED_NEW, STAGED_OLD, STAGED_NEW, "committed");
        write_service_unit(&home, STAGED_NEW);
        let new_s = new_bin.to_string_lossy().into_owned();
        let proc = create_fake_proc(
            root.path(),
            &[
                (
                    "4242",
                    Some(&new_bin),
                    &[&new_s, "__service-launcher"],
                    &["4343"],
                ),
                ("4343", Some(&new_bin), &[&new_s, "serve"], &[]),
            ],
        );
        let sys = staged_mock_system(STAGED_NEW, Some("4242"), Some(STAGED_NEW));
        let cx = context_with_arch(root.path(), Platform::Ubuntu, "x86_64", sys);
        let probe = VersionProbe {
            main_pid: Some("4242".into()),
            launcher_version: Some(STAGED_NEW.into()),
        };
        let dashboard = crate::apps::packages::t3_at(&cx.host, &probe, &proc)
            .await
            .expect("dashboard");
        let install = detect_t3_at(&cx, &proc).await.expect("updater");
        let row = update_t3_with(
            &cx,
            &install,
            &proc,
            |_| async { false },
            |_| async { Err(Fault::generic()) },
            |_| async { false },
        )
        .await
        .to_value();
        assert_eq!(dashboard.version.as_deref(), Some(STAGED_NEW));
        assert_eq!(install.version.as_deref(), Some(STAGED_NEW));
        assert_eq!(row["status"], "current");
        assert_eq!(row["updateAttempted"], false);
    }

    {
        let root = tempfile::tempdir().expect("root");
        let home = root.path().join("home");
        let old_bin = create_runtime(&home, STAGED_OLD);
        write_script_launcher(&home, &old_bin);
        write_service_state_v4(&home, STAGED_OLD, STAGED_PREV, STAGED_OLD, "committed");
        write_service_unit(&home, STAGED_OLD);
        let proc = create_fake_proc(root.path(), &[]);
        let sys = staged_mock_system(STAGED_NEW, None, Some(STAGED_OLD));
        let cx = context_with_arch(root.path(), Platform::Ubuntu, "x86_64", sys);
        let probe = VersionProbe {
            main_pid: None,
            launcher_version: Some(STAGED_OLD.into()),
        };
        let dashboard = crate::apps::packages::t3_at(&cx.host, &probe, &proc)
            .await
            .expect("dashboard");
        let install = detect_t3_at(&cx, &proc).await.expect("updater");
        let row = update_t3_with(
            &cx,
            &install,
            &proc,
            |_| async { false },
            |_| async { Err(Fault::generic()) },
            |_| async { false },
        )
        .await
        .to_value();
        assert_eq!(dashboard.version.as_deref(), Some(STAGED_OLD));
        assert_eq!(install.version.as_deref(), Some(STAGED_OLD));
        assert_eq!(row["status"], "updated");
        assert_eq!(row["messageCode"], "t3_restart_scheduled");
    }

    {
        let root = tempfile::tempdir().expect("root");
        let home = root.path().join("home");
        let old_bin = create_runtime(&home, STAGED_OLD);
        let _new_bin = create_runtime(&home, STAGED_NEW);
        let launcher = home.join(".local/bin/t3");
        std::fs::create_dir_all(launcher.parent().expect("bin")).expect("bin");
        std::os::unix::fs::symlink(&old_bin, &launcher).expect("symlink");
        let proc = create_fake_proc(root.path(), &[]);
        let sys = staged_mock_system(STAGED_NEW, None, Some(STAGED_OLD));
        let cx = context_with_arch(root.path(), Platform::Ubuntu, "x86_64", sys);
        let probe = VersionProbe {
            main_pid: None,
            launcher_version: Some(STAGED_OLD.into()),
        };
        let dashboard = crate::apps::packages::t3_at(&cx.host, &probe, &proc)
            .await
            .expect("dashboard");
        let install = detect_t3_at(&cx, &proc).await.expect("updater");
        let row = update_t3_with(
            &cx,
            &install,
            &proc,
            |_| async { false },
            |_| async { Err(Fault::generic()) },
            |_| async { false },
        )
        .await
        .to_value();
        assert_eq!(dashboard.version.as_deref(), Some(STAGED_OLD));
        assert_eq!(install.version.as_deref(), Some(STAGED_OLD));
        assert_eq!(install.path, launcher);
        assert_eq!(row["status"], "updated");
        assert_eq!(row["messageCode"], "t3_restart_scheduled");
    }

    {
        let root = tempfile::tempdir().expect("root");
        let home = root.path().join("o'connor home");
        let old_bin = create_runtime(&home, STAGED_OLD);
        let _new_bin = create_runtime(&home, STAGED_NEW);
        write_script_launcher(&home, &old_bin);
        let proc = create_fake_proc(root.path(), &[]);
        let sys = staged_mock_system(STAGED_NEW, None, Some(STAGED_OLD));
        let host = make_host(root.path(), home, Platform::Ubuntu, "x86_64");
        let cx = Context::new(
            Platform::Ubuntu,
            host,
            sys,
            Arc::new(Shared::default()),
            Instant::now() + Duration::from_secs(600),
            root.path().join("stage"),
            root.path().join("state"),
            || false,
            |_| {},
        );
        let probe = VersionProbe {
            main_pid: None,
            launcher_version: Some(STAGED_OLD.into()),
        };
        let dashboard = crate::apps::packages::t3_at(&cx.host, &probe, &proc)
            .await
            .expect("dashboard");
        let install = detect_t3_at(&cx, &proc).await.expect("updater");
        let row = update_t3_with(
            &cx,
            &install,
            &proc,
            |_| async { false },
            |_| async { Err(Fault::generic()) },
            |_| async { false },
        )
        .await
        .to_value();
        assert_eq!(dashboard.version.as_deref(), Some(STAGED_OLD));
        assert_eq!(install.version.as_deref(), Some(STAGED_OLD));
        assert_eq!(row["status"], "updated");
        assert_eq!(row["messageCode"], "t3_restart_scheduled");
    }

    {
        let root = tempfile::tempdir().expect("root");
        let home = root.path().join("home");
        let old_bin = create_runtime(&home, STAGED_OLD);
        let new_bin = create_runtime(&home, STAGED_NEW);
        write_script_launcher(&home, &new_bin);
        write_service_state_v4(&home, STAGED_OLD, STAGED_PREV, STAGED_OLD, "committed");
        write_service_unit(&home, STAGED_OLD);
        let proc = create_fake_proc(root.path(), &[]);
        let sys = staged_mock_system(STAGED_NEW, None, Some(STAGED_NEW));
        let cx = context_with_arch(root.path(), Platform::Ubuntu, "x86_64", sys);
        let probe = VersionProbe {
            main_pid: None,
            launcher_version: Some(STAGED_NEW.into()),
        };
        let dashboard = crate::apps::packages::t3_at(&cx.host, &probe, &proc)
            .await
            .expect("dashboard");
        let install = detect_t3_at(&cx, &proc).await.expect("updater");
        assert_eq!(dashboard.version.as_deref(), Some(STAGED_OLD));
        assert_eq!(install.version.as_deref(), Some(STAGED_OLD));
        assert_eq!(install.path, old_bin);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn unix_symlink_unreadable_t3_state_or_launcher_reports_unknown_without_guessing() {
    for case in [
        "corrupt-state",
        "missing-active",
        "missing-binary",
        "unit-without-state",
        "broken-symlink",
        "corrupt-script",
    ] {
        let root = tempfile::tempdir().expect("root");
        let home = root.path().join("home");
        let new_bin = create_runtime(&home, STAGED_NEW);
        let state = home.join(".t3/runtime/service-state.json");
        match case {
            "corrupt-state" => {
                write_script_launcher(&home, &new_bin);
                std::fs::write(&state, "not json").expect("corrupt");
            }
            "missing-active" => {
                write_script_launcher(&home, &new_bin);
                common::write_private_json(&state, &json!({"protocol": 4})).expect("no active");
            }
            "missing-binary" => {
                write_script_launcher(&home, &new_bin);
                write_service_state_v4(&home, STAGED_OLD, STAGED_PREV, STAGED_OLD, "committed");
            }
            "unit-without-state" => {
                write_script_launcher(&home, &new_bin);
                write_service_unit(&home, STAGED_NEW);
            }
            "broken-symlink" => {
                let launcher = home.join(".local/bin/t3");
                std::fs::create_dir_all(launcher.parent().expect("bin")).expect("bin");
                std::os::unix::fs::symlink(
                    home.join(".t3/runtime/versions")
                        .join(STAGED_OLD)
                        .join("t3"),
                    &launcher,
                )
                .expect("broken");
            }
            "corrupt-script" => {
                let launcher = home.join(".local/bin/t3");
                std::fs::create_dir_all(launcher.parent().expect("bin")).expect("bin");
                std::fs::write(&launcher, "#!/bin/sh\necho unknown\n").expect("bad script");
            }
            _ => unreachable!(),
        }
        let proc = create_fake_proc(root.path(), &[]);
        let sys = staged_mock_system(STAGED_NEW, None, Some(STAGED_NEW));
        let cx = context_with_arch(root.path(), Platform::Ubuntu, "x86_64", sys);
        let probe = VersionProbe {
            main_pid: None,
            launcher_version: Some(STAGED_NEW.into()),
        };
        let dashboard = crate::apps::packages::t3_at(&cx.host, &probe, &proc)
            .await
            .expect(case);
        let install = detect_t3_at(&cx, &proc).await.expect(case);
        let row = update_t3_with(
            &cx,
            &install,
            &proc,
            |_| async { false },
            |_| async { Err(Fault::generic()) },
            |_| async { false },
        )
        .await
        .to_value();
        assert_eq!(dashboard.version, None, "{case}");
        assert_eq!(install.version, None, "{case}");
        assert_eq!(row["status"], "failed", "{case}");
        assert_eq!(row["messageCode"], "version_unknown", "{case}");
        assert_eq!(row["updateAttempted"], false, "{case}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn unix_proc_pending_restart_finishes_on_second_update_all_and_clears_once_running_new() {
    let root = tempfile::tempdir().expect("root");
    let home = root.path().join("home");
    let old_bin = create_runtime(&home, STAGED_OLD);
    let new_bin = create_runtime(&home, STAGED_NEW);
    write_script_launcher(&home, &new_bin);
    common::write_private_json(
        &home.join(".t3/runtime/service-state.json"),
        &json!({"protocol": 4, "activeVersion": STAGED_NEW}),
    )
    .expect("state");
    std::fs::write(
        home.join(".t3/runtime/.restart-pending"),
        format!("{STAGED_NEW}\n"),
    )
    .expect("restart-pending");
    write_service_unit(&home, STAGED_NEW);
    common::write_private_json(
        &root.path().join("state").join(PENDING_MARKER),
        &json!({"version": STAGED_NEW}),
    )
    .expect("marker");

    let old_s = old_bin.to_string_lossy().into_owned();
    let proc_old = create_fake_proc(
        root.path(),
        &[
            (
                "4242",
                Some(&old_bin),
                &[&old_s, "__service-launcher"],
                &["4343"],
            ),
            ("4343", Some(&old_bin), &[&old_s, "serve"], &[]),
        ],
    );
    let sys_old = staged_mock_system(STAGED_NEW, Some("4242"), Some(STAGED_NEW));
    let cx_old = context_with_arch(root.path(), Platform::Ubuntu, "x86_64", sys_old);
    let probe_old = VersionProbe {
        main_pid: Some("4242".into()),
        launcher_version: Some(STAGED_NEW.into()),
    };
    let dashboard_old = crate::apps::packages::t3_at(&cx_old.host, &probe_old, &proc_old)
        .await
        .expect("dashboard old");
    let install_old = detect_t3_at(&cx_old, &proc_old).await.expect("detect old");
    let row_old = update_t3_with(
        &cx_old,
        &install_old,
        &proc_old,
        |_| async { false },
        |_| async { Err(Fault::generic()) },
        |_| async { false },
    )
    .await
    .to_value();
    assert_eq!(dashboard_old.version.as_deref(), Some(STAGED_OLD));
    assert_eq!(install_old.version.as_deref(), Some(STAGED_OLD));
    assert_eq!(row_old["status"], "updated");
    assert_eq!(row_old["messageCode"], "t3_restart_scheduled");
    assert!(root.path().join("state").join(PENDING_MARKER).exists());

    let proc_stopped = create_fake_proc(root.path(), &[]);
    let sys_stopped = staged_mock_system(STAGED_NEW, None, Some(STAGED_NEW));
    let cx_stopped = context_with_arch(root.path(), Platform::Ubuntu, "x86_64", sys_stopped);
    let probe_stopped = VersionProbe {
        main_pid: None,
        launcher_version: Some(STAGED_NEW.into()),
    };
    let dashboard_stopped =
        crate::apps::packages::t3_at(&cx_stopped.host, &probe_stopped, &proc_stopped)
            .await
            .expect("dashboard stopped");
    let install_stopped = detect_t3_at(&cx_stopped, &proc_stopped)
        .await
        .expect("detect stopped");
    let row_stopped = update_t3_with(
        &cx_stopped,
        &install_stopped,
        &proc_stopped,
        |_| async { false },
        |_| async { Err(Fault::generic()) },
        |_| async { false },
    )
    .await
    .to_value();
    assert_eq!(dashboard_stopped.version.as_deref(), Some(STAGED_NEW));
    assert_eq!(install_stopped.version.as_deref(), Some(STAGED_NEW));
    assert_eq!(row_stopped["status"], "updated");
    assert_eq!(row_stopped["messageCode"], "t3_restart_scheduled");
    assert!(root.path().join("state").join(PENDING_MARKER).exists());

    let new_s = new_bin.to_string_lossy().into_owned();
    let proc_new = create_fake_proc(
        root.path(),
        &[
            (
                "4242",
                Some(&new_bin),
                &[&new_s, "__service-launcher"],
                &["4343"],
            ),
            ("4343", Some(&new_bin), &[&new_s, "serve"], &[]),
        ],
    );
    let sys_new = staged_mock_system(STAGED_NEW, Some("4242"), Some(STAGED_NEW));
    let cx_new = context_with_arch(root.path(), Platform::Ubuntu, "x86_64", sys_new);
    let probe_new = VersionProbe {
        main_pid: Some("4242".into()),
        launcher_version: Some(STAGED_NEW.into()),
    };
    let dashboard_new = crate::apps::packages::t3_at(&cx_new.host, &probe_new, &proc_new)
        .await
        .expect("dashboard new");
    let install_new = detect_t3_at(&cx_new, &proc_new).await.expect("detect new");
    let row_new = update_t3_with(
        &cx_new,
        &install_new,
        &proc_new,
        |_| async { false },
        |_| async { Err(Fault::generic()) },
        |_| async { false },
    )
    .await
    .to_value();
    assert_eq!(dashboard_new.version.as_deref(), Some(STAGED_NEW));
    assert_eq!(install_new.version.as_deref(), Some(STAGED_NEW));
    assert_eq!(row_new["status"], "current");
    assert!(!root.path().join("state").join(PENDING_MARKER).exists());
}

#[cfg(unix)]
#[tokio::test]
async fn mac_runtime_updates_staged_launcher_and_ignores_unlinked_versions_beside_desktop() {
    let root = tempfile::tempdir().expect("root");
    let sys = staged_mock_system(STAGED_NEW, None, Some(STAGED_OLD));
    let cx = context_with_arch(root.path(), Platform::Mac, "aarch64", sys.clone());
    let bundle = cx.host.system(processes::T3_MAC_BUNDLE);
    write_plist(&bundle, MAC_ID, STAGED_NEW);
    let old_rt = create_runtime(&cx.host.home, STAGED_OLD);
    let _new_rt = create_runtime(&cx.host.home, STAGED_NEW);
    let proc = root.path().join("proc");

    let desktop_only = detect_t3_at(&cx, &proc).await.expect("mac desktop");
    let row_unlinked = update_t3_with(
        &cx,
        &desktop_only,
        &proc,
        |_| async { false },
        |_| async { Err(Fault::generic()) },
        |_| async { true },
    )
    .await
    .to_value();
    assert_eq!(row_unlinked["status"], "current");

    write_script_launcher(&cx.host.home, &old_rt);
    let row_staged = update_t3_with(
        &cx,
        &desktop_only,
        &proc,
        |_| async { false },
        |_| async { Err(Fault::generic()) },
        |_| async { true },
    )
    .await
    .to_value();
    assert_eq!(row_staged["status"], "updated");
    assert_eq!(row_staged["messageCode"], "t3_updated");
    assert_eq!(row_staged["version"], STAGED_NEW);
    assert!(sys.runs().iter().any(|run| run.contains(&"update".into())));

    let root_standalone = tempfile::tempdir().expect("standalone");
    let home = root_standalone.path().join("home");
    let old_standalone = create_runtime(&home, STAGED_OLD);
    let _new_standalone = create_runtime(&home, STAGED_NEW);
    write_script_launcher(&home, &old_standalone);
    let sys_standalone = staged_mock_system(STAGED_NEW, None, Some(STAGED_OLD));
    let cx_standalone = context_with_arch(
        root_standalone.path(),
        Platform::Mac,
        "aarch64",
        sys_standalone,
    );
    let probe = VersionProbe {
        main_pid: None,
        launcher_version: Some(STAGED_OLD.into()),
    };
    let dashboard = crate::apps::packages::t3_at(&cx_standalone.host, &probe, &proc)
        .await
        .expect("mac standalone dashboard");
    let install = detect_t3_at(&cx_standalone, &proc)
        .await
        .expect("mac standalone updater");
    assert_eq!(dashboard.version.as_deref(), Some(STAGED_OLD));
    assert_eq!(install.version.as_deref(), Some(STAGED_OLD));
}

#[cfg(unix)]
#[test]
fn unix_script_launcher_prune_runtimes_keeps_script_launcher_target_and_never_deletes_downloaded_newer_build()
 {
    let root = tempfile::tempdir().expect("root");
    let home = root.path().join("home");
    let older = create_runtime(&home, &named(2600));
    let script_target = create_runtime(&home, &named(2700));
    let _rollback = create_runtime(&home, &named(2750));
    let _active = create_runtime(&home, &named(2800));
    let newer = create_runtime(&home, &named(2900));
    write_service_state_v4(&home, &named(2800), &named(2750), &named(2800), "committed");
    write_script_launcher(&home, &script_target);
    let proc = create_fake_proc(root.path(), &[]);
    let deleted = prune_runtimes(&home, &proc);
    assert_eq!(deleted, vec![named(2600)]);
    assert!(!older.parent().expect("older").exists());
    assert!(script_target.is_file());
    assert!(newer.is_file());
}
