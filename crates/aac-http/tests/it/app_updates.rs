//! Exercise the public job-owner API over the real L5 client with a closed SSH recorder.
use aac_http::app_updates::AppUpdates;
#[cfg(target_os = "linux")]
use serde_json::Value;
use serde_json::json;
use std::{fs, time::Duration};
#[cfg(target_os = "linux")]
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Stdio,
};

#[cfg(target_os = "linux")]
const SOURCE: &str = include_str!("../../../../tests/spec/agent/app-update-transport-fixture.py");
#[cfg(target_os = "linux")]
fn host_alias(machine: &str) -> &'static str {
    if machine == "ubuntu" {
        return "ubuntu";
    }
    aac_status::computers::registry()[machine]["sshAlias"]
        .as_str()
        .unwrap_or("ubuntu")
}

#[cfg(target_os = "linux")]
fn hosts() -> [(&'static str, &'static str); 7] {
    [
        "ubuntu", "mac", "windows", "nas1", "alexis", "odroid", "1070ti",
    ]
    .map(|machine| (machine, host_alias(machine)))
}

#[tokio::test]
#[cfg(target_os = "linux")]
async fn fixture_transport_and_service_api() {
    if let Some(root) = std::env::var_os("AAC_TEST_UPDATE_SERVICE_ROOT") {
        service_fixture(PathBuf::from(root)).await;
        return;
    }
    run_transport_fixture("fixture_transport_and_service_api").await;
}

#[tokio::test]
#[cfg(target_os = "linux")]
async fn busy_capability_probe_preserves_transport_outcome() {
    if let Some(root) = std::env::var_os("AAC_TEST_UPDATE_SERVICE_ROOT") {
        capability_probe_fixture(
            PathBuf::from(root),
            "busy",
            "failed",
            "Another app update is already running on this computer.",
        )
        .await;
        return;
    }
    run_transport_fixture("busy_capability_probe_preserves_transport_outcome").await;
}

#[tokio::test]
#[cfg(target_os = "linux")]
async fn timed_out_capability_probe_preserves_transport_outcome() {
    if let Some(root) = std::env::var_os("AAC_TEST_UPDATE_SERVICE_ROOT") {
        capability_probe_fixture(
            PathBuf::from(root),
            "timeout",
            "unknown",
            "Timed out: this computer did not finish in time.",
        )
        .await;
        return;
    }
    run_transport_fixture("timed_out_capability_probe_preserves_transport_outcome").await;
}

#[tokio::test]
#[cfg(target_os = "linux")]
async fn flagless_capability_uses_the_old_agent_outcome() {
    assert_old_agent_capability("flagless_capability_uses_the_old_agent_outcome", "flagless").await;
}

#[tokio::test]
#[cfg(target_os = "linux")]
async fn explicit_false_capability_uses_the_old_agent_outcome() {
    assert_old_agent_capability(
        "explicit_false_capability_uses_the_old_agent_outcome",
        "explicit-false",
    )
    .await;
}

#[cfg(target_os = "linux")]
async fn assert_old_agent_capability(test: &str, reply: &str) {
    let Some(root) = std::env::var_os("AAC_TEST_UPDATE_SERVICE_ROOT").map(PathBuf::from) else {
        run_transport_fixture(test).await;
        return;
    };
    seed_windows_cli_retry(&root);
    let alias = host_alias("windows");
    fs::write(root.join(format!("capabilities-{alias}")), reply).expect("old agent reply");
    let result = cli_only_retry(&root).await;
    let probes = trace(&root, alias)
        .iter()
        .filter(|row| row["stage"] == "capabilities")
        .count();
    assert_eq!(
        (
            probes,
            result["status"].as_str(),
            result["message"].as_str()
        ),
        (
            1,
            Some("failed"),
            Some("This computer's AAC agent needs an update before Update apps can run here."),
        )
    );
    assert_eq!(result["updateAttempted"], false);
    assert!(requests(&root, alias).is_empty());
}

#[tokio::test]
#[cfg(target_os = "linux")]
async fn cli_only_capability_retry_reports_agent_setup_and_timeout() {
    let Some(root) = std::env::var_os("AAC_TEST_UPDATE_SERVICE_ROOT").map(PathBuf::from) else {
        run_transport_fixture("cli_only_capability_retry_reports_agent_setup_and_timeout").await;
        return;
    };
    seed_windows_cli_retry(&root);
    let missing = root.join("missing-windows-agent");
    fs::write(&missing, "").expect("missing pinned Windows agent");
    let result = cli_only_retry(&root).await;
    assert_eq!(result["status"], "failed");
    assert_eq!(
        result["message"],
        "This computer's AAC agent needs setup before Update apps can run here."
    );
    assert_eq!(result["updateAttempted"], false);
    fs::remove_file(missing).expect("restore the pinned agent");

    let _hold = CapabilityConnectionHold::new(&root);
    let result = cli_only_retry(&root).await;
    assert_eq!(result["status"], "unknown");
    assert_eq!(
        result["message"],
        "Timed out: this computer did not finish in time."
    );
    assert_eq!(result["updateAttempted"], false);
    assert!(requests(&root, host_alias("windows")).is_empty());
}

#[tokio::test]
#[cfg(target_os = "linux")]
async fn a_full_sweep_accepts_the_guard_after_an_8_second_stall() {
    let Some(root) = std::env::var_os("AAC_TEST_UPDATE_SERVICE_ROOT").map(PathBuf::from) else {
        run_transport_fixture("a_full_sweep_accepts_the_guard_after_an_8_second_stall").await;
        return;
    };
    let hold = CapabilityConnectionHold::new(&root);
    let owner = AppUpdates::new(root.clone());
    assert_eq!(owner.start().await.status, 202);
    let alias = host_alias("windows");
    let connection = root.join(format!("trace-{alias}.jsonl"));
    tokio::time::timeout(Duration::from_secs(15), async {
        while !fs::read_to_string(&connection)
            .is_ok_and(|rows| rows.contains("\"stage\":\"connecting\""))
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("first Windows capability attempt did not reach its held connection");
    tokio::time::sleep(Duration::from_millis(8600)).await;
    hold.release();
    let done = until_within(&owner, Duration::from_secs(30), |job| {
        job["state"] != "running"
    })
    .await;
    let rows = done["results"].as_array().expect("sweep rows");
    let result = |app: &str| {
        rows.iter()
            .find(|row| row["platform"] == "windows" && row["appId"] == app)
            .expect("Windows app row")
    };
    assert_eq!(result("omp")["status"], "not_installed");
    assert_eq!(result("antigravity-cli")["status"], "held");
    assert_eq!(
        requests(&root, alias)[0]["action"],
        "prepare-guarded-update"
    );
}

#[cfg(target_os = "linux")]
fn seed_windows_cli_retry(root: &Path) {
    let directory = root.join("app-updates");
    fs::create_dir(&directory).expect("fixture journal directory");
    let job = json!({"job":{
        "id":"10234567-0123-4123-8123-0123456789ab","state":"failed",
        "startedAt":"2026-11-25T10:00:00Z","finishedAt":"2026-11-25T10:01:00Z",
        "scope":{"windows":["antigravity-cli"]},"hosts":{"windows":{"state":"done"}},
        "expectedResults":1,"results":[{
            "appId":"antigravity-cli","platform":"windows","status":"failed",
            "message":"The update helper returned an unsupported result."
        }]
    }});
    fs::write(directory.join("dashboard-job.json"), job.to_string())
        .expect("seed Windows CLI-only retry");
}

#[cfg(target_os = "linux")]
async fn cli_only_retry(root: &Path) -> Value {
    let owner = AppUpdates::new(root.to_path_buf());
    let started = owner.retry().await;
    assert_eq!(started.status, 202, "{}", started.body);
    assert_eq!(
        started.body["job"]["scope"],
        json!({"windows":["antigravity-cli"]})
    );
    let job = until_within(&owner, Duration::from_secs(30), |job| {
        job["state"] != "running"
    })
    .await;
    let rows = job["results"].as_array().expect("CLI-only retry rows");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["appId"], "antigravity-cli");
    rows[0].clone()
}

#[cfg(target_os = "linux")]
struct CapabilityConnectionHold(PathBuf);

#[cfg(target_os = "linux")]
impl CapabilityConnectionHold {
    fn new(root: &Path) -> Self {
        let guard = Self(root.join("release-windows-connection"));
        fs::write(root.join("hold-windows-connection"), "")
            .expect("hold the Windows fixture connection");
        guard
    }

    fn release(&self) {
        fs::write(&self.0, "").expect("release the Windows fixture connection");
    }
}

#[cfg(target_os = "linux")]
impl Drop for CapabilityConnectionHold {
    fn drop(&mut self) {
        let _ = fs::write(&self.0, "");
    }
}

#[cfg(target_os = "linux")]
fn test_path(test: &str) -> String {
    let module = module_path!();
    let prefix = module.rsplit("::").next().unwrap_or(module);
    format!("{prefix}::{test}")
}

#[cfg(target_os = "linux")]
async fn run_transport_fixture(test: &str) {
    let test = test_path(test);
    let dir = tempfile::tempdir().expect("fixture root");
    let root = dir.path().canonicalize().expect("canonical fixture root");
    let bin = root.join("worker");
    let run = root.join("run");
    fs::create_dir(&run).expect("private boot run directory");
    fs::set_permissions(&run, fs::Permissions::from_mode(0o700)).expect("private boot directory");
    for path in [&bin, &root.join("ssh")] {
        aac_test_support::write_executable(path, SOURCE, 0o700).expect("fixture command");
    }
    fs::write(
        root.join("fixture-computers.json"),
        aac_status::computers::registry().to_string(),
    )
    .expect("fixture computer registry");
    let artifact = aac_core::sha256_hex(SOURCE.as_bytes());
    let catalog = json!({"artifacts":[
        {"file":bin,"target":"x86_64-unknown-linux-gnu","version":"0.1.0","sha256":artifact},
        {"file":bin,"target":"aarch64-apple-darwin","version":"0.1.0","sha256":artifact},
        {"file":bin,"target":"x86_64-pc-windows-msvc","version":"0.1.0","sha256":artifact}
    ]});
    fs::write(root.join("catalog.json"), catalog.to_string()).expect("fixture catalog");
    fs::write(
        root.join("config.yaml"),
        json!({
            "agentTransport":"on","agentTransportSsh":{
                "identityFile":root.join("fixture-private-key"),
                "knownHostsFile":root.join("fixture-known-hosts")
            }
        })
        .to_string(),
    )
    .expect("fixture config");
    fs::write(root.join("fixture-private-key"), "fixture").expect("fixture key");
    fs::write(root.join("fixture-known-hosts"), "fixture").expect("fixture pin");
    let cwd = package(&root);
    let path = std::env::join_paths([
        root.clone(),
        PathBuf::from("/usr/bin"),
        PathBuf::from("/bin"),
    ])
    .expect("fixture PATH");
    let _control = FixtureControl::new(&run);
    let mut command = tokio::process::Command::new(std::env::current_exe().expect("test bin"));
    command
        .kill_on_drop(true)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .args(["--exact", test.as_str(), "--nocapture"])
        .env_clear()
        .env("PATH", path)
        .env("HOME", &root)
        .env("CCS_HOME", &root)
        .env("AAC_AGENT_PACKAGE_ROOT", cwd)
        .env("AAC_AGENT_IDENTITY_FILE", root.join("fixture-private-key"))
        .env(
            "AAC_AGENT_KNOWN_HOSTS_FILE",
            root.join("fixture-known-hosts"),
        )
        .env("AAC_AGENT_CATALOG", root.join("catalog.json"))
        .env("AAC_TEST_UPDATE_SERVICE_ROOT", &root);
    let child = tokio::time::timeout(Duration::from_secs(120), command.output())
        .await
        .expect("isolated update service exceeded its fixture deadline")
        .expect("run isolated test service");
    let stdout = String::from_utf8_lossy(&child.stdout).into_owned();
    print!("{stdout}");
    if !child.status.success() {
        let errors = fs::read_to_string(root.join("fixture-errors")).unwrap_or_default();
        eprintln!("{errors}");
    }
    let ran = String::from_utf8_lossy(&child.stdout);
    assert!(
        child.status.success() && ran.contains("test result: ok. 1 passed"),
        "the isolated service case did not run and pass:\n{ran}\n{}",
        String::from_utf8_lossy(&child.stderr)
    );
    assert!(
        stdout.contains(&format!("test {test} ... ok")),
        "the child did not run its test: {stdout}"
    );
    assert!(
        stdout.contains("test result: ok. 1 passed"),
        "the isolated service case did not run and pass:\n{stdout}"
    );
}

#[cfg(target_os = "linux")]
async fn capability_probe_fixture(root: PathBuf, mode: &str, status: &str, message: &str) {
    let (blocked, recovered) = ("ubuntu", "mac");
    for (host, behavior) in [
        (blocked, mode.to_owned()),
        (recovered, format!("{mode}-once")),
    ] {
        fs::write(
            root.join(format!("capabilities-{}", host_alias(host))),
            behavior,
        )
        .expect("select the fixture capability failure");
    }
    let owner = AppUpdates::new(root.clone());
    assert_eq!(owner.start().await.status, 202);
    let done = until_within(&owner, Duration::from_secs(30), |job| {
        matches!(job["state"].as_str(), Some("completed" | "failed"))
    })
    .await;
    let rows = done["results"].as_array().expect("terminal rows");
    let row = |host: &str, app: &str| {
        rows.iter()
            .find(|row| row["platform"] == host && row["appId"] == app)
            .expect("fixture result")
    };
    let failed = row(blocked, "antigravity-cli");
    assert_eq!(
        failed["message"], message,
        "persistent {mode} must not become an agent-update result"
    );
    assert_eq!(failed["status"], status);
    assert_eq!(failed["updateAttempted"], false);
    assert_eq!(row(blocked, "omp")["status"], "not_installed");
    assert_eq!(row(recovered, "antigravity-cli")["status"], "held");
    for (host, cli_allowed) in [(blocked, false), (recovered, true)] {
        let alias = host_alias(host);
        assert_eq!(
            trace(&root, alias)
                .iter()
                .filter(|row| row["stage"] == "capabilities")
                .count(),
            2
        );
        let sent = requests(&root, alias);
        assert_eq!(sent.len(), 1);
        assert_eq!(scope_of(&sent[0]).contains(&"antigravity-cli"), cli_allowed);
        assert_eq!(
            sent[0]["action"],
            if cli_allowed {
                "prepare-guarded-update"
            } else {
                "prepare-update"
            }
        );
    }
}

#[cfg(target_os = "linux")]
struct FixtureControl(PathBuf);

#[cfg(target_os = "linux")]
impl FixtureControl {
    fn new(run: &Path) -> Self {
        use std::os::unix::fs::MetadataExt as _;
        let hash = aac_core::sha256_hex(run.join("agent-ssh").as_os_str().as_encoded_bytes());
        let uid = fs::metadata(run).expect("fixture run directory").uid();
        Self(PathBuf::from(format!("/tmp/aac-{uid}-{}", &hash[..8])))
    }
}

#[cfg(target_os = "linux")]
impl Drop for FixtureControl {
    fn drop(&mut self) {
        if self.0.is_dir() {
            let _ = fs::remove_dir(&self.0);
        }
    }
}

#[cfg(target_os = "linux")]
fn package(root: &Path) -> PathBuf {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let package = root.join("package");
    fs::create_dir_all(package.join("web-dashboard/public")).expect("package table folder");
    fs::copy(
        repo.join("web-dashboard/public/computers.json"),
        package.join("web-dashboard/public/computers.json"),
    )
    .expect("package computer table");
    package
}

#[cfg(target_os = "linux")]
async fn service_fixture(root: PathBuf) {
    let owner = AppUpdates::new(root.clone());
    assert_eq!(owner.status().await.body, json!({"job":null}));
    assert_eq!(owner.cancel().await.status, 200);
    let start = owner.start().await;
    assert_eq!(start.status, 202, "{}", start.body);
    assert_eq!(start.body["job"]["expectedResults"], 84);
    let done = until(&owner, |job| job["state"] == "completed").await;
    let rows = done["results"].as_array().expect("job rows");
    assert_eq!(rows.len(), 84);
    for (status, expected) in [
        ("updated", hosts().len()),
        ("held", hosts().len()),
        ("action_required", hosts().len()),
        ("not_installed", 9 * hosts().len()),
    ] {
        assert_eq!(
            rows.iter().filter(|r| r["status"] == status).count(),
            expected
        );
    }
    let fresh = AppUpdates::new(root.clone());
    assert_eq!(fresh.status().await.body["job"], done);
    for (id, host) in hosts() {
        let events = trace(&root, host);
        assert_eq!(
            events.iter().filter(|v| v["stage"] == "probe").count(),
            1,
            "L5 {host}: {events:?}"
        );
        assert_eq!(events.iter().filter(|v| v["stage"] == "update").count(), 1);
        if id != "ubuntu" {
            assert!(
                events
                    .iter()
                    .any(|v| v["stage"] == "run" && v["warm"] == true),
                "pooled run {host}"
            );
        }
    }

    fs::write(root.join("hold"), "fixture").expect("hold fixture workers");
    assert_eq!(owner.start().await.status, 202);
    assert_eq!(owner.start().await.status, 409);
    assert_eq!(fresh.cancel().await.status, 409, "other job owner's cancel");
    until(&owner, |job| {
        hosts()
            .iter()
            .all(|(id, _)| job["hosts"][id]["phase"] == "downloading")
    })
    .await;
    let cancel = owner.cancel().await;
    assert_eq!(cancel.status, 202);
    assert_eq!(cancel.body["cancelling"], true);
    let done = until(&owner, |job| job["state"] == "completed").await;
    assert_eq!(done["cancelRequested"], true);
    assert_eq!(
        done["results"]
            .as_array()
            .expect("complete rows")
            .iter()
            .filter(|v| v["status"] == "skipped")
            .count(),
        hosts().len()
    );
    assert_eq!(owner.cancel().await.status, 200);
    for (_, host) in hosts() {
        let trace = trace(&root, host);
        assert!(
            trace
                .iter()
                .any(|v| v["stage"] == "cancel" && v["warm"] == true),
            "cancel not sent to {host}"
        );
        assert_eq!(
            trace.iter().filter(|v| v["stage"] == "probe").count(),
            1,
            "the next job and cancel should reuse the validated agent on {host}"
        );
    }
    fs::write(root.join("hold-windows-connection"), "fixture").expect("hold Windows SSH");
    assert_eq!(owner.start().await.status, 202);
    let connection_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    while !trace(&root, host_alias("windows"))
        .iter()
        .any(|row| row["stage"] == "connecting")
    {
        assert!(
            tokio::time::Instant::now() < connection_deadline,
            "Windows fixture never reached its held connection"
        );
        let state = owner.status().await.body["job"]["state"].clone();
        assert_eq!(
            state, "running",
            "the job ended before the Windows run channel reached the held connection"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(owner.cancel().await.status, 202);
    fs::write(root.join("release-windows-connection"), "fixture").expect("release Windows SSH");
    let done = until(&owner, |job| job["state"] == "completed").await;
    assert_eq!(
        trace(&root, host_alias("windows"))
            .iter()
            .filter(|row| row["stage"] == "update")
            .count(),
        2,
        "the cancelled job must never reach Windows update admission"
    );
    assert_eq!(
        done["results"]
            .as_array()
            .expect("complete rows")
            .iter()
            .filter(|row| {
                row["platform"] == "windows"
                    && row["status"] == "skipped"
                    && row["updateAttempted"] == false
            })
            .count(),
        12
    );
    fs::remove_file(root.join("hold")).expect("stop holding capable hosts");
    fs::write(root.join("old-windows-agent"), "fixture").expect("select old agent refusal");
    assert_eq!(owner.start().await.status, 202);
    let done = until(&owner, |job| job["state"] == "failed").await;
    let results = done["results"]
        .as_array()
        .expect("complete mixed-version rows");
    let windows = results
        .iter()
        .filter(|row| row["platform"] == "windows")
        .collect::<Vec<_>>();
    assert_eq!(windows.len(), 12);
    for row in windows {
        assert_eq!(
            row["message"],
            "This computer's AAC agent needs an update before Update apps can run here."
        );
        assert_eq!(row["status"], "failed");
        assert_eq!(row["updateAttempted"], false);
    }
    assert!(
        results
            .iter()
            .any(|row| row["platform"] == "alexis" && row["status"] == "updated")
    );
    let windows_trace = trace(&root, host_alias("windows"));
    assert_eq!(
        windows_trace
            .iter()
            .filter(|row| row["stage"] == "legacy-refusal")
            .count(),
        1
    );
    assert_eq!(
        windows_trace
            .iter()
            .filter(|row| row["stage"] == "update")
            .count(),
        2
    );
    fs::remove_file(root.join("old-windows-agent")).expect("restore fixture agent");
    mixed_releases_wait_for_the_antigravity_cli_guard(&root, &owner).await;
    old_agents_return_archived_acp_rows(&root, &owner).await;
    retry_failed_rows(&root, &owner).await;
    old_agent_after_admission(&root, &owner).await;
    release_76_agent_never_reaches_cursor_cli(&root, &owner).await;
    release_76_retained_failure_keeps_the_grok_result(&root, &owner).await;
    release_77_agent_keeps_grok_build_and_owes_only_mistral_vibe(&root, &owner).await;

    let mut catalog = serde_json::from_slice::<Value>(
        &fs::read(root.join("catalog.json")).expect("fixture catalog"),
    )
    .expect("catalog JSON");
    catalog["artifacts"]
        .as_array_mut()
        .expect("pins")
        .retain(|pin| pin["target"] != "aarch64-apple-darwin");
    fs::write(root.join("catalog.json"), catalog.to_string()).expect("catalog without Mac");
    fs::write(root.join("missing-windows-agent"), "fixture")
        .expect("missing installed Windows agent");
    let hosts = [
        ("mac", host_alias("mac")),
        ("windows", host_alias("windows")),
    ]
    .map(|(platform, host)| {
        (
            platform,
            host,
            trace(&root, host)
                .iter()
                .filter(|row| row["stage"] == "update")
                .count(),
        )
    });
    let owner = AppUpdates::new(root.clone());
    assert_eq!(owner.start().await.status, 202);
    let done = until(&owner, |job| job["state"] == "failed").await;
    let results = done["results"]
        .as_array()
        .expect("complete setup-required rows");
    for (platform, host, earlier_updates) in hosts {
        let affected = results
            .iter()
            .filter(|row| row["platform"] == platform)
            .collect::<Vec<_>>();
        assert_eq!(affected.len(), 12);
        for row in affected {
            assert_eq!(
                row["message"],
                "This computer's AAC agent needs setup before Update apps can run here."
            );
            assert_eq!(row["status"], "failed");
            assert_eq!(row["updateAttempted"], false);
        }
        assert_eq!(
            trace(&root, host)
                .iter()
                .filter(|row| row["stage"] == "update")
                .count(),
            earlier_updates
        );
    }
    assert!(
        results
            .iter()
            .any(|row| row["platform"] == "alexis" && row["status"] == "updated")
    );
    no_request_ever_names_cursor_cli(&root);
}

#[cfg(target_os = "linux")]
async fn retry_failed_rows(root: &Path, owner: &std::sync::Arc<AppUpdates>) {
    fs::write(root.join("fail-apps"), "zcode\nantigravity-cli\n").expect("fail two apps");
    assert_eq!(owner.start().await.status, 202);
    let failed = until(owner, |job| job["state"] == "failed").await;
    let rows = failed["results"].as_array().expect("failed job rows");
    let retryable = rows
        .iter()
        .filter(|row| {
            matches!(
                row["status"].as_str(),
                Some("failed" | "restart_failed" | "unknown")
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(retryable.len(), 2, "two rows failed: {failed}");
    assert!(retryable.iter().all(|row| row["platform"] == "ubuntu"));
    let before = hosts()
        .into_iter()
        .map(|(machine, alias)| {
            (
                machine,
                trace(root, alias)
                    .iter()
                    .filter(|row| row["stage"] == "update")
                    .count(),
            )
        })
        .collect::<Vec<_>>();
    fs::remove_file(root.join("fail-apps")).expect("let the retry rows succeed");
    let retry = owner.retry().await;
    assert_eq!(retry.status, 202, "{}", retry.body);
    assert_eq!(retry.body["job"]["expectedResults"], 2);
    assert_eq!(
        retry.body["job"]["scope"],
        json!({"ubuntu":["antigravity-cli","zcode"]})
    );
    let done = until(owner, |job| job["state"] == "completed").await;
    let rows = done["results"].as_array().expect("retry rows");
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows.iter()
            .map(|row| row["appId"].as_str().expect("app id"))
            .collect::<Vec<_>>(),
        ["antigravity-cli", "zcode"]
    );
    assert!(rows.iter().all(|row| row["platform"] == "ubuntu"));
    for (machine, count) in before {
        let updates = trace(root, host_alias(machine))
            .iter()
            .filter(|row| row["stage"] == "update")
            .count();
        if machine == "ubuntu" {
            assert_eq!(updates, count + 1, "the retry reached Ubuntu once");
        } else {
            assert_eq!(updates, count, "the retry never reached {machine}");
        }
    }
    let nothing = owner.retry().await;
    assert_eq!(nothing.status, 409);
    assert_eq!(nothing.body["error"], "There is nothing to retry.");
}

#[cfg(target_os = "linux")]
async fn old_agent_after_admission(root: &Path, owner: &std::sync::Arc<AppUpdates>) {
    fs::write(root.join("fail-apps"), "zcode\nantigravity-cli\n").expect("fail two apps");
    assert_eq!(owner.start().await.status, 202);
    until(owner, |job| job["state"] == "failed").await;
    fs::remove_file(root.join("fail-apps")).expect("let the retry rows be requested");
    let marker = root.join("old-agent-after-admission-ubuntu");
    fs::write(&marker, "").expect("select the post-admission refusal");
    let retry = owner.retry().await;
    assert_eq!(retry.status, 202, "{}", retry.body);
    assert_eq!(retry.body["job"]["expectedResults"], 2);
    let done = until(owner, |job| job["state"] == "failed").await;
    let rows = done["results"].as_array().expect("retry rows");
    assert_eq!(rows.len(), 2);
    for row in rows {
        assert_eq!(row["platform"], "ubuntu");
        assert_eq!(row["status"], "failed");
        assert_eq!(
            row["message"],
            "This computer's AAC agent needs an update before Update apps can run here."
        );
        assert_eq!(row["updateAttempted"], false);
    }
    assert!(
        trace(root, "ubuntu")
            .iter()
            .any(|row| row["stage"] == "old-agent-after-admission"),
        "the fixture admitted first, then refused"
    );
    fs::remove_file(marker).expect("restore the fixture agent");
}

#[cfg(target_os = "linux")]
const CATALOG: [&str; 12] = [
    "antigravity-cli",
    "muse-code",
    "omp",
    "codex-cli",
    "codex-desktop",
    "claude-code",
    "claude-desktop",
    "zcode",
    "t3-acp-adapters",
    "t3-code",
    "grok-build",
    "mistral-vibe",
];

#[cfg(target_os = "linux")]
fn requests(root: &Path, host: &str) -> Vec<Value> {
    fs::read_to_string(root.join(format!("requests-{host}.jsonl")))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).expect("recorded request"))
        .collect()
}

#[cfg(target_os = "linux")]
fn scope_of(request: &Value) -> Vec<&str> {
    request["apps"]
        .as_array()
        .expect("an explicit scope")
        .iter()
        .map(|app| app.as_str().expect("app id"))
        .collect()
}

#[cfg(target_os = "linux")]
async fn release_76_agent_never_reaches_cursor_cli(
    root: &Path,
    owner: &std::sync::Arc<AppUpdates>,
) {
    let earlier = requests(root, "ubuntu").len();
    let earlier_refusals = trace(root, "ubuntu")
        .iter()
        .filter(|row| row["stage"] == "release-76-refusal")
        .count();
    let marker = root.join("release-76-agent-ubuntu");
    fs::write(&marker, "").expect("select the release 76 agent");
    fs::write(root.join("fail-apps"), "zcode\n").expect("fail one retained app");
    assert_eq!(owner.start().await.status, 202);
    let done = until(owner, |job| job["state"] == "failed").await;
    let ubuntu: Vec<&Value> = done["results"]
        .as_array()
        .expect("fresh rows")
        .iter()
        .filter(|row| row["platform"] == "ubuntu")
        .collect();
    assert_eq!(ubuntu.len(), 12);
    for row in &ubuntu {
        if matches!(
            row["appId"].as_str(),
            Some("grok-build" | "mistral-vibe" | "antigravity-cli")
        ) {
            assert_eq!(row["status"], "failed");
            assert_eq!(
                row["message"],
                "This computer's AAC agent needs an update before Update apps can run here."
            );
            assert_eq!(row["updateAttempted"], false);
        } else if row["appId"] == "zcode" {
            assert_eq!(row["status"], "failed");
        } else {
            assert_ne!(row["status"], "failed", "{row}");
        }
    }
    fs::remove_file(root.join("fail-apps")).expect("let the retry succeed");
    let retry = owner.retry().await;
    assert_eq!(retry.status, 202, "{}", retry.body);
    assert_eq!(
        retry.body["job"]["scope"],
        json!({"ubuntu":["antigravity-cli","zcode","grok-build","mistral-vibe"]})
    );
    let done = until(owner, |job| job["state"] == "failed").await;
    let rows = done["results"].as_array().expect("retry rows");
    assert_eq!(rows.len(), 4);
    let zcode = rows
        .iter()
        .find(|row| row["appId"] == "zcode")
        .expect("zcode");
    assert_eq!(zcode["status"], "not_installed");
    let grok = rows
        .iter()
        .find(|row| row["appId"] == "grok-build")
        .expect("grok");
    assert_eq!(grok["status"], "failed");
    let vibe = rows
        .iter()
        .find(|row| row["appId"] == "mistral-vibe")
        .expect("vibe");
    assert_eq!(vibe["status"], "failed");
    assert_eq!(
        vibe["message"],
        "This computer's AAC agent needs an update before Update apps can run here."
    );
    let sent = requests(root, "ubuntu");
    let sent = &sent[earlier..];
    let wanted: Vec<&str> = CATALOG
        .into_iter()
        .filter(|app| *app != "antigravity-cli")
        .collect();
    let without_vibe: Vec<&str> = wanted
        .iter()
        .copied()
        .filter(|app| *app != "mistral-vibe")
        .collect();
    let retained: Vec<&str> = without_vibe
        .iter()
        .copied()
        .filter(|app| *app != "grok-build")
        .collect();
    assert_eq!(
        sent.iter().map(scope_of).collect::<Vec<_>>(),
        [
            wanted,
            without_vibe,
            retained,
            vec!["zcode", "grok-build", "mistral-vibe"],
            vec!["zcode", "grok-build"],
            vec!["zcode"],
        ]
    );
    for request in sent {
        let mut keys: Vec<&str> = request
            .as_object()
            .expect("arguments")
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(keys, ["action", "apps", "jobId", "platform"]);
        assert_eq!(request["action"], "prepare-update");
        assert_eq!(request["platform"], "ubuntu");
    }
    assert_eq!(
        trace(root, "ubuntu")
            .iter()
            .filter(|row| row["stage"] == "release-76-refusal")
            .count(),
        earlier_refusals + 4
    );
    fs::remove_file(marker).expect("restore the fixture agent");
}

#[cfg(target_os = "linux")]
async fn release_76_retained_failure_keeps_the_grok_result(
    root: &Path,
    owner: &std::sync::Arc<AppUpdates>,
) {
    let agent = root.join("release-76-agent-ubuntu");
    let failure = root.join("release-76-retained-ubuntu");
    fs::write(&agent, "").expect("select the release 76 agent");
    for (cause, status) in [("busy", "failed"), ("timeout", "unknown")] {
        fs::write(&failure, cause).expect("select the retained failure");
        assert_eq!(owner.start().await.status, 202);
        let done = until(owner, |job| job["state"] == "failed").await;
        let ubuntu: Vec<&Value> = done["results"]
            .as_array()
            .expect("rows")
            .iter()
            .filter(|row| row["platform"] == "ubuntu")
            .collect();
        assert_eq!(ubuntu.len(), 12, "{cause}");
        for row in ubuntu {
            if matches!(
                row["appId"].as_str(),
                Some("grok-build" | "mistral-vibe" | "antigravity-cli")
            ) {
                assert_eq!(row["status"], "failed", "{cause}: {row}");
                assert_eq!(
                    row["message"],
                    "This computer's AAC agent needs an update before Update apps can run here.",
                    "{cause}: {row}"
                );
            } else {
                assert_eq!(row["status"], status, "{cause}: {row}");
            }
        }
        assert_eq!(
            trace(root, "ubuntu")
                .iter()
                .filter(|row| row["stage"] == format!("release-76-retained-{cause}"))
                .count(),
            1,
            "{cause}"
        );
    }
    fs::remove_file(failure).expect("restore the retained call");
    fs::remove_file(agent).expect("restore the fixture agent");
}

#[cfg(target_os = "linux")]
async fn release_77_agent_keeps_grok_build_and_owes_only_mistral_vibe(
    root: &Path,
    owner: &std::sync::Arc<AppUpdates>,
) {
    let earlier = requests(root, "ubuntu").len();
    let marker = root.join("release-77-agent-ubuntu");
    fs::write(&marker, "").expect("select the release 77 agent");
    assert_eq!(owner.start().await.status, 202);
    let done = until(owner, |job| job["state"] == "failed").await;
    let ubuntu: Vec<&Value> = done["results"]
        .as_array()
        .expect("fresh rows")
        .iter()
        .filter(|row| row["platform"] == "ubuntu")
        .collect();
    assert_eq!(ubuntu.len(), 12);
    for row in &ubuntu {
        if row["appId"] == "mistral-vibe" {
            assert_eq!(row["status"], "failed");
            assert_eq!(
                row["message"],
                "This computer's AAC agent needs an update before Update apps can run here."
            );
            assert_eq!(row["updateAttempted"], false);
        } else {
            assert_ne!(
                row["message"],
                "This computer's AAC agent needs an update before Update apps can run here.",
                "{row}"
            );
        }
    }
    let grok = ubuntu
        .iter()
        .find(|row| row["appId"] == "grok-build")
        .expect("grok row");
    assert_eq!(grok["status"], "not_installed");
    let sent = requests(root, "ubuntu");
    let sent = &sent[earlier..];
    let wanted: Vec<&str> = CATALOG.into_iter().collect();
    let retained: Vec<&str> = wanted
        .iter()
        .copied()
        .filter(|app| *app != "mistral-vibe")
        .collect();
    assert_eq!(
        sent.iter().map(scope_of).collect::<Vec<_>>(),
        [wanted, retained]
    );
    assert_eq!(
        trace(root, "ubuntu")
            .iter()
            .filter(|row| row["stage"] == "release-77-refusal")
            .count(),
        1
    );
    fs::remove_file(marker).expect("restore the fixture agent");
}

#[cfg(target_os = "linux")]
fn no_request_ever_names_cursor_cli(root: &Path) {
    for (machine, alias) in hosts() {
        let sent = requests(root, alias);
        assert!(!sent.is_empty(), "{machine} was asked");
        for request in sent {
            if matches!(
                request["action"].as_str(),
                Some("prepare-update" | "prepare-guarded-update")
            ) {
                assert!(
                    !scope_of(&request).contains(&"cursor-cli"),
                    "{machine}: {request}"
                );
            }
        }
        assert!(
            trace(root, alias)
                .iter()
                .all(|row| row["stage"] != "cursor-dispatch"),
            "{machine} reached Cursor CLI"
        );
    }
}

#[cfg(target_os = "linux")]
async fn mixed_releases_wait_for_the_antigravity_cli_guard(
    root: &Path,
    owner: &std::sync::Arc<AppUpdates>,
) {
    let target_hosts = ["ubuntu", "mac", "windows"];
    for release in 76..=79 {
        let starts = target_hosts.map(|host| requests(root, host_alias(host)).len());
        for host in target_hosts {
            fs::write(
                root.join(format!("legacy-guard-{}", host_alias(host))),
                release.to_string(),
            )
            .expect("select the old agent");
        }
        assert_eq!(owner.start().await.status, 202);
        let done = until(owner, |job| {
            matches!(job["state"].as_str(), Some("completed" | "failed"))
        })
        .await;
        for (host, earlier) in target_hosts.into_iter().zip(starts) {
            let sent = requests(root, host_alias(host));
            assert!(
                sent[earlier..]
                    .iter()
                    .all(|request| !scope_of(request).contains(&"antigravity-cli")),
                "release {release} on {host} received the unguarded CLI update"
            );
            let rows = done["results"].as_array().expect("terminal rows");
            let cli = rows
                .iter()
                .find(|row| row["platform"] == host && row["appId"] == "antigravity-cli")
                .expect("CLI needs an agent update");
            assert_eq!(cli["status"], "failed");
            assert_eq!(cli["updateAttempted"], false);
            assert_eq!(
                cli["message"],
                "This computer's AAC agent needs an update before Update apps can run here."
            );
            assert!(rows.iter().any(|row| row["platform"] == host
                && row["appId"] == "omp"
                && row["status"] == "not_installed"));
            fs::remove_file(root.join(format!("legacy-guard-{}", host_alias(host))))
                .expect("restore the current agent");
        }
    }
    let retry = owner.retry().await;
    assert_eq!(retry.status, 202);
    let done = until(owner, |job| job["state"] == "completed").await;
    for host in target_hosts {
        assert!(
            done["results"]
                .as_array()
                .expect("terminal retry rows")
                .iter()
                .any(|row| row["platform"] == host
                    && row["appId"] == "antigravity-cli"
                    && row["status"] == "held")
        );
    }
}

#[cfg(target_os = "linux")]
async fn old_agents_return_archived_acp_rows(root: &Path, owner: &std::sync::Arc<AppUpdates>) {
    let marker = root.join("legacy-acp-result");
    fs::write(&marker, "").expect("select legacy results");
    assert_eq!(owner.start().await.status, 202);
    let done = until(owner, |job| job["state"] == "completed").await;
    let rows = done["results"].as_array().expect("completed rows");
    assert_eq!(done["expectedResults"], 84);
    assert_eq!(rows.len(), 84 + hosts().len());
    for (machine, alias) in hosts() {
        let row = rows
            .iter()
            .find(|row| row["platform"] == machine && row["appId"] == "antigravity-acp")
            .expect("archived agent result");
        assert_eq!(row["appLabel"], "Antigravity ACP (T3)");
        assert_eq!(row["legacy"], true);
        let (status, message) = match machine {
            "mac" => (
                "updated",
                "T3 installed and activated its newest Antigravity ACP runtime and refreshed its models. Existing sessions keep their version; new sessions use the update.",
            ),
            "windows" => (
                "failed",
                "T3 could not install Antigravity ACP. See the provider installation error in T3.",
            ),
            _ => ("action_required", "Update deferred."),
        };
        assert_eq!(row["status"], status);
        assert_eq!(row["message"], message);
        if message == "Update deferred." {
            assert!(row.get("diagnostics").is_none());
        }
        assert_eq!(
            rows.iter()
                .filter(|row| row["platform"] == machine && row["legacy"] != true)
                .count(),
            12
        );
        assert!(requests(root, alias).iter().all(|request| {
            request["action"] != "prepare-acp-follow-up"
                && !scope_of(request).contains(&"antigravity-acp")
        }));
    }
    let checkpoint: Value = serde_json::from_slice(
        &fs::read(root.join("app-updates/dashboard-job-expanded.json"))
            .expect("saved mixed-version job"),
    )
    .expect("saved journal JSON");
    let raw = checkpoint["release77"]["job"]["results"]
        .as_array()
        .expect("stored rows")
        .iter()
        .find(|row| row["platform"] == "ubuntu" && row["legacy"] == true)
        .expect("stored deferred result");
    assert_eq!(
        raw["message"],
        "T3 was updated in this run and its server restarts after this computer's other updates; Update apps then checks Antigravity ACP against the new T3 by itself."
    );
    assert_eq!(raw["diagnostics"]["cause"], "t3_restart_pending");
    let reloaded = AppUpdates::new(root.to_path_buf()).status().await.body;
    assert_eq!(reloaded["job"]["results"], done["results"]);
    assert_eq!(reloaded["job"]["expectedResults"], 84);
    assert_eq!(owner.retry().await.status, 409);
    fs::remove_file(marker).expect("restore current agents");
}

#[cfg(target_os = "linux")]
fn trace(root: &Path, host: &str) -> Vec<Value> {
    fs::read_to_string(root.join(format!("trace-{host}.jsonl")))
        .expect("fixture trace")
        .lines()
        .map(|s| serde_json::from_str(s).expect("trace row"))
        .collect()
}

#[cfg(target_os = "linux")]
async fn until(owner: &AppUpdates, check: impl Fn(&Value) -> bool) -> Value {
    until_within(owner, Duration::from_secs(20), check).await
}

#[cfg(target_os = "linux")]
async fn until_within(owner: &AppUpdates, cap: Duration, check: impl Fn(&Value) -> bool) -> Value {
    let deadline = tokio::time::Instant::now() + cap;
    loop {
        assert!(
            tokio::time::Instant::now() < deadline,
            "fixture job did not reach the requested state"
        );
        let job = owner.status().await.body["job"].clone();
        if check(&job) {
            return job;
        }
        if job["state"] == "failed" {
            let rows: Vec<_> = job["results"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|row| row["status"] == "unknown" && row["appId"] == "codex-desktop")
                .map(|row| row["platform"].as_str())
                .collect();
            panic!("fixture job failed with unavailable hosts {rows:?}");
        }
        assert_eq!(
            job["state"], "running",
            "the fixture job ended before the awaited phase"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn a_foreign_writer_lease_does_not_hide_saved_results() {
    let dir = tempfile::tempdir().expect("fixture root");
    let updates = dir.path().join("app-updates");
    fs::create_dir(&updates).expect("journal directory");
    let marker = updates.join("dashboard-update.lock");
    let mut file = fs::File::create(&marker).expect("marker");
    let foreign_pid = if cfg!(windows) { 4 } else { 1 };
    serde_json::to_writer(&mut file, &json!({"pid":foreign_pid,"identity":null}))
        .expect("legacy writer marker");
    file.set_times(fs::FileTimes::new().set_modified(std::time::UNIX_EPOCH))
        .expect("marker time");
    drop(file);
    let job_id = "10234567-0123-4123-8123-0123456789ab";
    let journal = json!({"job":{
        "id":job_id,
        "state":"running",
        "startedAt":chrono::Utc::now().to_rfc3339(),
        "scope":{"ubuntu":["omp", "zcode"]},
        "hosts":{"ubuntu":{"state":"waiting"}},
        "expectedResults":2,
        "results":[{
            "appId":"omp","platform":"ubuntu","status":"current",
            "message":"Already current; its processes were left running."
        }]
    }});
    fs::write(
        updates.join("dashboard-job.json"),
        serde_json::to_vec(&journal).expect("job"),
    )
    .expect("running checkpoint");

    let owner = AppUpdates::new(dir.path().to_path_buf());
    let response = tokio::time::timeout(Duration::from_secs(30), owner.status())
        .await
        .expect("status read must finish without starting a worker");
    assert_eq!(response.status, 200);
    let job = &response.body["job"];
    assert_eq!(job["id"], job_id);
    assert_eq!(job["state"], "failed");
    let rows = job["results"].as_array().expect("result rows");
    let status =
        |app: &str| rows.iter().find(|row| row["appId"] == app).expect("result")["status"].as_str();
    assert_eq!(status("omp"), Some("current"));
    assert_eq!(status("zcode"), Some("unknown"));
}
