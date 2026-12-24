//! App-update wire, cancel and on-disk recovery gates with fixture installers.
//!
//! The fixture installers are a default-off feature, so this target needs
//! `cargo test -p aac-agent --features parity-fixtures`; without the flag it
//! compiles to zero tests. CI runs that command ("Test the agent's parity
//! fixtures") beside the plain workspace run.
#![cfg(feature = "parity-fixtures")]

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use aac_protocol::Event;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdout, Command};

const JOB: &str = "cdc2d248a04f48a894be80bd777d866d";
const RETRY: &str = "b6327c4b522c448db5ba2a4c6964d1b0";

fn temp_root() -> TempDir {
    #[cfg(unix)]
    let root = tempfile::tempdir_in(std::env::temp_dir().canonicalize().expect("temp parent"))
        .expect("fixture temp root");
    #[cfg(windows)]
    let root = tempfile::tempdir().expect("fixture temp root");
    root
}

fn root() -> TempDir {
    let root = temp_root();
    put(&root, "app-updates-fixture", "AAC fixture installers v1");
    root
}

fn put(root: &TempDir, path: &str, value: &str) {
    std::fs::write(root.path().join(path), value).expect("write fixture");
}

type LinesFromAgent = Lines<BufReader<ChildStdout>>;

async fn agent(root: &Path, platform: &str, job: &str, action: &str) -> (Child, LinesFromAgent) {
    spawn_agent(root, platform, job, action, &[]).await
}

async fn spawn_agent(
    root: &Path,
    platform: &str,
    job: &str,
    action: &str,
    extra: &[(&str, &Path)],
) -> (Child, LinesFromAgent) {
    spawn_request(root, platform, job, action, None, extra).await
}

async fn spawn_scoped(
    root: &Path,
    platform: &str,
    job: &str,
    action: &str,
    apps: &[&str],
) -> (Child, LinesFromAgent) {
    spawn_request(root, platform, job, action, Some(apps), &[]).await
}

async fn spawn_request(
    root: &Path,
    platform: &str,
    job: &str,
    action: &str,
    apps: Option<&[&str]>,
    extra: &[(&str, &Path)],
) -> (Child, LinesFromAgent) {
    let mut args = json!({"action":action,"platform":platform,"jobId":job});
    if let Some(apps) = apps {
        args["apps"] = json!(apps);
    }
    spawn_raw(root, args, action, extra).await
}

async fn spawn_raw(
    root: &Path,
    args: Value,
    action: &str,
    extra: &[(&str, &Path)],
) -> (Child, LinesFromAgent) {
    let job = args["jobId"].as_str().unwrap_or(JOB);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_aac-agent"));
    cmd.kill_on_drop(true)
        .env_clear()
        .env(
            "SystemRoot",
            std::env::var_os("SystemRoot").unwrap_or_default(),
        )
        .env("CCS_HOME", root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("AAC_APPS_FIXTURE_ROOT", root)
        .envs(extra.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let mut child = cmd.spawn().expect("spawn fixture agent");
    let mut stdin = child.stdin.take().expect("agent stdin");
    let deadline_ms = if action == "prepare-acp-follow-up" {
        36 * 60_000
    } else {
        15_000
    };
    let request = json!({
        "protocol":1,"verb":"apps","id":job,"deadlineMs":deadline_ms,"args":args
    });
    let frame = format!("{request}\n");
    tokio::time::timeout(Duration::from_secs(30), stdin.write_all(frame.as_bytes()))
        .await
        .expect("timed out sending fixture request")
        .expect("send request");
    if matches!(
        action,
        "prepare-update" | "prepare-guarded-update" | "prepare-acp-follow-up"
    ) {
        child.stdin = Some(stdin);
    } else {
        drop(stdin);
    }
    let stdout = child.stdout.take().expect("agent stdout");
    (child, BufReader::new(stdout).lines())
}

async fn event(lines: &mut LinesFromAgent) -> Event {
    let line = tokio::time::timeout(Duration::from_secs(30), lines.next_line())
        .await
        .expect("fixture agent timed out")
        .expect("read agent")
        .expect("agent exited");
    serde_json::from_str(&line).expect("agent event")
}

async fn reap(child: &mut Child) -> std::process::ExitStatus {
    tokio::time::timeout(Duration::from_secs(30), child.wait())
        .await
        .expect("timed out reaping the fixture agent")
        .expect("reap the fixture agent")
}

async fn stop(child: &mut Child) {
    child.start_kill().expect("kill only the fixture agent");
    reap(child).await;
}

async fn admit(child: &mut Child) {
    let mut input = child.stdin.take().expect("agent stdin");
    tokio::time::timeout(
        Duration::from_secs(30),
        input.write_all(b"{\"admit\":true}\n"),
    )
    .await
    .expect("timed out granting fixture admission")
    .expect("grant fixture admission");
}

async fn terminal(child: &mut Child, lines: &mut LinesFromAgent) -> (Vec<Value>, Value) {
    let mut events = Vec::new();
    loop {
        match event(lines).await {
            Event::Progress { data, .. } => events.push(data),
            Event::Result { value, .. } => {
                assert!(reap(child).await.success());
                return (events, value);
            }
            failure => panic!("fixture agent error {failure:?}"),
        }
    }
}

async fn downloading(lines: &mut LinesFromAgent) -> Vec<Value> {
    let mut seen = Vec::new();
    loop {
        let frame = event(lines).await;
        let Event::Progress { data, .. } = frame else {
            panic!("expected download progress, got {frame:?}");
        };
        let download = data["appId"] == "codex-desktop" && data["phase"] == "downloading";
        seen.push(data);
        if download {
            return seen;
        }
    }
}

async fn other_call(root: &TempDir, platform: &str, job: &str, action: &str) -> Value {
    let (mut child, mut lines) = agent(root.path(), platform, job, action).await;
    terminal(&mut child, &mut lines).await.1
}

async fn scoped_call(root: &TempDir, platform: &str, job: &str, apps: &[&str]) -> Value {
    let (mut child, mut lines) = spawn_scoped(root.path(), platform, job, "update", apps).await;
    terminal(&mut child, &mut lines).await.1
}

fn compare(events: &[Value], payload: &Value, platform: &str, scenario: &str) {
    let rows = payload["results"].as_array().expect("result rows");
    assert_eq!(
        rows.len(),
        aac_providers::APP_INVENTORY.len(),
        "{platform}: {scenario}"
    );
    assert!(!events.is_empty(), "{platform}: {scenario} has no progress");
    assert!(payload.get("fallback").is_none(), "{platform}: {scenario}");
    let mut seen = std::collections::BTreeSet::new();
    for row in rows {
        let id = row["appId"].as_str().expect("app id");
        assert!(seen.insert(id), "duplicate terminal row for {id}");
        assert_eq!(row["platform"], platform, "{id}");
        let terminal = events
            .iter()
            .filter(|event| event["event"] == "result" && event["result"]["appId"] == id)
            .collect::<Vec<_>>();
        assert_eq!(terminal.len(), 1, "{id} must have one terminal event");
        assert_eq!(terminal[0]["result"], *row, "{id} terminal payload");
    }
}

#[tokio::test]
async fn update_and_next_run_keep_native_contracts_on_three_platforms() {
    let scope = &aac_providers::APP_INVENTORY;
    for platform in ["ubuntu", "mac", "windows"] {
        let root = root();
        for (job, scenario) in [(JOB, "update"), (RETRY, "current")] {
            let (mut child, mut lines) =
                spawn_scoped(root.path(), platform, job, "update", scope).await;
            let (events, payload) = terminal(&mut child, &mut lines).await;
            compare(&events, &payload, platform, scenario);
            let stored = scoped_call(&root, platform, job, scope).await;
            assert_eq!(stored.to_string(), payload.to_string());
        }
    }
}

#[tokio::test]
async fn release_76_admitted_full_sweeps_get_the_acp_no_op_on_all_platforms() {
    for platform in ["ubuntu", "mac", "windows"] {
        let root = root();
        let (mut child, mut lines) =
            spawn_request(root.path(), platform, JOB, "prepare-update", None, &[]).await;
        assert!(matches!(event(&mut lines).await,
            Event::Progress { data, .. } if data == json!({"event":"admission"})));
        admit(&mut child).await;
        let (events, payload) = terminal(&mut child, &mut lines).await;
        let mut active = payload.clone();
        active["results"]
            .as_array_mut()
            .expect("rows")
            .retain(|row| row["appId"] != LEGACY_ACP);
        compare(&events, &active, platform, "release 76");
        let rows = payload["results"].as_array().expect("rows");
        assert_eq!(
            rows.len(),
            aac_providers::APP_INVENTORY.len() + 1,
            "{platform}: release 76 expects an ACP row"
        );
        let retired = rows
            .iter()
            .find(|row| row["appId"] == LEGACY_ACP)
            .expect("ACP no-op");
        assert_eq!(retired["status"], "not_installed");
        assert_eq!(retired["updateAttempted"], false);
        let journal = worker_journal(&root);
        assert!(
            journal["apps"]
                .as_array()
                .expect("recorded scope")
                .contains(&json!(LEGACY_ACP))
        );
        assert_eq!(journal["results"][LEGACY_ACP]["status"], "not_installed");
    }
}

fn worker_journal(root: &TempDir) -> Value {
    serde_json::from_slice(
        &std::fs::read(root.path().join("fixture-journal.json")).expect("saved worker journal"),
    )
    .expect("journal JSON")
}

const LEGACY_ACP: &str = "antigravity-acp";

#[tokio::test]
async fn release_79_admitted_requests_get_a_no_op_without_running_an_acp_helper() {
    let root = root();
    put(&root, "fixture-install-all", "");
    let no_op = json!({
        "appId":LEGACY_ACP, "platform":"ubuntu", "status":"not_installed",
        "previousVersion":null, "version":null, "manager":null,
        "messageCode":"not_installed", "updateAttempted":false,
        "restartedProcesses":0, "diagnostics":{"cause":"none"},
    });
    for (action, apps, job) in [
        ("prepare-acp-follow-up", None, JOB),
        ("prepare-update", Some(&[LEGACY_ACP][..]), RETRY),
    ] {
        let (mut child, mut lines) =
            spawn_request(root.path(), "ubuntu", job, action, apps, &[]).await;
        assert!(matches!(event(&mut lines).await,
            Event::Progress { data, .. } if data == json!({"event":"admission"})));
        admit(&mut child).await;
        let (progress, reply) = terminal(&mut child, &mut lines).await;
        assert!(progress.is_empty());
        assert_eq!(reply["results"], json!([no_op]));
        if apps.is_some() {
            let journal = worker_journal(&root);
            assert_eq!(journal["job"], RETRY);
            assert_eq!(journal["apps"], json!([LEGACY_ACP]));
            assert_eq!(journal["results"][LEGACY_ACP]["status"], "not_installed");
        } else {
            assert!(!root.path().join("fixture-journal.json").exists());
        }
    }
    let mut release_79: Vec<_> = aac_providers::APP_INVENTORY
        .into_iter()
        .filter(|app| *app != "cursor-cli")
        .collect();
    release_79.push(LEGACY_ACP);
    let mixed = scoped_call(&root, "ubuntu", JOB, &release_79).await;
    let rows = mixed["results"].as_array().expect("release 79 results");
    assert_eq!(rows.len(), release_79.len());
    assert!(rows.contains(&no_op));
    let journal_file = root.path().join("fixture-journal.json");
    let bytes = std::fs::read(&journal_file).expect("journal saved");
    let journal: Value = serde_json::from_slice(&bytes).expect("journal JSON");
    assert_ne!(journal["results"]["antigravity-cli"], Value::Null);
    assert!(
        journal["apps"]
            .as_array()
            .expect("recorded scope")
            .contains(&json!(LEGACY_ACP))
    );
    assert_eq!(journal["results"][LEGACY_ACP]["status"], "not_installed");
    assert_eq!(scoped_call(&root, "ubuntu", JOB, &release_79).await, mixed);
    assert!(
        !root
            .path()
            .join(format!("fixture-installed-{LEGACY_ACP}.txt"))
            .exists()
    );
    assert!(
        !root
            .path()
            .join(format!("agent-worker-{LEGACY_ACP}.lock"))
            .exists()
    );
}

#[tokio::test]
async fn a_mixed_legacy_update_saves_the_admitted_scope_and_retirement_before_reply() {
    let root = root();
    let reply = scoped_call(&root, "ubuntu", JOB, &["omp", LEGACY_ACP]).await;
    let saved = worker_journal(&root);
    assert_eq!(saved["apps"], json!(["omp", LEGACY_ACP]));
    assert_eq!(saved["results"][LEGACY_ACP]["status"], "not_installed");
    assert_eq!(
        scoped_call(&root, "ubuntu", JOB, &["omp", LEGACY_ACP]).await,
        reply
    );
    assert!(
        !root
            .path()
            .join("fixture-installed-antigravity-acp.txt")
            .exists()
    );
}

fn seed_legacy_journal(root: &TempDir, journal: Value) {
    put(root, "fixture-journal.json", &journal.to_string());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(
            root.path().join("fixture-journal.json"),
            std::fs::Permissions::from_mode(0o600),
        )
        .expect("private fixture journal");
    }
}

#[tokio::test]
async fn legacy_acp_admission_settles_running_and_deferred_journals() {
    for deferred in [false, true] {
        let root = root();
        let pending = json!({
            "appId":LEGACY_ACP,"platform":"ubuntu","status":"action_required",
            "messageCode":"t3_restart_pending","appLabel":"Antigravity ACP (T3)",
            "message":"T3 was updated in this run and its server restarts after this computer's other updates; Update apps then checks Antigravity ACP against the new T3 by itself.",
            "diagnostics":{"cause":"t3_restart_pending"}
        });
        let mut journal = json!({
            "job":JOB,"platform":"ubuntu","apps":[LEGACY_ACP],"running":[LEGACY_ACP],"results":{}
        });
        if deferred {
            journal["apps"] = json!(["t3-code", LEGACY_ACP]);
            journal["running"] = json!([]);
            journal["results"] = json!({
                "t3-code":{"appId":"t3-code","platform":"ubuntu","status":"current","messageCode":"current"},
                (LEGACY_ACP): pending.clone()
            });
        }
        seed_legacy_journal(&root, journal);
        let (action, apps) = if deferred {
            ("prepare-acp-follow-up", None)
        } else {
            ("prepare-update", Some(&[LEGACY_ACP][..]))
        };
        let (mut child, mut lines) =
            spawn_request(root.path(), "ubuntu", JOB, action, apps, &[]).await;
        assert!(matches!(event(&mut lines).await,
            Event::Progress { data, .. } if data == json!({"event":"admission"})));
        admit(&mut child).await;
        let (progress, reply) = terminal(&mut child, &mut lines).await;
        assert!(progress.is_empty());
        assert_eq!(reply["results"][0]["status"], "not_installed");
        let saved = worker_journal(&root);
        assert_eq!(saved["running"], json!([]));
        assert_eq!(saved["results"][LEGACY_ACP]["status"], "not_installed");
        assert_eq!(saved["results"][LEGACY_ACP]["messageCode"], "not_installed");
        if deferred {
            assert_eq!(saved["results"][LEGACY_ACP]["archivedResult"], pending);
            let history = scoped_call(&root, "ubuntu", JOB, &["t3-code"]).await;
            assert_eq!(history["results"][1], pending);
        }
        assert_eq!(
            other_call(&root, "ubuntu", JOB, "cancel").await["cancelled"],
            false
        );
        assert!(
            !root
                .path()
                .join("fixture-installed-antigravity-acp.txt")
                .exists()
        );
    }
}

#[tokio::test]
async fn an_acp_only_request_cannot_retire_a_mixed_release_79_journal() {
    let root = root();
    let saved = json!({
        "job": JOB, "platform":"ubuntu", "apps":["omp",LEGACY_ACP],
        "running":["omp",LEGACY_ACP], "results":{}
    });
    seed_legacy_journal(&root, saved);
    let journal = root.path().join("fixture-journal.json");
    let before = std::fs::read(&journal).expect("fixture journal");
    let (mut child, mut lines) =
        spawn_scoped(root.path(), "ubuntu", JOB, "update", &[LEGACY_ACP]).await;
    assert!(
        matches!(
            event(&mut lines).await,
            Event::Failure { failure, .. } if failure.cause == aac_core::Cause::Refused
                && failure.detail.as_str() == "invalid app update request"
        ),
        "an ACP-only request must refuse the saved mixed scope"
    );
    assert!(!reap(&mut child).await.success());
    assert_eq!(
        std::fs::read(&journal).expect("fixture journal after refusal"),
        before
    );
}

#[tokio::test]
async fn release_79_replay_keeps_an_updated_acp_result() {
    let saved_row = json!({
        "appId":LEGACY_ACP, "platform":"ubuntu", "status":"updated",
        "previousVersion":"1.5.11", "version":"1.5.12", "manager":"official-download",
        "messageCode":"antigravity_acp_updated", "updateAttempted":true,
        "restartedProcesses":0, "diagnostics":{"cause":"none"}
    });
    for active in [None, Some("zcode")] {
        let root = root();
        let mut recorded = vec![LEGACY_ACP];
        recorded.extend(active);
        let journal = json!({
            "job":JOB, "platform":"ubuntu", "apps":recorded, "running":active.into_iter().collect::<Vec<_>>(),
            "results":{(LEGACY_ACP):saved_row}
        });
        put(&root, "fixture-journal.json", &journal.to_string());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(
                root.path().join("fixture-journal.json"),
                std::fs::Permissions::from_mode(0o600),
            )
            .expect("private fixture journal");
        }
        let mut requests = vec![recorded.as_slice()];
        if active.is_some() {
            requests.push(&recorded[1..]);
        }
        for apps in requests {
            let (mut child, mut lines) =
                spawn_scoped(root.path(), "ubuntu", JOB, "update", apps).await;
            let (progress, replay) = terminal(&mut child, &mut lines).await;
            assert!(progress.is_empty());
            let rows = replay["results"].as_array().expect("replayed rows");
            let archived: Vec<_> = rows
                .iter()
                .filter(|row| row["appId"] == LEGACY_ACP)
                .collect();
            assert_eq!(archived, [&saved_row]);
            if active.is_some() {
                assert!(
                    rows.iter()
                        .any(|row| row["appId"] == "zcode" && row["messageCode"] == "host_unknown")
                );
            }
            assert!(!root.path().join("fixture-installed-zcode.txt").exists());
        }
    }
}

#[tokio::test]
async fn the_new_agent_replays_a_release_79_journal_without_restarting_any_worker() {
    let root = root();
    let old_row = json!({
        "appId":"t3-code","platform":"ubuntu","status":"current","messageCode":"current"
    });
    let journal = json!({
        "job": JOB, "platform":"ubuntu", "apps":["t3-code","zcode", LEGACY_ACP],
        "running":["zcode",LEGACY_ACP],
        "results": {"t3-code":old_row}
    });
    put(&root, "fixture-journal.json", &journal.to_string());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(
            root.path().join("fixture-journal.json"),
            std::fs::Permissions::from_mode(0o600),
        )
        .expect("private fixture journal");
    }
    let reply = scoped_call(&root, "ubuntu", JOB, &["t3-code", "zcode"]).await;
    let rows = reply["results"]
        .as_array()
        .expect("only current app results");
    assert_eq!(rows.len(), 2);
    assert!(rows.contains(&old_row));
    assert!(
        rows.iter()
            .any(|row| row["appId"] == "zcode" && row["messageCode"] == "host_unknown")
    );
    let bytes = std::fs::read(root.path().join("fixture-journal.json")).expect("recovered journal");
    let saved: Value = serde_json::from_slice(&bytes).expect("journal JSON");
    assert_eq!(saved["running"], json!([]));
    assert_eq!(saved["apps"], journal["apps"]);
    assert_eq!(saved["results"][LEGACY_ACP]["status"], "not_installed");
    let again = scoped_call(&root, "ubuntu", JOB, &["t3-code", "zcode"]).await;
    assert_eq!(
        again, reply,
        "the synthetic marker must not become historical data"
    );
    assert!(!root.path().join("fixture-installed-zcode.txt").exists());
}

#[tokio::test]
async fn a_requested_subset_runs_only_those_apps() {
    let root = root();
    put(&root, "fixture-install-all", "");
    let (mut child, mut lines) = spawn_scoped(
        root.path(),
        "ubuntu",
        JOB,
        "update",
        &["zcode", "antigravity-cli"],
    )
    .await;
    let (events, payload) = terminal(&mut child, &mut lines).await;
    let ids: Vec<_> = payload["results"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["appId"].as_str().expect("app id").to_owned())
        .collect();
    assert_eq!(ids, ["antigravity-cli", "zcode"]);
    for event in &events {
        let app = event["appId"]
            .as_str()
            .or_else(|| event["result"]["appId"].as_str());
        if let Some(app) = app {
            assert!(
                ["antigravity-cli", "zcode"].contains(&app),
                "{app} ran outside the requested scope"
            );
        }
    }
    let journal: Value = serde_json::from_str(
        &std::fs::read_to_string(root.path().join("fixture-journal.json"))
            .expect("fixture journal"),
    )
    .expect("journal JSON");
    assert_eq!(journal["apps"], json!(["antigravity-cli", "zcode"]));
    for app in ["antigravity-cli", "zcode"] {
        assert!(
            root.path()
                .join(format!("fixture-installed-{app}.txt"))
                .is_file(),
            "{app} ran"
        );
    }
    assert!(!root.path().join("fixture-installed-omp.txt").exists());
}

#[tokio::test]
async fn a_subset_cancel_covers_its_own_apps_only() {
    let root = root();
    put(&root, "fixture-hold-download", "");
    let (mut child, mut lines) = spawn_scoped(
        root.path(),
        "ubuntu",
        JOB,
        "update",
        &["codex-desktop", "t3-code"],
    )
    .await;
    let _ = downloading(&mut lines).await;
    assert_eq!(
        other_call(&root, "ubuntu", JOB, "cancel").await,
        json!({"cancelled":true})
    );
    put(&root, "fixture-release-download", "");
    let (_, payload) = terminal(&mut child, &mut lines).await;
    let rows = payload["results"].as_array().expect("rows");
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows.iter()
            .find(|row| row["appId"] == "codex-desktop")
            .expect("desktop row")["status"],
        "updated"
    );
    assert_eq!(
        rows.iter()
            .find(|row| row["appId"] == "t3-code")
            .expect("t3-code row")["messageCode"],
        "skipped_cancelled"
    );
    assert_eq!(
        other_call(&root, "ubuntu", JOB, "cancel").await,
        json!({"cancelled":false})
    );
}

#[tokio::test]
async fn a_killed_scoped_worker_recovers_only_its_scope_and_refuses_a_changed_one() {
    let root = root();
    put(&root, "fixture-hold-download", "");
    let (mut child, mut lines) = spawn_scoped(
        root.path(),
        "ubuntu",
        JOB,
        "update",
        &["codex-desktop", "t3-code"],
    )
    .await;
    let _ = downloading(&mut lines).await;
    stop(&mut child).await;

    let (mut changed, mut replies) =
        spawn_scoped(root.path(), "ubuntu", JOB, "update", &["codex-desktop"]).await;
    assert!(matches!(
        event(&mut replies).await,
        Event::Failure { failure, .. } if failure.cause == aac_core::Cause::Refused
    ));
    assert!(!reap(&mut changed).await.success());

    let recovered = scoped_call(&root, "ubuntu", JOB, &["codex-desktop", "t3-code"]).await;
    let rows = recovered["results"].as_array().expect("recovered rows");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["appId"], "codex-desktop");
    assert_eq!(rows[1]["appId"], "t3-code");
    for row in rows {
        assert_eq!(row["status"], "unknown");
        assert_eq!(row["messageCode"], "host_unknown");
    }
}

#[tokio::test]
async fn a_malformed_scope_is_refused_before_any_work() {
    for apps in [
        json!([]),
        json!(["omp", "omp"]),
        json!(["not-an-app"]),
        json!(["omp", 8]),
    ] {
        let root = root();
        let args = json!({"action":"update","platform":"ubuntu","jobId":JOB,"apps":apps});
        let (mut child, mut lines) = spawn_raw(root.path(), args, "update", &[]).await;
        assert!(matches!(
            event(&mut lines).await,
            Event::Failure { failure, .. } if failure.cause == aac_core::Cause::Refused
        ));
        assert!(!reap(&mut child).await.success());
        assert!(!root.path().join("fixture-journal.json").exists());
    }
    let root = root();
    let args = json!({"action":"cancel","platform":"ubuntu","jobId":JOB,"apps":["omp"]});
    let (mut child, mut lines) = spawn_raw(root.path(), args, "cancel", &[]).await;
    assert!(matches!(
        event(&mut lines).await,
        Event::Failure { failure, .. } if failure.cause == aac_core::Cause::Refused
    ));
    assert!(!reap(&mut child).await.success());
}

#[tokio::test]
async fn windows_update_waits_for_host_admission() {
    let root = root();
    let scope = &aac_providers::APP_INVENTORY;
    let action = "prepare-guarded-update";
    let (mut child, mut lines) = spawn_scoped(root.path(), "windows", JOB, action, scope).await;
    let ready = event(&mut lines).await;
    assert!(
        matches!(ready, Event::Progress { data, .. } if data == json!({"event":"admission"})),
        "expected the host to ask for admission"
    );
    assert!(!root.path().join("fixture-journal.json").exists());
    drop(child.stdin.take());
    assert!(matches!(event(&mut lines).await,
        Event::Failure { failure, .. } if failure.cause == aac_core::Cause::Cancelled));
    assert!(!reap(&mut child).await.success());
    assert!(!root.path().join("fixture-journal.json").exists());

    let (mut child, mut lines) = spawn_scoped(root.path(), "windows", JOB, action, scope).await;
    assert!(matches!(event(&mut lines).await,
        Event::Progress { data, .. } if data == json!({"event":"admission"})));
    admit(&mut child).await;
    let (events, payload) = terminal(&mut child, &mut lines).await;
    compare(&events, &payload, "windows", "update");
}

#[tokio::test]
async fn the_agent_advertises_the_managed_path_guard_without_starting_work() {
    let root = root();
    for platform in ["ubuntu", "mac", "windows"] {
        let args = json!({"action":"capabilities","platform":platform});
        let (mut child, mut lines) = spawn_raw(root.path(), args, "capabilities", &[]).await;
        let (progress, answer) = terminal(&mut child, &mut lines).await;
        assert!(progress.is_empty());
        assert_eq!(answer, json!({"antigravityCliManagedPathGuard":true}));
    }
    assert!(!root.path().join("fixture-journal.json").exists());
}

#[tokio::test]
async fn cancel_during_download_finishes_active_and_skips_pending() {
    let root = root();
    put(&root, "fixture-hold-download", "");
    let (mut child, mut lines) = agent(root.path(), "ubuntu", JOB, "update").await;
    let mut progress = downloading(&mut lines).await;
    assert_eq!(
        other_call(&root, "ubuntu", RETRY, "cancel").await,
        json!({"cancelled":false})
    );
    assert_eq!(
        other_call(&root, "ubuntu", JOB, "cancel").await,
        json!({"cancelled":true})
    );
    assert_eq!(
        other_call(&root, "ubuntu", JOB, "cancel").await,
        json!({"cancelled":true})
    );
    put(&root, "fixture-release-download", "");
    let (later, payload) = terminal(&mut child, &mut lines).await;
    progress.extend(later);
    compare(&progress, &payload, "ubuntu", "cancel");
    assert_eq!(
        other_call(&root, "ubuntu", JOB, "cancel").await,
        json!({"cancelled":false})
    );
}

#[tokio::test]
async fn killed_worker_recovers_rows_and_cleans_its_partial_without_replaying() {
    let root = root();
    put(&root, "fixture-hold-download", "");
    put(&root, "other-app.exe", "keep this file");
    let (mut child, mut lines) = agent(root.path(), "ubuntu", JOB, "update").await;
    let partial_events = downloading(&mut lines).await;
    let (mut competing, mut replies) = agent(root.path(), "ubuntu", RETRY, "update").await;
    assert!(matches!(event(&mut replies).await,
        Event::Failure { failure, .. } if failure.cause == aac_core::Cause::Busy));
    assert!(!reap(&mut competing).await.success());

    stop(&mut child).await;
    assert!(root.path().join("fixture-download.part").is_file());
    let recovered = other_call(&root, "ubuntu", JOB, "update").await;
    let rows = recovered["results"].as_array().expect("recovered rows");
    assert_eq!(rows.len(), aac_providers::APP_INVENTORY.len());
    let preserved = partial_events
        .iter()
        .filter_map(|event| event.get("result"))
        .collect::<Vec<_>>();
    assert_eq!(preserved.len(), 11);
    for old in preserved {
        assert!(rows.contains(old));
    }
    for app in ["codex-desktop", "t3-code"] {
        let row = rows
            .iter()
            .find(|row| row["appId"] == app)
            .expect("interrupted row");
        assert_eq!(row["status"], "unknown");
        assert_eq!(row["messageCode"], "host_unknown");
    }
    assert!(
        !root
            .path()
            .join("fixture-installed-codex-desktop.txt")
            .exists()
    );
    assert!(!root.path().join("fixture-download.part").exists());
    assert_eq!(
        std::fs::read_to_string(root.path().join("other-app.exe")).expect("unrelated file"),
        "keep this file"
    );

    put(&root, "fixture-release-download", "");
    let (mut child, mut lines) = agent(root.path(), "ubuntu", RETRY, "update").await;
    let (events, payload) = terminal(&mut child, &mut lines).await;
    compare(&events, &payload, "ubuntu", "update");
}

#[tokio::test]
async fn all_app_fixtures_respect_parallel_installer_gates() {
    use std::collections::HashSet;
    for platform in ["ubuntu", "mac", "windows"] {
        let root = root();
        put(&root, "fixture-install-all", "");
        let (mut child, mut lines) = agent(root.path(), platform, JOB, "update").await;
        let (events, payload) = terminal(&mut child, &mut lines).await;
        compare(&events, &payload, platform, "all");

        let mut active = HashSet::new();
        let mut finished = HashSet::new();
        let mut peak = 0;
        for event in &events {
            if event["event"] == "result" {
                let app = event["result"]["appId"].as_str().expect("app row");
                assert!(active.remove(app) || app == "cursor-cli", "{app}");
                finished.insert(app);
                continue;
            }
            let Some(app) = event["appId"].as_str() else {
                continue;
            };
            if !active.insert(app) {
                continue;
            }
            peak = peak.max(active.len());
            match app {
                "codex-desktop" => assert!(finished.contains("codex-cli")),
                "t3-acp-adapters" => assert!(finished.contains("zcode")),
                "t3-code" => assert!(finished.len() >= if platform == "ubuntu" { 11 } else { 10 }),
                _ => {}
            }
            for group in [
                &["codex-cli", "codex-desktop"][..],
                if platform == "mac" {
                    &[]
                } else {
                    &["codex-desktop", "claude-desktop"]
                },
                if platform == "ubuntu" {
                    &["codex-cli", "zcode", "t3-acp-adapters"]
                } else {
                    &["codex-cli", "t3-acp-adapters"]
                },
            ] {
                assert!(group.iter().filter(|app| active.contains(*app)).count() <= 1);
            }
        }
        assert_eq!(peak, 4);
        assert_eq!(finished.len(), aac_providers::APP_INVENTORY.len());
    }
}
