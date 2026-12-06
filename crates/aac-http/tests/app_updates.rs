//! Exercise the public job-owner API over the real L5 client with a closed SSH recorder.
use aac_http::app_updates::AppUpdates;
#[cfg(unix)]
use serde_json::Value;
use serde_json::json;
use std::{fs, time::Duration};
#[cfg(unix)]
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};

#[cfg(unix)]
const SOURCE: &str = include_str!("../../../tests/spec/agent/app-update-transport-fixture.py");
#[cfg(unix)]
fn host_alias(machine: &str) -> &'static str {
    if machine == "ubuntu" {
        return "ubuntu";
    }
    aac_status::computers::registry()[machine]["sshAlias"]
        .as_str()
        .unwrap_or("ubuntu")
}

#[cfg(unix)]
fn hosts() -> [(&'static str, &'static str); 7] {
    [
        "ubuntu", "mac", "windows", "nas1", "alexis", "odroid", "1070ti",
    ]
    .map(|machine| (machine, host_alias(machine)))
}

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "the fixture is a Linux-hosted dashboard; elsewhere that OS's own computer is the dashboard's (vm-ssh placement), so its aliased Mac is no longer remote"
)]
#[cfg(unix)]
fn fixture_transport_and_service_api() {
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
    let child = Command::new(std::env::current_exe().expect("test bin"))
        .args([
            "--exact",
            "service_fixture_child",
            "--nocapture",
            "--ignored",
        ])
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
        .env("AAC_TEST_UPDATE_SERVICE_ROOT", &root)
        .output()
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
        stdout.contains("test service_fixture_child ... ok"),
        "the child did not run its test: {stdout}"
    );
    assert!(
        stdout.contains("test result: ok. 1 passed"),
        "the isolated service case did not run and pass:\n{stdout}"
    );
    let hash = aac_core::sha256_hex(root.join("run/agent-ssh").as_os_str().as_encoded_bytes());
    let uid = fs::metadata(&root)
        .map(|meta| {
            use std::os::unix::fs::MetadataExt;
            meta.uid()
        })
        .expect("fixture uid");
    let control = PathBuf::from(format!("/tmp/aac-{uid}-{}", &hash[..8]));
    if control.is_dir() {
        fs::remove_dir(control).expect("only the fixture control directory");
    }
}

#[cfg(unix)]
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

#[tokio::test]
#[ignore = "driven by fixture_transport_and_service_api, which exports AAC_TEST_UPDATE_SERVICE_ROOT; on its own there is no fixture tree"]
#[cfg(unix)]
async fn service_fixture_child() {
    let root = std::env::var_os("AAC_TEST_UPDATE_SERVICE_ROOT")
        .map(PathBuf::from)
        .expect(
            "AAC_TEST_UPDATE_SERVICE_ROOT must be set: this case is a child of the service run",
        );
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
    while !trace(&root, host_alias("windows"))
        .iter()
        .any(|row| row["stage"] == "connecting")
    {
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
    acp_follow_up(&root, &owner).await;
    retry_failed_rows(&root, &owner).await;
    old_agent_after_admission(&root, &owner).await;
    release_76_agent_never_reaches_cursor_cli(&root, &owner).await;
    release_76_retained_failure_keeps_the_grok_result(&root, &owner).await;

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

#[cfg(unix)]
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

#[cfg(unix)]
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

#[cfg(unix)]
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
    "antigravity-acp",
];

#[cfg(unix)]
fn requests(root: &Path, host: &str) -> Vec<Value> {
    fs::read_to_string(root.join(format!("requests-{host}.jsonl")))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).expect("recorded request"))
        .collect()
}

#[cfg(unix)]
fn scope_of(request: &Value) -> Vec<&str> {
    request["apps"]
        .as_array()
        .expect("an explicit scope")
        .iter()
        .map(|app| app.as_str().expect("app id"))
        .collect()
}

#[cfg(unix)]
async fn release_76_agent_never_reaches_cursor_cli(
    root: &Path,
    owner: &std::sync::Arc<AppUpdates>,
) {
    let earlier = requests(root, "ubuntu").len();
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
        if row["appId"] == "grok-build" {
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
        json!({"ubuntu":["zcode","grok-build"]})
    );
    let done = until(owner, |job| job["state"] == "failed").await;
    let rows = done["results"].as_array().expect("retry rows");
    assert_eq!(rows.len(), 2);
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
    let sent = requests(root, "ubuntu");
    let sent = &sent[earlier..];
    for request in sent {
        println!("RELEASE 76 OUTBOUND {request}");
    }
    let retained: Vec<&str> = CATALOG
        .into_iter()
        .filter(|app| *app != "grok-build")
        .collect();
    assert_eq!(
        sent.iter().map(scope_of).collect::<Vec<_>>(),
        [
            CATALOG.to_vec(),
            retained,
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
        2
    );
    fs::remove_file(marker).expect("restore the fixture agent");
}

#[cfg(unix)]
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
            if row["appId"] == "grok-build" {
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

#[cfg(unix)]
fn no_request_ever_names_cursor_cli(root: &Path) {
    for (machine, alias) in hosts() {
        let sent = requests(root, alias);
        assert!(!sent.is_empty(), "{machine} was asked");
        for request in sent {
            if request["action"] == "prepare-update" {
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

#[cfg(unix)]
async fn acp_follow_up(root: &Path, owner: &std::sync::Arc<AppUpdates>) {
    fs::remove_file(root.join("old-windows-agent")).expect("restore fixture agent");
    fs::write(root.join("defer-acp"), "").expect("defer Linux ACP rows");
    assert_eq!(owner.start().await.status, 202);
    let done = until(owner, |job| job["state"] == "completed").await;
    for (machine, alias) in hosts() {
        let linux = matches!(machine, "ubuntu" | "nas1" | "odroid" | "1070ti");
        let row = acp_row(&done, machine);
        assert_eq!(
            row["status"],
            if linux { "updated" } else { "not_installed" }
        );
        assert_eq!(
            trace(root, alias)
                .iter()
                .filter(|row| row["stage"] == "acp-follow-up")
                .count(),
            usize::from(linux)
        );
    }
    assert_eq!(done["results"].as_array().expect("complete rows").len(), 84);

    fs::write(root.join("invalid-acp"), "").expect("invalid follow-up fixtures");
    assert_eq!(owner.start().await.status, 202);
    let done = until(owner, |job| job["state"] == "failed").await;
    assert_eq!(acp_row(&done, "ubuntu")["status"], "failed");
    for host in ["nas1", "odroid"] {
        assert_eq!(acp_row(&done, host)["status"], "unknown");
    }
    assert_ne!(
        acp_row(&done, "nas1")["message"],
        acp_row(&done, "odroid")["message"]
    );
    assert!(!done.to_string().contains("PRIVATE_SENTINEL"));
    fs::remove_file(root.join("invalid-acp")).expect("restore valid fixture");

    fs::write(root.join("hold-acp"), "").expect("hold follow-up until cancel");
    assert_eq!(owner.start().await.status, 202);
    until(owner, |job| {
        job["state"] == "running"
            && job["hosts"]["ubuntu"]["state"] == "done"
            && trace(root, "ubuntu")
                .iter()
                .filter(|row| row["stage"] == "acp-follow-up")
                .count()
                == 3
    })
    .await;
    assert_eq!(owner.cancel().await.status, 202);
    let done = until(owner, |job| job["state"] == "completed").await;
    assert_eq!(done["cancelRequested"], true);
    for host in ["ubuntu", "nas1", "odroid", "1070ti"] {
        assert_eq!(acp_row(&done, host)["status"], "skipped");
    }
    fs::remove_file(root.join("defer-acp")).expect("reset follow-up fixture");
}

#[cfg(unix)]
fn acp_row<'a>(job: &'a Value, machine: &str) -> &'a Value {
    job["results"]
        .as_array()
        .expect("job results")
        .iter()
        .find(|row| row["platform"] == machine && row["appId"] == "antigravity-acp")
        .expect("host ACP row")
}

#[cfg(unix)]
fn trace(root: &Path, host: &str) -> Vec<Value> {
    fs::read_to_string(root.join(format!("trace-{host}.jsonl")))
        .expect("fixture trace")
        .lines()
        .map(|s| serde_json::from_str(s).expect("trace row"))
        .collect()
}

#[cfg(unix)]
async fn until(owner: &AppUpdates, check: impl Fn(&Value) -> bool) -> Value {
    loop {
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
    let published = if cfg!(windows) {
        std::time::SystemTime::now() - Duration::from_secs(1)
    } else {
        std::time::UNIX_EPOCH
    };
    file.set_times(fs::FileTimes::new().set_modified(published))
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
    let response = tokio::time::timeout(Duration::from_secs(5), owner.status())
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
