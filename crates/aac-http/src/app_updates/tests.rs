#![cfg(test)]
use super::*;
use aac_test_support::tempfile;

#[test]
fn helper_rows_match_typescript_bytes() {
    let examples: Value = serde_json::from_str(include_str!(
        "../../../../tests/spec/agent/app-update-rows.json"
    ))
    .expect("TS fixtures");
    for case in examples.as_array().expect("TS row table") {
        let host = hosts()
            .find(|host| case["host"] == host.id)
            .expect("fixture host");
        let app = case["app"].as_str().expect("fixture app");
        let actual = rows::normalize(host, app, &case["row"])
            .unwrap_or_else(|| rows::blank(host, app, "failed", "helper_invalid"));
        assert_eq!(
            actual.to_string(),
            case["expected"].to_string(),
            "{} {app}",
            host.id
        );
        let restored = rows::restore(host, app, &actual);
        assert_eq!(
            restored.to_string(),
            actual.to_string(),
            "{} {app}",
            host.id
        );
    }
}

#[test]
fn muse_quota_rows_complete_and_restore_with_the_helper_reset_time() {
    let host = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    let reset = "2026-11-20 05:00 UTC";
    for (code, status, lead, version) in [
        ("muse_quota_exhausted", "updated", "Updated Muse.", "1.5.0"),
        ("muse_quota_current", "current", "Muse is current.", "1.4.2"),
    ] {
        let mut input = json!({
            "appId": "muse-code", "platform": host.os, "status": status, "messageCode": code,
            "previousVersion": "1.4.2", "version": version, "manager": "native",
            "updateAttempted": true,
        });
        let no_reset =
            rows::normalize(host, "muse-code", &input).expect("quota row without a time");
        assert!(no_reset.get("quotaReset").is_none());
        assert_eq!(
            no_reset["message"],
            format!(
                "{lead} Its quota is used up, so the new models appear after its next session."
            )
        );
        assert_eq!(rows::restore(host, "muse-code", &no_reset), no_reset);

        input["quotaReset"] = json!(reset);
        let mut job = Job::new("muse-quota-fixture".into(), clock());
        job.event(host, &json!({"event":"result","result":input}));
        job.finish();
        assert_eq!(job.state, "completed");
        let result = &job.results[0];
        assert_eq!(result["status"], status);
        assert_eq!(result["quotaReset"], reset);
        assert_eq!(
            result["message"],
            format!(
                "{lead} Its quota is used up until {reset}, so the new models appear after its next session."
            )
        );
        assert_eq!(rows::restore(host, "muse-code", result), *result);
    }
}

#[test]
fn muse_quota_notes_decline_outside_their_app_status_and_reset_shapes() {
    let host = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    let mut input = json!({
        "appId": "muse-code", "platform": host.os, "status": "updated",
        "messageCode": "muse_quota_exhausted", "version": "1.5.0", "manager": "native",
    });
    for invalid in [
        Value::Null,
        json!(8),
        json!(""),
        json!("5 pm\nquota"),
        json!("5 pm\u{7f}"),
        json!("x".repeat(65)),
        json!("\u{10000}".repeat(33)),
    ] {
        input["quotaReset"] = invalid;
        assert!(rows::normalize(host, "muse-code", &input).is_none());
    }
    input["quotaReset"] = json!("\u{10000}".repeat(32));
    assert!(rows::normalize(host, "muse-code", &input).is_some());
    input["messageCode"] = json!("updated");
    assert!(rows::normalize(host, "muse-code", &input).is_none());
    input["messageCode"] = json!("muse_quota_current");
    assert!(rows::normalize(host, "muse-code", &input).is_none());
    input["appId"] = json!("omp");
    input["status"] = json!("current");
    assert!(rows::normalize(host, "omp", &input).is_none());
}

#[test]
fn retired_antigravity_isolation_rows_remain_updated() {
    let host = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    let app = "antigravity-acp";
    for code in [
        "antigravity_acp_qualified",
        "antigravity_acp_isolation_unverified",
    ] {
        let mut input = json!({
            "appId": app, "platform": host.os, "status": "updated", "version": "1.4.6",
            "manager": "official-download", "messageCode": code,
        });
        let row = rows::normalize(host, app, &input).expect("legacy reply");
        assert_eq!(row["status"], "updated");
        assert!(row.get("wrapperVersion").is_none());
        assert!(row.get("qualifyReason").is_none());
        let mut archived = row;
        archived["message"] = json!(if code == "antigravity_acp_qualified" {
            "Updated Antigravity ACP to 1.4.6; account isolation verified"
        } else {
            "Updated Antigravity ACP to 1.4.6; account isolation is not verified yet, so T3 keeps using the release it ran before"
        });
        assert_eq!(rows::restore(host, app, &archived)["status"], "updated");
        input["status"] = json!("current");
        assert!(rows::normalize(host, app, &input).is_none());
    }
}

#[test]
fn archive_observations_are_in_rollback_scope_but_not_active_retry_totals() {
    let root = tempfile::tempdir().expect("fixture root");
    let host = journal_host("ubuntu");
    let mut job = Job::retry(
        JOURNAL_JOB.into(),
        clock(),
        Map::from_iter([(host.id.to_owned(), json!(["omp"]))]),
    );
    let writer = storage::Writer::claim(root.path(), &job.id).expect("writer leases");
    let archived = json!({
        "appId":RETIRED_APP_UPDATE,"platform":host.os,"status":"updated",
        "messageCode":"antigravity_acp_updated","version":"1.5.12","manager":"official-download"
    });
    job.event(host, &json!({"event":"result","result":archived}));
    job.results
        .push(rows::blank(host, "omp", "failed", "update_failed"));
    job.host_done(host);
    job.finish();
    writer.save(&job).expect("saved mixed retry");
    let checkpoint = |file| {
        serde_json::from_slice::<Value>(&std::fs::read(root.path().join(file)).expect("checkpoint"))
            .expect("checkpoint JSON")
    };
    let legacy = checkpoint("dashboard-job.json");
    assert_eq!(legacy["job"]["scope"], json!({"ubuntu":["omp"]}));
    assert_eq!(
        legacy["retryScope"],
        json!({"ubuntu":["omp", RETIRED_APP_UPDATE]})
    );
    let expanded = checkpoint("dashboard-job-expanded.json");
    for older in [&expanded["job"], &expanded["release77"]["job"]] {
        assert_eq!(older["scope"], legacy["retryScope"]);
        assert_eq!(older["expectedResults"], 2);
        let rows = older["results"].as_array().expect("recorded rows");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["appLabel"], "Antigravity ACP (T3)");
    }
    assert_eq!(job.apps(host), ["omp"]);
    assert_eq!(job.expected_results, Some(1));
    drop(writer);
    let reloaded = storage::load(root.path()).expect("reloaded job");
    assert_eq!(reloaded.results, job.results);
    assert_eq!(reloaded.expected_results, Some(1));
    assert_eq!(retry_scope(&reloaded), job.scope);
    std::fs::remove_file(root.path().join("dashboard-job-expanded.json"))
        .expect("legacy-only recovery");
    let fallback = storage::load(root.path()).expect("legacy retry loads");
    assert_eq!(fallback.expected_results, Some(1));
    assert_eq!(retry_scope(&fallback), job.scope);
    assert_eq!(fallback.results.len(), 2);
}

#[test]
fn a_replayed_archived_result_is_not_counted_in_live_progress() {
    let root = tempfile::tempdir().expect("fixture root");
    let published = std::sync::Arc::new(std::sync::Mutex::new(None));
    let mut owner = AppUpdates::new(root.path().into());
    let captured = published.clone();
    std::sync::Arc::get_mut(&mut owner)
        .expect("fixture owner")
        .events = Some(Box::new(move |event| {
        if let DashboardEvent::AppUpdateJob { job } = event {
            *captured.lock().expect("recorded progress") = Some(job.completed_results);
        }
    }));
    let host = journal_host("ubuntu");
    let mut job = Job::new(JOURNAL_JOB.into(), clock());
    job.event(
        host,
        &json!({"event":"result","result":{
            "appId":RETIRED_APP_UPDATE,"platform":host.os,"status":"updated",
            "messageCode":"antigravity_acp_updated","version":"1.5.12","manager":"official-download"
        }}),
    );
    job.results
        .push(rows::blank(host, "omp", "current", "current"));
    assert_eq!(job.results.len(), 2);
    owner.publish(&job);
    assert_eq!(*published.lock().expect("recorded progress"), Some(1));
}

#[test]
fn a_valid_legacy_progress_result_survives_a_cut_short_older_agent_reply() {
    let host = journal_host("ubuntu");
    let mut job = Job::new(JOURNAL_JOB.into(), clock());
    job.event(
        host,
        &json!({
            "event":"result","result":{
                "appId":RETIRED_APP_UPDATE,"platform":host.os,"status":"failed",
                "messageCode":"t3_install_failed:installer"
            }
        }),
    );
    job.finish_host(host, None, false, ADDITIONS.len());
    let archived = recorded_row(&job, host, RETIRED_APP_UPDATE);
    assert_eq!(archived["status"], "failed");
    assert_eq!(archived["appLabel"], "Antigravity ACP (T3)");
    assert_eq!(
        archived["message"],
        "T3 could not install Antigravity ACP. See the provider installation error in T3."
    );
    assert_eq!(archived["legacy"], true);
    assert_eq!(job.results.len(), rows::app_ids().count() + 1);
    let scope = retry_scope(&job).expect("unknown active rows");
    assert!(
        !scope[host.id]
            .as_array()
            .expect("retry apps")
            .contains(&json!(RETIRED_APP_UPDATE))
    );
}

#[test]
fn completed_rows_survive_connection_loss_and_malformed_terminal_replacements() {
    let host = hosts().find(|h| h.id == "windows").expect("Windows");
    let mut job = Job::new("abcdefgh".into(), clock());
    job.event(
        host,
        &json!({"event":"app","appId":"codex-desktop","phase":"checking"}),
    );
    let row = json!({"appId":"codex-desktop","platform":"windows","status":"updated",
        "messageCode":"updated","manager":"msix","version":"1.2.3","updateAttempted":true});
    job.event(host, &json!({"event":"result","result":row}));
    assert_eq!(job.results.len(), 1);
    let final_ = Event::Result {
        protocol: 1,
        id: "fixture".into(),
        value: json!({"results":[
            {"appId":"codex-desktop","platform":"windows","status":"unknown","messageCode":"host_timeout"}
        ]}),
    };
    job.finish_host(host, Some(&final_), false, ADDITIONS.len());
    assert_eq!(job.results.len(), 12);
    assert_eq!(job.results[0]["status"], "updated");
    job.finish();
    assert_eq!(job.state, "failed");
}

fn grok_row(host: Host, code: &str, status: &str, before: &str, after: &str) -> Value {
    let mut row = json!({
        "appId": "grok-build", "platform": host.os, "status": status, "messageCode": code,
        "previousVersion": before, "version": after, "manager": "native", "updateAttempted": true,
    });
    if code == "update_failed" {
        row["diagnostics"] = json!({"cause": "installer_failed", "tool": "grok", "exitCode": 1,
            "phases": {"updating": 1840},
            "output": "Error: couldn't reach a Grok update source:"});
    }
    row
}

fn vibe_row(host: Host, code: &str, status: &str, before: &str, after: &str) -> Value {
    let mut row = json!({
        "appId": "mistral-vibe", "platform": host.os, "status": status, "messageCode": code,
        "previousVersion": before, "version": after, "manager": "uv", "updateAttempted": true,
    });
    if code == "update_failed" {
        row["diagnostics"] = json!({"cause": "installer_failed", "tool": "uv", "exitCode": 1,
            "phases": {"update": 1840},
            "owner": {"manager": "uv", "executable": "~/.local/bin/vibe-acp", "onPath": true, "copies": 1},
            "output": "error: could not reach the package index"});
    }
    row
}

#[test]
fn mistral_vibe_rows_normalize_and_restore() {
    let host = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    for (code, status, before, after, message) in [
        (
            "vibe_updated",
            "updated",
            "3.2.3",
            "3.2.4",
            "Updated Mistral Vibe. Running sessions keep their version until they are started again.",
        ),
        (
            "current",
            "current",
            "3.2.4",
            "3.2.4",
            "Already current; its processes were left running.",
        ),
        (
            "version_went_down",
            "failed",
            "3.2.4",
            "3.2.3",
            "The installed version decreased; the update could not be verified as an upgrade.",
        ),
        (
            "update_failed",
            "failed",
            "3.2.3",
            "3.2.3",
            "The app update failed; check its supported installer.",
        ),
        (
            "version_unknown",
            "failed",
            "3.2.3",
            "3.2.3",
            "The installed version could not be verified after the update.",
        ),
        (
            "unsupported",
            "failed",
            "3.2.3",
            "3.2.3",
            "This installation has no supported unattended updater.",
        ),
        (
            "vibe_newest_unknown",
            "unknown",
            "3.2.3",
            "3.2.3",
            "Unknown: PyPI could not be asked for the newest Mistral Vibe version, and uv installed nothing newer.",
        ),
    ] {
        let input = vibe_row(host, code, status, before, after);
        let row = rows::normalize(host, "mistral-vibe", &input)
            .unwrap_or_else(|| rows::blank(host, "mistral-vibe", "failed", "helper_invalid"));
        assert_eq!(row["appLabel"], "Mistral Vibe", "{code}");
        assert_eq!(
            (row["status"].as_str(), row["message"].as_str()),
            (Some(status), Some(message)),
            "{code}"
        );
        assert_eq!(row["manager"], "uv", "{code}");
        assert_eq!(rows::restore(host, "mistral-vibe", &row), row, "{code}");
    }
    let input = vibe_row(host, "update_failed", "failed", "3.2.3", "3.2.3");
    let row = rows::normalize(host, "mistral-vibe", &input).expect("failed row");
    assert_eq!(row["diagnostics"]["tool"], "uv");
    assert_eq!(
        row["diagnostics"]["owner"]["executable"],
        "~/.local/bin/vibe-acp"
    );
    for before in [json!("3.2.4"), Value::Null] {
        let mut broken = vibe_row(host, "vibe_broken", "failed", "3.2.4", "3.2.4");
        broken["previousVersion"] = before;
        broken["version"] = Value::Null;
        let row = rows::normalize(host, "mistral-vibe", &broken).expect("broken row");
        assert_eq!(row["previousVersion"], broken["previousVersion"]);
        assert_eq!(row["version"], Value::Null);
        assert_eq!(
            row["message"],
            "Mistral Vibe is broken: uv lost it during an update. Close Vibe, then run these two commands, one after the other.\nuv python install cpython-3.14\nuv tool install --python cpython-3.14+gil --force mistral-vibe"
        );
        assert_eq!(rows::restore(host, "mistral-vibe", &row), row);
    }
    let mut shadowed = vibe_row(host, "vibe_broken", "failed", "3.2.4", "3.2.4");
    shadowed["version"] = Value::Null;
    shadowed["strays"] = json!([{"location": "homebrew", "version": "3.2.0", "shadows": true}]);
    let row = rows::normalize(host, "mistral-vibe", &shadowed).expect("shadowed broken row");
    let message = row["message"].as_str().expect("message");
    let (sentences, commands) = message.split_once('\n').expect("commands");
    assert!(
        sentences.contains("one after the other. An older Mistral Vibe copy (3.2.0)"),
        "{message}"
    );
    assert_eq!(
        commands,
        "uv python install cpython-3.14\nuv tool install --python cpython-3.14+gil --force mistral-vibe"
    );
    assert_eq!(rows::restore(host, "mistral-vibe", &row), row);
    let in_use = vibe_row(host, "in_use", "action_required", "3.2.4", "3.2.4");
    let row = rows::normalize(host, "mistral-vibe", &in_use).expect("in use row");
    assert_eq!(
        row["message"],
        "Mistral Vibe is in use (open, or running in a T3 session), so nothing changed; run Update apps again once it is closed."
    );
    let mut older = vibe_row(
        host,
        "older_copy_first",
        "action_required",
        "3.2.4",
        "3.2.4",
    );
    older["strays"] = json!([{"location": "homebrew", "version": "3.2.0", "shadows": true}]);
    let row = rows::normalize(host, "mistral-vibe", &older).expect("older copy row");
    let message = row["message"].as_str().expect("message");
    assert!(
        message.contains("An older Mistral Vibe copy (3.2.0)"),
        "{message}"
    );
    assert_eq!(row["strays"][0]["location"], "homebrew");
}

#[test]
fn mistral_vibe_update_words_stay_with_mistral_vibe_and_its_updated_rows() {
    let host = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    let mut other_app = vibe_row(host, "vibe_updated", "updated", "3.2.3", "3.2.4");
    other_app["appId"] = json!("grok-build");
    assert!(rows::normalize(host, "grok-build", &other_app).is_none());
    let not_updated = vibe_row(host, "vibe_updated", "current", "3.2.4", "3.2.4");
    assert!(rows::normalize(host, "mistral-vibe", &not_updated).is_none());
    let known = vibe_row(host, "vibe_newest_unknown", "current", "3.2.4", "3.2.4");
    assert!(rows::normalize(host, "mistral-vibe", &known).is_none());
    let whole = vibe_row(host, "vibe_broken", "current", "3.2.4", "3.2.4");
    assert!(rows::normalize(host, "mistral-vibe", &whole).is_none());
}

#[test]
fn the_vibe_copy_t3_runs_instead_stays_in_the_row_and_its_saved_record() {
    let host = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    let mut row = vibe_row(host, "current", "current", "3.2.8", "3.2.8");
    row["diagnostics"] = json!({"cause": "none", "owner": {"manager": "uv",
        "executable": "~/.local/bin/vibe-acp", "t3Executable": "~/.t3/tools/mistral-vibe"}});
    let public = rows::normalize(host, "mistral-vibe", &row).expect("a valid Vibe row");
    assert_eq!(public["status"], "current");
    assert_eq!(
        public["diagnostics"]["owner"]["t3Executable"],
        "~/.t3/tools/mistral-vibe"
    );
    assert_eq!(rows::restore(host, "mistral-vibe", &public), public);
}

#[test]
fn grok_build_rows_normalize_and_restore() {
    let host = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    for (code, status, before, after, message) in [
        (
            "grok_updated",
            "updated",
            "2.0.8",
            "2.0.9",
            "Updated Grok Build. Running agents keep their version until they are started again.",
        ),
        (
            "current",
            "current",
            "2.0.9",
            "2.0.9",
            "Already current; its processes were left running.",
        ),
        (
            "version_went_down",
            "failed",
            "2.0.9",
            "2.0.8",
            "The installed version decreased; the update could not be verified as an upgrade.",
        ),
        (
            "update_failed",
            "failed",
            "2.0.8",
            "2.0.8",
            "The app update failed; check its supported installer.",
        ),
    ] {
        let input = grok_row(host, code, status, before, after);
        let row = rows::normalize(host, "grok-build", &input)
            .unwrap_or_else(|| rows::blank(host, "grok-build", "failed", "helper_invalid"));
        assert_eq!(row["appLabel"], "Grok Build", "{code}");
        assert_eq!(
            (row["status"].as_str(), row["message"].as_str()),
            (Some(status), Some(message)),
            "{code}"
        );
        assert_eq!(
            (row["previousVersion"].as_str(), row["version"].as_str()),
            (Some(before), Some(after))
        );
        assert_eq!(row["updateAttempted"], true, "{code}");
        assert_eq!(rows::restore(host, "grok-build", &row), row, "{code}");
    }
    let input = grok_row(host, "update_failed", "failed", "2.0.8", "2.0.8");
    let row = rows::normalize(host, "grok-build", &input).expect("failed row");
    assert_eq!(
        row["diagnostics"],
        json!({"cause": "installer_failed", "tool": "grok", "exitCode": 1,
            "phases": {"updating": 1840}})
    );
}

#[test]
fn a_grok_build_that_is_not_installed_says_so_and_nothing_else() {
    let host = hosts().find(|host| host.id == "mac").expect("Mac");
    let input = json!({
        "appId": "grok-build", "platform": host.os, "status": "not_installed",
        "messageCode": "not_installed", "updateAttempted": false, "restartedProcesses": 0,
    });
    let row = rows::normalize(host, "grok-build", &input)
        .unwrap_or_else(|| rows::blank(host, "grok-build", "failed", "helper_invalid"));
    assert_eq!(
        (row["status"].as_str(), row["message"].as_str()),
        (
            Some("not_installed"),
            Some("This app is not installed on this computer.")
        )
    );
    assert_eq!(row["appLabel"], "Grok Build");
    assert_eq!(row["restartTargets"], json!([]));
}

#[test]
fn grok_build_update_words_stay_with_grok_build_and_its_updated_rows() {
    let host = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    let mut other_app = grok_row(host, "grok_updated", "updated", "2.0.8", "2.0.9");
    other_app["appId"] = json!("omp");
    assert!(rows::normalize(host, "omp", &other_app).is_none());
    let not_updated = grok_row(host, "grok_updated", "current", "2.0.9", "2.0.9");
    assert!(rows::normalize(host, "grok-build", &not_updated).is_none());
}

#[test]
fn a_new_job_counts_grok_build_and_mistral_vibe_on_every_computer() {
    let job = Job::new("grok-vibe-counts".into(), clock());
    assert_eq!(rows::app_ids().count(), 12);
    assert_eq!(job.expected_results, Some(hosts().count() * 12));
    for host in hosts() {
        for app in ["grok-build", "mistral-vibe"] {
            assert_eq!(
                job.apps(host).iter().filter(|found| **found == app).count(),
                1,
                "{app} on {}",
                host.id
            );
        }
    }
    assert!(!rows::legacy("mistral-vibe"));
}

const RELEASE_76_APPS: [&str; 12] = [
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
    "cursor-cli",
    "antigravity-acp",
];

const RETIRED_CURSOR_CLI_ROW: &str = r#"{"appId":"cursor-cli","status":"not_installed","messageCode":"not_installed","updateAttempted":false,"restartedProcesses":0,"diagnostics":{"cause":"none"}}"#;

fn current_agent_results(host: Host) -> Vec<Value> {
    let mut results: Vec<Value> = RELEASE_76_APPS
        .iter()
        .filter(|app| **app != "cursor-cli")
        .map(|app| {
            json!({"appId": app, "platform": host.os, "status": "current",
                "messageCode": "current", "version": "1.2.3", "manager": "native"})
        })
        .collect();
    results.push(grok_row(host, "current", "current", "2.0.9", "2.0.9"));
    results.push(vibe_row(host, "current", "current", "3.2.4", "3.2.4"));
    let mut retired: Value = serde_json::from_str(RETIRED_CURSOR_CLI_ROW).expect("row");
    retired["platform"] = json!(host.os);
    results.push(retired);
    results
}

fn release_76_results(host: Host) -> Vec<Value> {
    RELEASE_76_APPS
        .iter()
        .map(|app| {
            json!({"appId": app, "platform": host.os, "status": "current",
                "messageCode": "current", "version": "1.2.3", "manager": "native"})
        })
        .collect()
}

fn release_76_retained_results(host: Host) -> Vec<Value> {
    RELEASE_76_APPS
        .iter()
        .filter(|app| **app != "cursor-cli")
        .map(|app| {
            json!({"appId": app, "platform": host.os, "status": "current",
                "messageCode": "current", "version": "1.2.3", "manager": "native"})
        })
        .collect()
}

fn release_77_retained_results(host: Host) -> Vec<Value> {
    let mut results = release_76_retained_results(host);
    results.push(grok_row(host, "current", "current", "2.0.9", "2.0.9"));
    results
}

#[test]
fn an_agent_from_before_grok_build_owes_its_own_update_on_those_rows_only() {
    let host = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    let mut job = Job::new("grok-older-agent".into(), clock());
    let event = Event::Result {
        protocol: 1,
        id: "release-76-agent".into(),
        value: json!({"results": release_76_retained_results(host)}),
    };
    job.finish_host(host, Some(&event), false, 0);
    assert_eq!(job.results.len(), 13);
    for (app, label) in [
        ("grok-build", "Grok Build"),
        ("mistral-vibe", "Mistral Vibe"),
    ] {
        let at = job.has(host, app).expect("newer app keeps its row");
        let row = &job.results[at];
        assert_eq!(
            (row["status"].as_str(), row["appLabel"].as_str()),
            (Some("failed"), Some(label)),
            "{app}"
        );
        assert_eq!(
            row["message"],
            "This computer's AAC agent needs an update before Update apps can run here.",
            "{app}"
        );
        assert_eq!(row["updateAttempted"], false, "{app}");
    }
    assert_eq!(
        job.results
            .iter()
            .filter(|row| row["status"] == "current")
            .count(),
        11
    );
    job.finish();
    assert_eq!(job.state, "failed");
    let scope = retry_scope(&job).expect("only the newer apps are retried");
    assert_eq!(scope[host.id], json!(["grok-build", "mistral-vibe"]));
}

#[test]
fn an_agent_from_before_mistral_vibe_owes_its_own_update_on_that_row_only() {
    let host = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    let mut job = Job::new("vibe-older-agent".into(), clock());
    let event = Event::Result {
        protocol: 1,
        id: "release-77-agent".into(),
        value: json!({"results": release_77_retained_results(host)}),
    };
    job.finish_host(host, Some(&event), false, 1);
    assert_eq!(job.results.len(), 13);
    let at = job
        .has(host, "mistral-vibe")
        .expect("Mistral Vibe keeps its row");
    let row = &job.results[at];
    assert_eq!(
        (row["status"].as_str(), row["appLabel"].as_str()),
        (Some("failed"), Some("Mistral Vibe"))
    );
    assert_eq!(
        row["message"],
        "This computer's AAC agent needs an update before Update apps can run here."
    );
    assert_eq!(row["updateAttempted"], false);
    let grok = job.has(host, "grok-build").expect("Grok Build row");
    assert_eq!(job.results[grok]["status"], "current");
    assert_eq!(
        job.results
            .iter()
            .filter(|row| row["status"] == "current")
            .count(),
        12
    );
    job.finish();
    assert_eq!(job.state, "failed");
    let scope = retry_scope(&job).expect("only Mistral Vibe is retried");
    assert_eq!(scope[host.id], json!(["mistral-vibe"]));
}

#[test]
fn a_result_without_mistral_vibe_owes_an_agent_update_only_after_the_agent_refused_it() {
    let host = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    let mut job = Job::new("vibe-not-refused".into(), clock());
    let event = Event::Result {
        protocol: 1,
        id: "terminal".into(),
        value: json!({"results": release_77_retained_results(host)}),
    };
    job.finish_host(host, Some(&event), false, ADDITIONS.len());
    assert_eq!(message_of(&job, host, "mistral-vibe"), UNSUPPORTED_RESULT);
    let mut job = Job::new("vibe-capability".into(), clock());
    let event = Event::Result {
        protocol: 1,
        id: "terminal".into(),
        value: json!({"results": release_77_retained_results(host), "supportsMistralVibe": true}),
    };
    job.finish_host(host, Some(&event), false, 1);
    assert_eq!(message_of(&job, host, "mistral-vibe"), UNSUPPORTED_RESULT);
    let mut job = Job::new("vibe-progress".into(), clock());
    job.event(
        host,
        &json!({"event":"app","appId":"mistral-vibe","phase":"checking"}),
    );
    let event = Event::Result {
        protocol: 1,
        id: "terminal".into(),
        value: json!({"results": release_77_retained_results(host)}),
    };
    job.finish_host(host, Some(&event), false, 1);
    assert_eq!(message_of(&job, host, "mistral-vibe"), UNSUPPORTED_RESULT);
}

#[test]
fn a_result_that_names_only_some_apps_stays_an_unsupported_result() {
    let host = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    let mut job = Job::new("grok-partial-agent".into(), clock());
    let event = Event::Result {
        protocol: 1,
        id: "cut-short".into(),
        value: json!({"results": [
            {"appId":"omp","platform":host.os,"status":"current","messageCode":"current","version":"1.2.3","manager":"native"}
        ]}),
    };
    job.finish_host(host, Some(&event), false, ADDITIONS.len());
    let at = job.has(host, "grok-build").expect("row");
    assert_eq!(
        job.results[at]["message"],
        "The update helper returned an unsupported result."
    );
    let omp = job.has(host, "omp").expect("row");
    assert_eq!(job.results[omp]["status"], "current");
}

fn finished(job: &mut Job, host: Host, results: Vec<Value>) {
    finished_by(job, host, results, false);
}

fn finished_by(job: &mut Job, host: Host, results: Vec<Value>, older: bool) {
    let event = Event::Result {
        protocol: 1,
        id: "terminal".into(),
        value: json!({ "results": results }),
    };
    job.finish_host(
        host,
        Some(&event),
        false,
        if older { 0 } else { ADDITIONS.len() },
    );
}

fn message_of(job: &Job, host: Host, app: &str) -> Value {
    let at = job.has(host, app).expect("row");
    job.results[at]["message"].clone()
}

const UNSUPPORTED_RESULT: &str = "The update helper returned an unsupported result.";

#[test]
fn a_duplicate_row_in_a_newer_result_stays_an_unsupported_result() {
    let host = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    let mut job = Job::new("grok-duplicate-omp".into(), clock());
    let mut results = current_agent_results(host);
    let omp = results
        .iter()
        .find(|row| row["appId"] == "omp")
        .expect("OMP")
        .clone();
    results.push(omp);
    finished(&mut job, host, results);
    assert_eq!(message_of(&job, host, "omp"), UNSUPPORTED_RESULT);
    let grok = job.has(host, "grok-build").expect("row");
    assert_eq!(job.results[grok]["status"], "current");
}

#[test]
fn a_newer_result_that_drops_another_app_stays_an_unsupported_result() {
    let host = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    let mut job = Job::new("grok-drops-omp".into(), clock());
    let mut results: Vec<Value> = release_76_results(host)
        .into_iter()
        .filter(|row| row["appId"] != "omp")
        .collect();
    results.push(grok_row(host, "current", "current", "2.0.9", "2.0.9"));
    finished(&mut job, host, results);
    assert_eq!(message_of(&job, host, "omp"), UNSUPPORTED_RESULT);
}

#[test]
fn a_result_without_grok_build_owes_an_agent_update_only_after_the_agent_refused_it() {
    let host = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    for results in [release_76_retained_results(host), release_76_results(host)] {
        let mut job = Job::new("grok-not-refused".into(), clock());
        finished(&mut job, host, results.clone());
        assert_eq!(message_of(&job, host, "grok-build"), UNSUPPORTED_RESULT);
        let mut job = Job::new("grok-refused".into(), clock());
        finished_by(&mut job, host, results, true);
        assert_eq!(
            message_of(&job, host, "grok-build"),
            "This computer's AAC agent needs an update before Update apps can run here."
        );
    }
}

#[test]
fn newer_app_progress_stays_with_its_host_after_the_visible_phase_moves_on() {
    let ubuntu = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    let alexis = hosts().find(|host| host.id == "alexis").expect("Alexis PC");
    let nas1 = hosts().find(|host| host.id == "nas1").expect("Nas1");
    let mut job = Job::new("grok-progress".into(), clock());
    job.event(
        ubuntu,
        &json!({"event":"app","appId":"grok-build","phase":"checking"}),
    );
    job.event(
        ubuntu,
        &json!({"event":"app","appId":"omp","phase":"updating"}),
    );
    job.event(
        nas1,
        &json!({"event":"app","appId":"grok-build","phase":"invalid"}),
    );
    finished_by(&mut job, alexis, release_76_retained_results(alexis), true);
    finished_by(&mut job, nas1, release_76_retained_results(nas1), true);
    assert_eq!(
        message_of(&job, alexis, "grok-build"),
        "This computer's AAC agent needs an update before Update apps can run here."
    );
    assert_eq!(
        message_of(&job, nas1, "grok-build"),
        "This computer's AAC agent needs an update before Update apps can run here."
    );
    assert_eq!(job.owned_host(ubuntu).expect("host")["currentApp"], "omp");
    finished_by(&mut job, ubuntu, release_76_retained_results(ubuntu), true);
    assert_eq!(message_of(&job, ubuntu, "grok-build"), UNSUPPORTED_RESULT);
}

#[test]
fn a_terminal_app_catalog_disqualifies_the_legacy_fallback_without_progress() {
    let host = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    let mut job = Job::new("grok-capability".into(), clock());
    let event = Event::Result {
        protocol: 1,
        id: "terminal".into(),
        value: json!({"results": release_76_retained_results(host), "supportsGrokBuild": true}),
    };
    job.finish_host(host, Some(&event), false, 0);
    assert_eq!(message_of(&job, host, "grok-build"), UNSUPPORTED_RESULT);
}

#[test]
fn a_release_76_agent_keeps_its_cursor_cli_row_out_of_the_job() {
    let host = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    let mut job = Job::new("r76-agent-cursor".into(), clock());
    finished_by(&mut job, host, release_76_results(host), true);
    assert!(job.has(host, "cursor-cli").is_none(), "{:?}", job.results);
    assert_eq!(job.results.len(), rows::app_ids().count() + 1);
    assert_eq!(
        message_of(&job, host, "grok-build"),
        "This computer's AAC agent needs an update before Update apps can run here."
    );
    assert_eq!(
        job.results
            .iter()
            .filter(|row| row["status"] == "current")
            .count(),
        RELEASE_76_APPS.len() - 1
    );
}

#[test]
fn a_current_agent_retired_cursor_cli_row_is_dropped_and_the_job_completes() {
    let mut job = Job::new("r77-agent-cursor".into(), clock());
    for host in hosts() {
        finished(&mut job, host, current_agent_results(host));
        assert!(job.has(host, "cursor-cli").is_none(), "{}", host.id);
        let grok = job.has(host, "grok-build").expect("Grok Build row");
        assert_eq!(job.results[grok]["status"], "current", "{}", host.id);
    }
    assert_eq!(
        job.results.len(),
        hosts().count() * (rows::app_ids().count() + 1)
    );
    assert_eq!(job.expected_results, Some(expected_results()));
    job.finish();
    assert_eq!(job.state, "completed");
}

#[test]
fn the_update_apps_catalog_has_no_cursor_cli() {
    assert!(!rows::app_known("cursor-cli"));
    assert_eq!(rows::app_ids().count(), 12);
    assert!(rows::app_ids().any(|app| app == "grok-build"));
    assert!(rows::app_ids().any(|app| app == "mistral-vibe"));
}

#[test]
fn release_79_checkpoints_keep_historical_rows_and_recover_only_active_apps() {
    let dir = tempfile::tempdir().expect("fixture root");
    let root = dir.path();
    let ubuntu = journal_host("ubuntu");
    let message = "T3 was updated in this run and its server restarts after the job, so Antigravity ACP is checked against the new T3 on the next Update apps.";
    let row = json!({
        "appId": RETIRED_APP_UPDATE, "appLabel": "Antigravity ACP (T3)", "platform": "ubuntu",
        "status": "action_required", "message": message
    });
    let old = json!({"job": {
        "id": JOURNAL_JOB, "state": "running", "startedAt": clock(),
        "hosts":{"ubuntu":host_progress("running")}, "cancelRequested":false,
        "expectedResults":2, "scope":{"ubuntu":["omp", RETIRED_APP_UPDATE]}, "results":[row]
    }});
    let projected = json!({"job":{
        "id":JOURNAL_JOB,"state":"running","startedAt":old["job"]["startedAt"],
        "hosts":{"ubuntu":host_progress("running")},"results":[],"expectedResults":1,
        "scope":{"ubuntu":["omp"]}
    }});
    let writer = storage::Writer::claim(root, JOURNAL_JOB).expect("release 79 compatible lease");
    write_saved_job(root, LEGACY_JOURNAL, &projected);
    let digest =
        aac_core::sha256_hex(std::fs::read(root.join(LEGACY_JOURNAL)).expect("projection"));
    write_saved_job(
        root,
        EXPANDED_JOURNAL,
        &json!({
            "legacyDigest":digest,"job":old["job"],"release77":old
        }),
    );
    assert!(storage::Writer::claim(root, NEXT_JOURNAL_JOB).is_err());
    let active = storage::load(root).expect("active old checkpoint");
    assert!(active.running());
    assert_eq!(active.expected_results, Some(1));
    assert_eq!(active.results.len(), 1);
    assert_eq!(
        recorded_row(&active, ubuntu, RETIRED_APP_UPDATE)["message"],
        message
    );
    assert_eq!(
        recorded_row(&active, ubuntu, RETIRED_APP_UPDATE)["appLabel"],
        "Antigravity ACP (T3)"
    );
    drop(writer);
    let recovered = storage::load(root).expect("orphan old checkpoint");
    assert_eq!(recovered.state, "failed");
    assert_eq!(recovered.results.len(), 2);
    assert_eq!(
        recorded_row(&recovered, ubuntu, RETIRED_APP_UPDATE)["message"],
        message
    );
    assert_eq!(
        retry_scope(&recovered),
        Some(Map::from_iter([("ubuntu".into(), json!(["omp"]))]))
    );
}

#[test]
fn effective_and_rollback_journals_keep_their_own_bounds_and_recover() {
    let dir = tempfile::tempdir().expect("fixture root");
    let root = dir
        .path()
        .canonicalize()
        .expect("canonical fixture root")
        .join("work");
    let writer = storage::Writer::claim(&root, "01234567-0123-4123-8123-0123456789ab")
        .expect("journal writer");
    assert!(storage::Writer::claim(&root, "01234567-0123-4123-8123-0123456789ab").is_err());
    let mut job = Job::new("01234567-0123-4123-8123-0123456789ab".into(), clock());
    for host in hosts() {
        job.fill(host, "skipped", "skipped_cancelled");
    }
    writer.save(&job).expect("write both journals");
    let legacy =
        aac_files::read_bounded(&root.join("dashboard-job.json"), 65536).expect("legacy bytes");
    let legacy: Value = serde_json::from_slice(&legacy).expect("legacy JSON");
    assert_eq!(legacy["job"]["expectedResults"], 40);
    assert_eq!(
        legacy["job"]["results"]
            .as_array()
            .expect("legacy rows")
            .len(),
        40
    );
    let restored = storage::load(&root).expect("active job");
    assert!(restored.running());
    assert_eq!(restored.results.len(), 84);
    drop(writer);
    let recovered = storage::load(&root).expect("orphan display state");
    assert_eq!(recovered.state, "failed");
    assert!(recovered.hosts.is_none());
    assert_eq!(recovered.results.len(), 84);
}

#[test]
fn a_scoped_retry_job_round_trips_through_storage() {
    let dir = tempfile::tempdir().expect("fixture root");
    let root = dir.path().join("work");
    let writer =
        storage::Writer::claim(&root, "01234567-0123-4123-8123-0123456789ab").expect("job lease");
    let ubuntu = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    let mut scope = Map::new();
    scope.insert("ubuntu".into(), json!(["antigravity-cli", "zcode"]));
    scope.insert("alexis".into(), json!(["zcode"]));
    let mut job = Job::retry(
        "01234567-0123-4123-8123-0123456789ab".into(),
        clock(),
        scope.clone(),
    );
    job.results
        .push(rows::blank(ubuntu, "zcode", "current", "current"));
    job.finish();
    writer.save(&job).expect("save scoped job");
    drop(writer);
    let loaded = storage::load(&root).expect("scoped job");
    assert_eq!(loaded.scope, Some(scope));
    assert_eq!(loaded.expected_results, Some(3));
    assert_eq!(loaded.results.len(), 1);
    let hosts = loaded.hosts.expect("scoped hosts");
    assert_eq!(hosts.len(), 2);
    assert!(hosts.contains_key("alexis"));
}

fn write_saved_retry(root: &std::path::Path, scope: Value, results: Vec<Value>) {
    let writer =
        storage::Writer::claim(root, "01234567-0123-4123-8123-0123456789ab").expect("job lease");
    let scope = scope.as_object().expect("scope").clone();
    let mut job = Job::retry(
        "01234567-0123-4123-8123-0123456789ab".into(),
        clock(),
        scope,
    );
    job.results = results;
    job.finish();
    writer.save(&job).expect("save retry fixture");
}

fn saved_release_76_retry(root: &std::path::Path, scope: Value, results: Vec<Value>) -> Job {
    write_saved_retry(root, scope, results);
    storage::load(root).expect("the saved retry loads")
}

fn release_76_row(host: Host, app: &str, status: &str, code: &str) -> Value {
    json!({"appId": app, "appLabel": "Cursor CLI", "platform": host.id, "status": status,
        "previousVersion": null, "version": null, "manager": null,
        "message": "This app is not installed on this computer.", "updateAttempted": false,
        "restartedProcesses": 0, "forcedStops": 0, "restartTargets": [],
        "diagnostics": {"cause": "none"}, "messageCode": code})
}

#[test]
fn a_saved_release_76_retry_drops_the_retired_cursor_cli_and_keeps_its_other_rows() {
    let dir = tempfile::tempdir().expect("fixture root");
    let root = dir.path().join("work");
    let alexis = hosts().find(|host| host.id == "alexis").expect("Alexis PC");
    let loaded = saved_release_76_retry(
        &root,
        json!({"alexis": ["omp", "cursor-cli"]}),
        vec![
            rows::blank(alexis, "omp", "failed", "update_failed"),
            release_76_row(alexis, "cursor-cli", "failed", "update_failed"),
        ],
    );
    assert_eq!(
        loaded.scope,
        Some(
            json!({"alexis": ["omp"]})
                .as_object()
                .expect("scope")
                .clone()
        )
    );
    assert_eq!(loaded.expected_results, Some(1));
    assert_eq!(loaded.results.len(), 1);
    assert_eq!(loaded.results[0]["appId"], "omp");
    assert_eq!(loaded.results[0]["status"], "failed");
    assert!(
        loaded
            .hosts
            .as_ref()
            .is_some_and(|hosts| hosts.contains_key("alexis"))
    );
    let scope = retry_scope(&loaded).expect("the failed OMP row is retryable");
    assert_eq!(scope["alexis"], json!(["omp"]));
}

#[test]
fn a_saved_release_76_retry_of_only_the_retired_cursor_cli_has_nothing_left() {
    let dir = tempfile::tempdir().expect("fixture root");
    let root = dir.path().join("work");
    let alexis = hosts().find(|host| host.id == "alexis").expect("Alexis PC");
    let loaded = saved_release_76_retry(
        &root,
        json!({"alexis": ["cursor-cli"]}),
        vec![release_76_row(
            alexis,
            "cursor-cli",
            "failed",
            "update_failed",
        )],
    );
    assert!(loaded.scope.as_ref().is_some_and(Map::is_empty));
    assert_eq!(loaded.expected_results, Some(0));
    assert!(loaded.results.is_empty());
    assert_eq!(loaded.hosts.as_ref().map_or(0, Map::len), 0);
    assert!(retry_scope(&loaded).is_none());
}

#[test]
fn a_saved_retry_with_an_unknown_app_is_still_refused() {
    let dir = tempfile::tempdir().expect("fixture root");
    let root = dir.path().join("work");
    let alexis = hosts().find(|host| host.id == "alexis").expect("Alexis PC");
    for scope in [
        json!({"alexis": ["omp", "cursor-agent"]}),
        json!({"alexis": ["omp", "cursor-cli", "cursor-cli"]}),
    ] {
        write_saved_retry(
            &root,
            scope.clone(),
            vec![rows::blank(alexis, "omp", "failed", "update_failed")],
        );
        assert!(storage::load(&root).is_none(), "{scope}: damaged retry");
    }
}

#[test]
fn the_legacy_view_drops_non_legacy_scopes() {
    let dir = tempfile::tempdir().expect("fixture root");
    let root = dir.path().join("work");
    let writer =
        storage::Writer::claim(&root, "01234567-0123-4123-8123-0123456789ab").expect("job lease");
    let mut scope = Map::new();
    for host in ["alexis", "odroid", "1070ti"] {
        scope.insert(host.into(), json!(["zcode"]));
    }
    let job = Job::retry(
        "01234567-0123-4123-8123-0123456789ab".into(),
        clock(),
        scope.clone(),
    );
    writer.save(&job).expect("save scoped job");
    drop(writer);
    let legacy: Value = serde_json::from_slice(
        &aac_files::read_bounded(&root.join("dashboard-job.json"), 65_536).expect("legacy bytes"),
    )
    .expect("legacy JSON");
    assert!(legacy["job"].get("scope").is_none());
    assert_eq!(legacy["job"]["expectedResults"], 0);
    assert_eq!(legacy["job"]["hosts"], json!({}));
    assert_eq!(legacy["job"]["results"], json!([]));
    std::fs::remove_file(root.join("dashboard-job-expanded.json")).expect("drop expanded job");
    let loaded = storage::load(&root).expect("legacy retry");
    assert_eq!(loaded.state, "failed");
    assert!(loaded.hosts.is_none());
    assert_eq!(loaded.scope.as_ref(), Some(&scope));
    assert_eq!(loaded.expected_results, Some(3));
    assert_eq!(loaded.results.len(), 3);
    assert!(loaded.results.iter().all(|row| row["status"] == "unknown"));
    assert_eq!(retry_scope(&loaded), Some(scope));
}

#[test]
fn a_crashed_retry_job_recovers_its_missing_scoped_rows() {
    let dir = tempfile::tempdir().expect("fixture root");
    let root = dir.path().join("work");
    let writer =
        storage::Writer::claim(&root, "01234567-0123-4123-8123-0123456789ab").expect("job lease");
    let mut scope = Map::new();
    scope.insert("ubuntu".into(), json!(["antigravity-cli", "zcode"]));
    let job = Job::retry(
        "01234567-0123-4123-8123-0123456789ab".into(),
        clock(),
        scope,
    );
    writer.save(&job).expect("save running retry");
    drop(writer);
    let loaded = storage::load(&root).expect("orphaned retry");
    assert_eq!(loaded.state, "failed");
    assert_eq!(loaded.results.len(), 2);
    for row in &loaded.results {
        assert_eq!(row["status"], "unknown");
    }
    let scope = retry_scope(&loaded).expect("the missing rows are retryable");
    assert_eq!(scope["ubuntu"], json!(["antigravity-cli", "zcode"]));
}

#[test]
fn an_old_agent_that_admits_then_refuses_the_scope_needs_an_update() {
    let host = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    let mut scope = Map::new();
    scope.insert("ubuntu".into(), json!(["zcode"]));
    let mut job = Job::retry("retry-fixture-1".into(), clock(), scope);
    let refusal = |id: &str| Event::Failure {
        protocol: 1,
        id: id.to_owned(),
        failure: aac_core::Failure::new(aac_core::Cause::Refused, "invalid app update request"),
    };
    let call = HostCall {
        admitted: true,
        terminal: Ok(vec![refusal(&job.id)]),
        until: Instant::now() + Duration::from_secs(30),
    };
    assert_eq!(call.setup_message(), Some("agent_update_required"));
    job.fill(host, "failed", call.setup_message().expect("setup message"));
    assert_eq!(
        job.results[0],
        rows::blank(host, "zcode", "failed", "agent_update_required")
    );
}

#[test]
fn a_release_75_saved_apt_lock_row_restores_with_the_apt_words() {
    let host = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    let saved = json!({"platform":"ubuntu", "appId":"codex-desktop", "appLabel":"Codex Desktop",
                       "status":"action_required", "previousVersion":"26.1123.92249",
                       "version":"26.1123.92249", "manager":"apt",
                       "message":"Codex Desktop is in use (open, or running in a T3 session), so nothing changed; run Update apps again once it is closed.",
                       "updateAttempted":false, "restartedProcesses":0, "forcedStops":0, "restartTargets":[],
                       "diagnostics":{"cause":"in_use", "reason":"apt_lock_held", "tool":"apt-get"}});
    let row = rows::restore(host, "codex-desktop", &saved);
    assert_eq!(row["status"], "action_required", "{row}");
    assert_eq!(row["version"], "26.1123.92249", "{row}");
    assert_eq!(row["manager"], "apt", "{row}");
    assert_eq!(
        row["message"],
        "Ubuntu's package manager is busy with another install, so nothing changed; run Update apps again when it finishes.",
        "{row}"
    );
    assert_eq!(row["diagnostics"]["reason"], "apt_lock_held", "{row}");
}

#[test]
fn a_legacy_apt_lock_row_carries_the_release_75_in_use_words() {
    let host = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    let row = rows::normalize(
        host,
        "codex-desktop",
        &json!({"appId":"codex-desktop", "platform":host.os, "status":"action_required",
                "messageCode":"in_use", "version":"26.1123.92249", "manager":"apt",
                "diagnostics":{"cause":"in_use", "reason":"apt_lock_held", "tool":"apt-get"}}),
    )
    .expect("apt lock row");
    assert_eq!(
        row["message"],
        "Ubuntu's package manager is busy with another install, so nothing changed; run Update apps again when it finishes.",
        "{row}"
    );
    let legacy = rows::legacy_row(&row);
    assert_eq!(
        legacy["message"],
        "Codex Desktop is in use (open, or running in a T3 session), so nothing changed; run Update apps again once it is closed.",
        "{legacy}"
    );
    assert!(legacy.get("diagnostics").is_none(), "{legacy}");
}

#[test]
fn a_saved_apt_lock_row_without_a_valid_cause_restores_with_the_in_use_words() {
    let host = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    let saved = json!({"platform":"ubuntu", "appId":"codex-desktop", "appLabel":"Codex Desktop",
                       "status":"action_required", "previousVersion":"26.1123.92249",
                       "version":"26.1123.92249", "manager":"apt",
                       "message":"Codex Desktop is in use (open, or running in a T3 session), so nothing changed; run Update apps again once it is closed.",
                       "updateAttempted":false, "restartedProcesses":0, "forcedStops":0, "restartTargets":[],
                       "diagnostics":{"reason":"apt_lock_held", "tool":"apt-get"}});
    let row = rows::restore(host, "codex-desktop", &saved);
    assert_eq!(row["status"], "action_required", "{row}");
    assert_eq!(
        row["message"],
        "Codex Desktop is in use (open, or running in a T3 session), so nothing changed; run Update apps again once it is closed.",
        "{row}"
    );
    assert!(row.get("diagnostics").is_none(), "{row}");
}

#[test]
fn an_apt_lock_reason_without_a_valid_cause_keeps_the_in_use_words() {
    let host = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    let row = rows::normalize(
        host,
        "codex-desktop",
        &json!({"appId":"codex-desktop", "platform":host.os, "status":"action_required",
                "messageCode":"in_use", "version":"26.1123.92249", "manager":"apt",
                "diagnostics":{"cause":"not_a_listed_cause", "reason":"apt_lock_held", "tool":"apt-get"}}),
    )
    .expect("in use row");
    assert_eq!(
        row["message"],
        "Codex Desktop is in use (open, or running in a T3 session), so nothing changed; run Update apps again once it is closed.",
        "{row}"
    );
    assert!(row.get("diagnostics").is_none(), "{row}");
}

#[test]
fn retired_switching_runtime_codes_are_rejected() {
    let ubuntu = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    for (code, attempted) in [
        ("runtime_unavailable", false),
        ("runtime_paused", true),
        ("runtime_paused_blocked", false),
    ] {
        let row = rows::normalize(
            ubuntu,
            "antigravity-cli",
            &json!({
                "appId": "antigravity-cli",
                "platform": ubuntu.os,
                "status": "failed",
                "messageCode": code,
                "updateAttempted": attempted,
            }),
        );
        assert!(
            row.is_none(),
            "retired switching runtime code {code} must not normalize"
        );
    }
}

#[test]
fn a_retry_scope_is_exactly_the_failed_and_unknown_rows() {
    let ubuntu = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    let mac = hosts().find(|host| host.id == "mac").expect("Mac");
    let windows = hosts().find(|host| host.id == "windows").expect("Windows");
    let mut job = Job::new("01234567-0123-4123-8123-0123456789ab".into(), clock());
    for host in hosts() {
        job.fill(host, "current", "current");
    }
    for (host, app, status) in [
        (ubuntu, "zcode", "failed"),
        (ubuntu, "antigravity-cli", "unknown"),
        (mac, "omp", "restart_failed"),
    ] {
        let index = job.has(host, app).expect("filled row");
        job.results[index]["status"] = json!(status);
    }
    let scope = retry_scope(&job).expect("retry scope");
    assert_eq!(
        Value::Object(scope.clone()),
        json!({"mac":["omp"],"ubuntu":["antigravity-cli","zcode"]})
    );
    let retry = Job::retry(
        "01234567-0123-4123-8123-0123456789ab".into(),
        clock(),
        scope,
    );
    assert_eq!(retry.expected_results, Some(3));
    assert_eq!(retry.hosts.as_ref().expect("retry hosts").len(), 2);
    assert_eq!(retry.apps(ubuntu), ["antigravity-cli", "zcode"]);
    assert!(retry.owns(mac, "omp"));
    assert!(!retry.owns(mac, "zcode"));
    assert!(!retry.in_scope(windows));
    let clean = {
        let mut job = Job::new("01234567-0123-4123-8123-0123456789ab".into(), clock());
        for host in hosts() {
            job.fill(host, "current", "current");
        }
        job.finish();
        job
    };
    assert!(retry_scope(&clean).is_none());
}

#[tokio::test]
async fn retry_refuses_while_a_job_runs() {
    let dir = tempfile::tempdir().expect("fixture root");
    let root = dir.path().join("work");
    let lease =
        storage::Writer::claim(&root, "01234567-0123-4123-8123-0123456789ab").expect("job lease");
    let service = AppUpdates::new(root);
    let job = Job::new("01234567-0123-4123-8123-0123456789ab".into(), clock());
    *service.active.lock().await = Some(Active {
        published: job.clone(),
        job,
        cancel: CancellationToken::new(),
        lease,
    });
    let reply = service.retry().await;
    assert_eq!(reply.status, 409);
    assert_eq!(reply.body["error"], "An app update is already running.");
}

#[tokio::test]
async fn retry_refuses_when_the_last_job_has_nothing_to_retry() {
    let dir = tempfile::tempdir().expect("fixture root");
    let root = dir.path().join("work");
    let writer = storage::Writer::claim(
        &root.join("app-updates"),
        "01234567-0123-4123-8123-0123456789ab",
    )
    .expect("job lease");
    let mut job = Job::new("01234567-0123-4123-8123-0123456789ab".into(), clock());
    for host in hosts() {
        job.fill(host, "current", "current");
    }
    job.finish();
    writer.save(&job).expect("save completed job");
    drop(writer);
    let reply = AppUpdates::new(root).retry().await;
    assert_eq!(reply.status, 409);
    assert_eq!(reply.body["error"], "There is nothing to retry.");
    assert_eq!(reply.body["job"]["id"], job.id);
}

#[test]
fn update_apps_reaches_the_vm_over_ssh_only_when_the_dashboard_is_elsewhere() {
    let alias = |here: Option<&'static str>, id: &str| {
        hosts_at(here)
            .find(|host| host.id == id)
            .expect("registered host")
            .alias
    };
    assert_eq!(alias(Some("ubuntu"), "ubuntu"), None);
    assert_eq!(alias(Some("ubuntu"), "nas1"), Some("nas1-agent"));
    assert_eq!(alias(None, "ubuntu"), Some("ubuntu-vm"));
    assert_eq!(hosts_at(None).count(), 7);
}

const RECHECK_LINES: [&str; 18] = [
    "error: could not write /home/example-user/.grok/bin/agent-host",
    "error: could not write //home/example-user/.grok/bin/agent-host",
    "error: mkdir: cannot create directory \u{2018}/home/example-user/.grok\u{2019}: Permission denied",
    "error: grok is not on PATH /usr/local/bin:/home/example-user/.grok/bin",
    "error: could not write /System/Volumes/Data/Users/example-user/.grok/x",
    "error: could not write /mnt/c/Users/example-user/.grok/x",
    "error: could not write /c/Users/example-user/.grok/x",
    "error: could not write /var/home/example-user/.grok/x",
    "error: could not write file:///C:/Users/example-user/.grok/x",
    r"error: could not write \??\C:\Users\example-user\.grok\x",
    r"error: could not write \\?\C:\Users\example-user\.grok\x",
    "error: cc -I/home/example-user/.grok/include",
    "error: response @/home/example-user/.grok/args",
    r#"error: profile /home/example-user --device-code "inert-fixture-7f3a""#,
    r#"error: profile /Users/example-user --session-key "inert-fixture-7f3a""#,
    r#"error: profile C:\Users\example-user token="inert-fixture-7f3a""#,
    "error: /home/example-user is not writable, free some space and retry",
    "error: could not reach the update source",
];

fn grok_row_with_output(host: Host, output: &str) -> Value {
    json!({"appId": "grok-build", "platform": host.os, "status": "failed",
        "messageCode": "update_failed", "previousVersion": "2.0.9", "version": "2.0.9",
        "manager": "native", "updateAttempted": true,
        "diagnostics": {"cause": "installer_failed", "tool": "grok", "exitCode": 1, "output": output}})
}

fn assert_no_vendor_text(row: &Value) {
    assert!(row["diagnostics"].get("output").is_none(), "{row}");
    assert_eq!(row["diagnostics"]["exitCode"], 1, "{row}");
    let text = row.to_string();
    for vendor in [
        "example-user",
        "inert-fixture",
        "could not write",
        "update source",
        "Permission",
        "not writable",
    ] {
        assert!(!text.contains(vendor), "{vendor} in {text}");
    }
}

#[test]
fn a_grok_row_shows_no_vendor_text_from_any_agent() {
    let host = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    for output in RECHECK_LINES {
        let public = rows::normalize(host, "grok-build", &grok_row_with_output(host, output))
            .expect("a valid Grok row");
        assert_eq!(public["status"], "failed", "{public}");
        assert_no_vendor_text(&public);
    }
    let all = RECHECK_LINES.join(" | ");
    let public = rows::normalize(host, "grok-build", &grok_row_with_output(host, &all))
        .expect("a valid Grok row");
    assert_no_vendor_text(&public);
}

#[test]
fn a_saved_grok_row_keeps_no_vendor_text_in_the_journal_or_on_restore() {
    let root = tempfile::tempdir().expect("root");
    let host = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    let writer = storage::Writer::claim(root.path(), "01234567-0123-4123-8123-0123456789ab")
        .expect("job lease");
    let mut job = Job::retry(
        "01234567-0123-4123-8123-0123456789ab".into(),
        clock(),
        json!({"ubuntu": ["grok-build"]})
            .as_object()
            .expect("scope")
            .clone(),
    );
    let all = RECHECK_LINES.join(" | ");
    job.results.extend(rows::normalize(
        host,
        "grok-build",
        &grok_row_with_output(host, &all),
    ));
    job.finish();
    writer.save(&job).expect("save");
    drop(writer);
    for name in std::fs::read_dir(root.path()).expect("journal folder") {
        let text = std::fs::read_to_string(name.expect("entry").path()).unwrap_or_default();
        for vendor in ["example-user", "inert-fixture", "could not write"] {
            assert!(!text.contains(vendor), "{vendor} in the journal");
        }
    }
    let saved = rows::normalize(host, "grok-build", &grok_row_with_output(host, "x"))
        .expect("a valid Grok row");
    let mut tampered = saved.clone();
    tampered["diagnostics"]["output"] = json!(all);
    assert_no_vendor_text(&rows::restore(host, "grok-build", &tampered));
}

#[test]
fn another_apps_failure_row_is_shown_as_release_76_showed_it() {
    let host = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    let row = json!({"appId": "omp", "platform": host.os, "status": "failed",
        "messageCode": "update_failed", "previousVersion": "1.2.3", "version": "1.2.3",
        "manager": "bun", "updateAttempted": true,
        "diagnostics": {"cause": "installer_failed", "tool": "bun", "exitCode": 1,
            "output": "error: EACCES\nerror: could not write /home/example-user/.bun/install\n\terror: errno -13",
            "owner": {"manager": "bun", "executable": "/root/.bun/bin/omp",
                "firstOnPath": r"\\fileserver\tools\home\shared\bin\omp"}}});
    let public = rows::normalize(host, "omp", &row).expect("a valid OMP row");
    assert_eq!(
        public["diagnostics"]["output"],
        "error: EACCESerror: could not write /home/example-user/.bun/installerror: errno -13",
        "{public}"
    );
    assert_eq!(
        public["diagnostics"]["owner"]["executable"], "/root/.bun/bin/omp",
        "{public}"
    );
    assert_eq!(
        public["diagnostics"]["owner"]["firstOnPath"], r"\\fileserver\tools\home\shared\bin\omp",
        "{public}"
    );
}

fn saved_release_77_retry(root: &std::path::Path, scope: Value) -> Value {
    let writer =
        storage::Writer::claim(root, "01234567-0123-4123-8123-0123456789ab").expect("job lease");
    let alexis = hosts().find(|host| host.id == "alexis").expect("Alexis PC");
    let mut job = Job::retry(
        "01234567-0123-4123-8123-0123456789ab".into(),
        clock(),
        scope.as_object().expect("scope").clone(),
    );
    for app in scope["alexis"].as_array().expect("apps") {
        let app = app.as_str().expect("app");
        job.results
            .push(rows::blank(alexis, app, "failed", "update_failed"));
    }
    job.finish();
    writer.save(&job).expect("save release 77 retry");
    drop(writer);
    serde_json::from_slice(
        &aac_files::read_bounded(&root.join("dashboard-job-expanded.json"), 1024 * 1024)
            .expect("expanded bytes"),
    )
    .expect("expanded JSON")
}

#[test]
fn a_release_77_retry_record_keeps_a_release_76_view_and_loads_whole() {
    let dir = tempfile::tempdir().expect("fixture root");
    let root = dir.path().join("work");
    let saved = saved_release_77_retry(&root, json!({"alexis": ["omp", "grok-build"]}));
    let view = &saved["job"];
    assert_eq!(view["scope"], json!({"alexis": ["omp"]}));
    assert_eq!(view["expectedResults"], 1);
    assert_eq!(
        view["results"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|row| row["appId"].clone())
            .collect::<Vec<_>>(),
        [json!("omp")]
    );
    assert_eq!(
        view["hosts"]
            .as_object()
            .map(|hosts| hosts.keys().cloned().collect::<Vec<_>>()),
        Some(vec!["alexis".to_owned()])
    );
    assert_eq!(
        saved["release77"]["job"]["scope"],
        json!({"alexis": ["omp", "grok-build"]})
    );
    let loaded = storage::load(&root).expect("release 77 loads its own record");
    assert_eq!(
        loaded.scope,
        Some(
            json!({"alexis": ["omp", "grok-build"]})
                .as_object()
                .expect("scope")
                .clone()
        )
    );
    assert_eq!(loaded.expected_results, Some(2));
    assert_eq!(loaded.results.len(), 2);
    let scope = retry_scope(&loaded).expect("both rows are retryable");
    assert_eq!(scope["alexis"], json!(["omp", "grok-build"]));
}

#[test]
fn a_mistral_vibe_retry_record_keeps_release_76_and_77_views_and_loads_whole() {
    let dir = tempfile::tempdir().expect("fixture root");
    let root = dir.path().join("work");
    let saved = saved_release_77_retry(
        &root,
        json!({"alexis": ["omp", "grok-build", "mistral-vibe"]}),
    );
    assert_eq!(saved["job"]["scope"], json!({"alexis": ["omp"]}));
    assert_eq!(
        saved["release77"]["job"]["scope"],
        json!({"alexis": ["omp", "grok-build"]})
    );
    assert_eq!(
        saved["withMistralVibe"]["job"]["scope"],
        json!({"alexis": ["omp", "grok-build", "mistral-vibe"]})
    );
    assert_eq!(saved["job"]["results"].as_array().expect("rows").len(), 1);
    assert_eq!(
        saved["release77"]["job"]["results"]
            .as_array()
            .expect("rows")
            .len(),
        2
    );
    let loaded = storage::load(&root).expect("current code loads its own record");
    assert_eq!(loaded.expected_results, Some(3));
    assert_eq!(loaded.results.len(), 3);
    let scope = retry_scope(&loaded).expect("every row is retryable");
    assert_eq!(
        scope["alexis"],
        json!(["omp", "grok-build", "mistral-vibe"])
    );
}

#[test]
fn a_full_job_tells_each_older_release_the_number_of_its_own_rows() {
    let dir = tempfile::tempdir().expect("fixture root");
    let root = dir.path().join("work");
    let writer = storage::Writer::claim(&root, JOURNAL_JOB).expect("job writer");
    let mut job = Job::new(JOURNAL_JOB.into(), clock());
    for finished in [false, true] {
        if finished {
            for host in hosts() {
                job.fill(host, "skipped", "skipped_cancelled");
            }
        }
        writer.save(&job).expect("save");
        let bytes = aac_files::read_bounded(&root.join(EXPANDED_JOURNAL), 1024 * 1024);
        let saved: Value =
            serde_json::from_slice(&bytes.expect("saved bytes")).expect("saved JSON");
        for (view, apps) in [
            ("/job", 10),
            ("/release77/job", 11),
            ("/withMistralVibe/job", 12),
        ] {
            let view = saved.pointer(view).expect("view");
            let own = hosts().count() * apps;
            assert_eq!(view["expectedResults"], own, "{apps}");
            let rows = view["results"].as_array().expect("rows").len();
            assert_eq!(rows, if finished { own } else { 0 }, "{apps}");
        }
        let loaded = storage::load(&root).expect("current code loads its own record");
        assert_eq!(loaded.expected_results, Some(expected_results()));
    }
}

#[test]
fn a_mistral_vibe_only_retry_shows_older_releases_nothing_to_do() {
    let dir = tempfile::tempdir().expect("fixture root");
    let root = dir.path().join("work");
    let saved = saved_release_77_retry(&root, json!({"alexis": ["mistral-vibe"]}));
    for view in [&saved["job"], &saved["release77"]["job"]] {
        assert!(view.get("scope").is_none(), "{view}");
        assert_eq!(view["expectedResults"], 0, "{view}");
        assert_eq!(view["results"], json!([]), "{view}");
    }
    let loaded = storage::load(&root).expect("current code loads its own record");
    assert_eq!(loaded.results.len(), 1);
    assert_eq!(loaded.expected_results, Some(1));
}

#[test]
fn a_release_77_retry_of_only_grok_build_shows_release_76_nothing_to_do() {
    let dir = tempfile::tempdir().expect("fixture root");
    let root = dir.path().join("work");
    let saved = saved_release_77_retry(&root, json!({"alexis": ["grok-build"]}));
    let view = &saved["job"];
    assert!(view.get("scope").is_none(), "{view}");
    assert_eq!(view["expectedResults"], 0);
    assert_eq!(view["hosts"], json!({}));
    assert_eq!(view["results"], json!([]));
    let loaded = storage::load(&root).expect("release 77 loads its own record");
    assert_eq!(loaded.results.len(), 1);
    assert_eq!(loaded.expected_results, Some(1));
}

fn saved_release_76_full_job(root: &std::path::Path, state: &str, expanded: bool) {
    let mut results = Vec::new();
    for host in hosts() {
        for app in RELEASE_76_APPS {
            results.push(if app == "cursor-cli" {
                release_76_row(host, app, "current", "current")
            } else {
                rows::blank(host, app, "current", "current")
            });
        }
    }
    assert_eq!(results.len(), 84);
    let finished = (state != "running").then(clock);
    let job = |legacy: bool| {
        let kept = |row: &Value| {
            hosts().any(|host| row["platform"] == host.id && (!legacy || host.legacy))
                && (!legacy || row["appId"].as_str().is_some_and(rows::legacy))
        };
        let hosts_kept: Map<String, Value> = hosts()
            .filter(|host| !legacy || host.legacy)
            .map(|host| (host.id.to_owned(), host_progress("done")))
            .collect();
        let rows: Vec<Value> = results.iter().filter(|row| kept(row)).cloned().collect();
        json!({
            "id": "01234567-0123-4123-8123-0123456789ab", "state": state,
            "startedAt": clock(), "finishedAt": finished, "activePlatform": null,
            "hosts": hosts_kept, "cancelRequested": false,
            "expectedResults": rows.len(), "results": rows,
        })
    };
    std::fs::create_dir_all(root).expect("journal folder");
    let legacy = serde_json::to_vec(&json!({"job": job(true)})).expect("legacy");
    let mut files = vec![("dashboard-job.json", legacy.clone())];
    if expanded {
        files.push((
            "dashboard-job-expanded.json",
            serde_json::to_vec(&json!({
                "legacyDigest": aac_core::sha256_hex(&legacy),
                "job": job(false),
            }))
            .expect("expanded"),
        ));
    }
    for (name, bytes) in files {
        let path = root.join(name);
        std::fs::write(&path, bytes).expect("release 76 journal");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
                .expect("journal mode");
        }
    }
}

#[tokio::test]
async fn a_release_76_full_job_offers_release_77_exactly_the_retries_release_76_offered() {
    for (state, expanded) in [
        ("running", true),
        ("completed", true),
        ("running", false),
        ("completed", false),
    ] {
        let dir = tempfile::tempdir().expect("fixture root");
        let root = dir.path().join("work");
        saved_release_76_full_job(&root.join("app-updates"), state, expanded);
        let loaded = storage::load(&root.join("app-updates")).expect("the release 76 job loads");
        let kept = if expanded {
            hosts().count() * 11
        } else {
            hosts().filter(|host| host.legacy).count() * 10
        };
        assert!(
            loaded
                .results
                .iter()
                .all(|row| row["appId"] != "grok-build" && row["appId"] != "cursor-cli"),
            "{state} {expanded}"
        );
        assert_eq!(loaded.results.len(), kept, "{state} {expanded}");
        assert_eq!(
            loaded.expected_results,
            Some(if expanded {
                kept - hosts().count()
            } else {
                kept
            }),
            "{state} {expanded}"
        );
        assert!(retry_scope(&loaded).is_none(), "{state} {expanded}");
        let reply = AppUpdates::new(root).retry().await;
        assert_eq!(reply.status, 409, "{state} {expanded}");
        assert_eq!(reply.body["error"], "There is nothing to retry.");
    }
}

#[tokio::test]
async fn a_failed_release_76_full_job_retries_only_its_own_apps() {
    let dir = tempfile::tempdir().expect("fixture root");
    let root = dir.path().join("work");
    saved_release_76_full_job(&root.join("app-updates"), "running", true);
    let mut raw: Value = serde_json::from_slice(
        &aac_files::read_bounded(
            &root.join("app-updates/dashboard-job-expanded.json"),
            1024 * 1024,
        )
        .expect("expanded"),
    )
    .expect("expanded JSON");
    let rows = raw["job"]["results"].as_array_mut().expect("rows");
    rows.retain(|row| !(row["platform"] == "ubuntu" && row["appId"] == "zcode"));
    let path = root.join("app-updates/dashboard-job-expanded.json");
    std::fs::write(&path, serde_json::to_vec(&raw).expect("expanded")).expect("expanded");
    let loaded = storage::load(&root.join("app-updates")).expect("the release 76 job loads");
    assert_eq!(loaded.state, "failed");
    assert_eq!(
        retry_scope(&loaded).map(Value::Object),
        Some(json!({"ubuntu": ["zcode"]}))
    );
}

fn write_saved_job(root: &std::path::Path, name: &str, saved: &Value) {
    std::fs::create_dir_all(root).expect("job directory");
    let path = root.join(name);
    std::fs::write(&path, serde_json::to_vec(saved).expect("job JSON")).expect("job file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
            .expect("job file mode");
    }
}

#[test]
fn a_release_76_retry_fixture_preserves_omp_on_an_expanded_only_host() {
    let dir = tempfile::tempdir().expect("fixture root");
    let mut saved: Value = serde_json::from_str(include_str!("fixtures/release-76-retry.json"))
        .expect("release 76 retry shape");
    saved["legacyDigest"] = json!("0".repeat(64));
    write_saved_job(dir.path(), "dashboard-job-expanded.json", &saved);
    let loaded = storage::load(dir.path()).expect("old retry");
    assert_eq!(loaded.expected_results, Some(1));
    assert_eq!(loaded.results.len(), 1);
    assert_eq!(loaded.results[0]["appId"], "omp");
    assert_eq!(
        loaded.results[0]["message"],
        saved["job"]["results"][0]["message"]
    );
    assert_eq!(
        retry_scope(&loaded).map(Value::Object),
        Some(json!({"alexis": ["omp"]}))
    );
}

#[test]
fn a_release_77_retry_fixture_loads_both_supported_apps() {
    let dir = tempfile::tempdir().expect("fixture root");
    let mut saved: Value = serde_json::from_str(include_str!("fixtures/release-77-retry.json"))
        .expect("release 77 retry shape");
    saved["legacyDigest"] = json!("0".repeat(64));
    write_saved_job(dir.path(), "dashboard-job-expanded.json", &saved);
    let loaded = storage::load(dir.path()).expect("old retry");
    assert_eq!(loaded.expected_results, Some(2));
    assert_eq!(loaded.results.len(), 2);
    assert!(
        loaded
            .results
            .iter()
            .all(|row| row["message"] == saved["job"]["results"][0]["message"])
    );
    assert_eq!(
        retry_scope(&loaded).map(Value::Object),
        Some(json!({"alexis": ["omp", "grok-build"]}))
    );
}

fn dec23_dashboard_record(root: &std::path::Path, state: &str, with_full_scope: bool) {
    let writer =
        storage::Writer::claim(root, "01234567-0123-4123-8123-0123456789ab").expect("job lease");
    let mut job = Job::new("01234567-0123-4123-8123-0123456789ab".into(), clock());
    for host in hosts() {
        for app in rows::app_ids().filter(|app| *app != "mistral-vibe") {
            if (host.id, app) != ("ubuntu", "zcode") {
                job.results
                    .push(rows::blank(host, app, "current", "current"));
            }
        }
    }
    writer.save(&job).expect("save");
    drop(writer);
    let read = |name: &str| -> Value {
        serde_json::from_slice(
            &aac_files::read_bounded(&root.join(name), 1024 * 1024).expect("saved bytes"),
        )
        .expect("saved JSON")
    };
    let without_vibe = |scope: &mut Value| {
        for apps in scope.as_object_mut().expect("scope").values_mut() {
            apps.as_array_mut()
                .expect("apps")
                .retain(|app| app != "mistral-vibe");
        }
    };
    let mut legacy = read("dashboard-job.json");
    without_vibe(&mut legacy["fullScope"]);
    legacy["job"]["state"] = json!(state);
    let mut expanded = read("dashboard-job-expanded.json");
    expanded
        .as_object_mut()
        .expect("record")
        .remove("withMistralVibe");
    without_vibe(&mut expanded["fullScope"]);
    if !with_full_scope {
        expanded["fullScope"] = Value::Null;
    }
    for path in ["/job", "/release77/job"] {
        let view = expanded.pointer_mut(path).expect("view");
        view["expectedResults"] = json!(hosts().count() * 11);
        view["state"] = json!(state);
    }
    write_saved_job(root, "dashboard-job.json", &legacy);
    expanded["legacyDigest"] = json!(aac_core::sha256_hex(
        aac_files::read_bounded(&root.join("dashboard-job.json"), 1024 * 1024).expect("legacy")
    ));
    write_saved_job(root, "dashboard-job-expanded.json", &expanded);
}

#[test]
fn a_record_from_before_mistral_vibe_loads_and_retries_only_its_own_apps() {
    for with_full_scope in [true, false] {
        let dir = tempfile::tempdir().expect("fixture root");
        dec23_dashboard_record(dir.path(), "running", with_full_scope);
        let loaded = storage::load(dir.path()).expect("the earlier record loads");
        assert_eq!(loaded.state, "failed", "{with_full_scope}");
        assert_eq!(loaded.expected_results, Some(77), "{with_full_scope}");
        assert_eq!(loaded.results.len(), 77, "{with_full_scope}");
        assert_eq!(
            retry_scope(&loaded).map(Value::Object),
            Some(json!({"ubuntu": ["zcode"]})),
            "{with_full_scope}"
        );
    }
}

#[test]
fn a_legacy_full_job_reconstructs_its_scope_from_the_recorded_hosts() {
    let dir = tempfile::tempdir().expect("fixture root");
    let saved = json!({"job": {
        "id": "01234567-0123-4123-8123-0123456789ab",
        "state": "running",
        "startedAt": clock(),
        "hosts": {"ubuntu": host_progress("running")},
        "expectedResults": 10,
        "results": [],
    }});
    write_saved_job(dir.path(), "dashboard-job.json", &saved);
    let loaded = storage::load(dir.path()).expect("projected job");
    assert_eq!(loaded.state, "failed");
    assert_eq!(loaded.expected_results, Some(10));
    assert_eq!(loaded.results.len(), 10);
    assert!(
        loaded
            .results
            .iter()
            .all(|row| row["platform"] == "ubuntu" && row["status"] == "unknown")
    );
}

#[test]
fn an_interrupted_full_job_keeps_its_whole_scope_when_the_expanded_file_is_lost() {
    let dir = tempfile::tempdir().expect("fixture root");
    let root = dir.path().join("work");
    let writer =
        storage::Writer::claim(&root, "01234567-0123-4123-8123-0123456789ab").expect("job writer");
    let mut job = Job::new("01234567-0123-4123-8123-0123456789ab".into(), clock());
    let ubuntu = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    job.results
        .push(rows::blank(ubuntu, "omp", "current", "current"));
    writer.save(&job).expect("save both views");
    std::fs::remove_file(root.join("dashboard-job-expanded.json")).expect("lose expanded file");
    drop(writer);
    let recovered = storage::load(&root).expect("legacy file has the original scope");
    assert_eq!(recovered.state, "failed");
    assert_eq!(recovered.expected_results, Some(expected_results()));
    assert_eq!(recovered.results.len(), expected_results());
    let retry = retry_scope(&recovered).expect("missing rows can be retried");
    assert_eq!(retry.len(), hosts().count());
    assert_eq!(
        retry["alexis"].as_array().expect("Alexis apps").len(),
        rows::app_ids().count()
    );
    assert!(
        !retry["ubuntu"]
            .as_array()
            .expect("Ubuntu apps")
            .contains(&json!("omp"))
    );
}

#[test]
fn a_scoped_job_with_a_missing_host_map_entry_is_damaged() {
    let dir = tempfile::tempdir().expect("fixture root");
    let saved = json!({"job": {
        "id": "01234567-0123-4123-8123-0123456789ab",
        "state": "running",
        "startedAt": clock(),
        "scope": {"ubuntu": ["omp"]},
        "hosts": {},
        "expectedResults": 1,
        "results": [],
    }});
    write_saved_job(dir.path(), "dashboard-job.json", &saved);
    assert!(storage::load(dir.path()).is_none());
}

fn legacy_fallback_with_written_scope(job: &Job) -> Job {
    let mut recovered = None;
    for stale in [false, true] {
        let dir = tempfile::tempdir().expect("fixture root");
        let root = dir.path().join("work");
        let previous = Job::new("fedcba98-7654-4321-8765-4321098765ab".into(), clock());
        let writer = storage::Writer::claim(&root, &previous.id).expect("previous writer");
        writer.save(&previous).expect("save previous job");
        drop(writer);
        let expanded_path = root.join("dashboard-job-expanded.json");
        let previous_expanded =
            aac_files::read_bounded(&expanded_path, 1024 * 1024).expect("previous expanded bytes");
        let writer = storage::Writer::claim(&root, &job.id).expect("job writer");
        writer.save(job).expect("save both views");
        if stale {
            std::fs::write(&expanded_path, &previous_expanded).expect("restore stale copy");
        } else {
            std::fs::remove_file(&expanded_path).expect("lose expanded file");
        }
        drop(writer);
        let legacy_path = root.join("dashboard-job.json");
        let legacy = aac_files::read_bounded(&legacy_path, 65_536).expect("legacy projection");
        let loaded = storage::load(&root).expect("usable legacy projection");
        assert_eq!(loaded.id, job.id);
        assert_eq!(
            aac_files::read_bounded(&legacy_path, 65_536).expect("legacy copy after read"),
            legacy
        );
        if stale {
            assert_eq!(
                aac_files::read_bounded(&expanded_path, 1024 * 1024)
                    .expect("expanded copy after read"),
                previous_expanded
            );
            let absent: Job = recovered.expect("missing copy was tested first");
            assert_eq!(loaded.state, absent.state);
            assert_eq!(loaded.results, absent.results);
            assert_eq!(loaded.expected_results, absent.expected_results);
        } else {
            assert!(!expanded_path.exists());
        }
        assert!(!root.join("dashboard-update.lock").exists());
        recovered = Some(loaded);
    }
    recovered.expect("legacy fallback was tested")
}

#[test]
fn legacy_fallback_keeps_only_saved_results_while_the_writer_is_active() {
    let dir = tempfile::tempdir().expect("fixture root");
    let root = dir.path().join("work");
    let writer =
        storage::Writer::claim(&root, "01234567-0123-4123-8123-0123456789ab").expect("job writer");
    let ubuntu = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    let mut job = Job::new("01234567-0123-4123-8123-0123456789ab".into(), clock());
    job.results = vec![
        rows::blank(ubuntu, "omp", "current", "current"),
        rows::blank(ubuntu, "zcode", "current", "current"),
    ];
    writer.save(&job).expect("save both views");
    std::fs::remove_file(root.join("dashboard-job-expanded.json")).expect("lose expanded file");

    let loaded = storage::load(&root).expect("usable legacy projection");
    assert!(loaded.running());
    assert_eq!(loaded.expected_results, Some(expected_results()));
    assert_eq!(
        loaded.results.len(),
        2,
        "running progress must count saved rows"
    );
    assert_eq!(loaded.results, job.results);
    drop(writer);
}

#[test]
fn legacy_fallback_does_not_synthesize_an_acp_result_or_retry() {
    let scope = Map::from_iter([("ubuntu".into(), json!([RETIRED_APP_UPDATE]))]);
    let job = Job::retry(
        "01234567-0123-4123-8123-0123456789ab".into(),
        clock(),
        scope.clone(),
    );
    let loaded = legacy_fallback_with_written_scope(&job);
    assert_eq!(loaded.state, "failed");
    assert_eq!(loaded.expected_results, Some(0));
    assert!(loaded.results.is_empty());
    assert!(retry_scope(&loaded).is_none());
}

#[test]
fn legacy_fallback_recovers_mixed_retry_rows_without_replacing_saved_results() {
    let scope = Map::from_iter([
        ("alexis".into(), json!(["omp", "grok-build"])),
        ("ubuntu".into(), json!(["omp", RETIRED_APP_UPDATE])),
    ]);
    let mut job = Job::retry(
        "01234567-0123-4123-8123-0123456789ab".into(),
        clock(),
        scope,
    );
    let ubuntu = hosts().find(|host| host.id == "ubuntu").expect("Ubuntu");
    let recorded = rows::blank(ubuntu, "omp", "current", "current");
    job.results.push(recorded.clone());
    let loaded = legacy_fallback_with_written_scope(&job);
    assert_eq!(loaded.state, "failed");
    assert_eq!(loaded.expected_results, Some(3));
    assert_eq!(loaded.results.len(), 3);
    assert!(loaded.results.contains(&recorded));
    assert!(
        loaded
            .results
            .iter()
            .filter(|row| **row != recorded)
            .all(|row| row["status"] == "unknown")
    );
    assert_eq!(
        retry_scope(&loaded).map(Value::Object),
        Some(json!({"alexis": ["omp", "grok-build"]}))
    );
}

#[test]
fn legacy_fallback_recovers_finished_full_jobs_without_guessing_lost_results() {
    let mut job = Job::new("01234567-0123-4123-8123-0123456789ab".into(), clock());
    for host in hosts() {
        for app in rows::app_ids() {
            job.results
                .push(rows::blank(host, app, "current", "current"));
        }
    }
    job.finish();
    let loaded = legacy_fallback_with_written_scope(&job);
    assert_eq!(loaded.state, "completed");
    assert_eq!(loaded.finished_at, job.finished_at);
    assert_eq!(loaded.expected_results, Some(expected_results()));
    assert_eq!(loaded.results.len(), expected_results());
    let retry = retry_scope(&loaded).expect("missing rows can be retried");
    for host in hosts() {
        let apps: Vec<_> = rows::app_ids()
            .filter(|app| !host.legacy || !rows::legacy(app))
            .collect();
        assert_eq!(retry[host.id], json!(apps));
        for app in rows::app_ids() {
            let row = &loaded.results[loaded.has(host, app).expect("in-scope row")];
            if host.legacy && rows::legacy(app) {
                assert_eq!(row["status"], "current");
            } else {
                assert_eq!(row, &rows::blank(host, app, "unknown", "host_unknown"));
            }
        }
    }
}

#[test]
fn legacy_fallback_rejects_a_damaged_retry_projection() {
    let dir = tempfile::tempdir().expect("fixture root");
    let writer = storage::Writer::claim(dir.path(), "01234567-0123-4123-8123-0123456789ab")
        .expect("job writer");
    let scope = Map::from_iter([("ubuntu".into(), json!(["omp", RETIRED_APP_UPDATE]))]);
    let job = Job::retry(
        "01234567-0123-4123-8123-0123456789ab".into(),
        clock(),
        scope,
    );
    writer.save(&job).expect("save both views");
    drop(writer);
    let bytes = aac_files::read_bounded(&dir.path().join("dashboard-job.json"), 65_536)
        .expect("legacy projection");
    let mut damaged: Value = serde_json::from_slice(&bytes).expect("job JSON");
    damaged["job"]["scope"] = json!({"ubuntu": ["zcode"]});
    write_saved_job(dir.path(), "dashboard-job.json", &damaged);
    assert!(storage::load(dir.path()).is_none());
}

const JOURNAL_JOB: &str = "10234567-0123-4123-8123-0123456789ab";
const NEXT_JOURNAL_JOB: &str = "20234567-0123-4123-8123-0123456789ab";
const LEGACY_JOURNAL: &str = "dashboard-job.json";
const EXPANDED_JOURNAL: &str = "dashboard-job-expanded.json";

fn journal_host(id: &str) -> Host {
    hosts().find(|host| host.id == id).expect("fixture host")
}

fn recorded_row<'a>(job: &'a Job, host: Host, app: &str) -> &'a Value {
    &job.results[job.has(host, app).expect("saved row")]
}

fn journal_capacity_job() -> Job {
    let mut job = Job::new(JOURNAL_JOB.into(), clock());
    let mut targets_left = 593;
    for host in hosts() {
        for app in rows::app_ids() {
            let count = if ["ubuntu", "nas1"].contains(&host.id)
                && [
                    "antigravity-cli",
                    "muse-code",
                    "omp",
                    "codex-cli",
                    "claude-code",
                ]
                .contains(&app)
            {
                let count = targets_left.min(60);
                targets_left -= count;
                count
            } else {
                0
            };
            let targets: Vec<_> = (0..count)
                .map(|n| {
                    json!({
                        "kind":"tmux",
                        "server":format!("ccs-updates-{n:012x}"),
                        "session":format!("ccs-updated-{app}-{}", n + 1)
                    })
                })
                .collect();
            let updated = count > 0 || (host.id == "windows" && app == "zcode");
            let state = if updated { "updated" } else { "current" };
            let row = rows::normalize(
                host,
                app,
                &json!({
                    "appId":app, "platform":host.os, "status":state, "messageCode":state,
                    "version":updated.then_some("1.1"), "previousVersion":updated.then_some("1.0"),
                    "manager":updated.then_some("npm"), "updateAttempted":updated,
                    "restartedProcesses":count, "restartTargets": targets,
                }),
            )
            .unwrap_or_else(|| panic!("valid normalized target row for {} {app}", host.id));
            assert_eq!(
                row["restartTargets"].as_array().expect("targets").len(),
                count
            );
            job.results.push(row);
        }
    }
    assert_eq!(targets_left, 0);
    assert_eq!(job.results.len(), 84);
    job.finish();
    job
}

#[test]
fn journal_recovery_preserves_release_78_checkpoint_capacity() {
    let dir = tempfile::tempdir().expect("fixture root");
    let writer = storage::Writer::claim(dir.path(), JOURNAL_JOB).expect("job lease");
    let job = journal_capacity_job();
    writer
        .save(&job)
        .expect("release 78 could save this checkpoint");
    drop(writer);
    let legacy = std::fs::read(dir.path().join(LEGACY_JOURNAL)).expect("rollback projection");
    assert!(
        (64_500..=65_536).contains(&legacy.len()),
        "{} bytes",
        legacy.len()
    );
    let saved = storage::load(dir.path()).expect("completed checkpoint");
    assert_eq!(saved.state, "completed");
    assert_eq!(saved.results.len(), 84);
    assert_eq!(
        saved
            .results
            .iter()
            .map(|row| row["restartTargets"].as_array().expect("targets").len())
            .sum::<usize>(),
        593
    );
    assert_eq!(
        recorded_row(&saved, journal_host("windows"), "zcode")["status"],
        "updated"
    );
    assert!(retry_scope(&saved).is_none());
}

#[test]
fn journal_recovery_keeps_older_expanded_and_newer_legacy_results_for_one_job() {
    let dir = tempfile::tempdir().expect("fixture root");
    let writer = storage::Writer::claim(dir.path(), JOURNAL_JOB).expect("job lease");
    let mut job = Job::new(JOURNAL_JOB.into(), clock());
    let alexis = journal_host("alexis");
    let ubuntu = journal_host("ubuntu");
    job.results
        .push(rows::blank(alexis, "omp", "current", "current"));
    writer.save(&job).expect("first checkpoint");
    let expanded = dir.path().join(EXPANDED_JOURNAL);
    let previous = std::fs::read(&expanded).expect("previous expanded bytes");
    job.results
        .push(rows::blank(ubuntu, "zcode", "current", "current"));
    writer.save(&job).expect("second checkpoint");
    std::fs::write(expanded, previous).expect("interrupt between replacements");
    drop(writer);

    let saved = storage::load(dir.path()).expect("interrupted job");
    assert_eq!(saved.state, "failed");
    assert_eq!(recorded_row(&saved, ubuntu, "zcode")["status"], "current");
    assert_eq!(recorded_row(&saved, alexis, "omp")["status"], "current");
    let retry = retry_scope(&saved).expect("other rows are unknown");
    assert!(
        !retry["alexis"]
            .as_array()
            .expect("retry apps")
            .contains(&json!("omp"))
    );
    assert!(
        !retry["ubuntu"]
            .as_array()
            .expect("retry apps")
            .contains(&json!("zcode"))
    );
}

#[test]
fn journal_recovery_does_not_attach_a_new_lease_to_the_previous_job() {
    let dir = tempfile::tempdir().expect("fixture root");
    let old = storage::Writer::claim(dir.path(), JOURNAL_JOB).expect("first lease");
    old.save(&Job::new(JOURNAL_JOB.into(), clock()))
        .expect("interrupted job");
    drop(old);
    assert_eq!(storage::load(dir.path()).expect("orphan").state, "failed");

    let _new = storage::Writer::claim(dir.path(), NEXT_JOURNAL_JOB).expect("new lease");
    let saved = storage::load(dir.path()).expect("previous job");
    assert_eq!(saved.id, JOURNAL_JOB);
    assert_eq!(saved.state, "failed");
}

#[test]
fn journal_recovery_rechecks_a_terminal_save_during_a_read() {
    let dir = tempfile::tempdir().expect("fixture root");
    let writer = storage::Writer::claim(dir.path(), JOURNAL_JOB).expect("job lease");
    let ubuntu = journal_host("ubuntu");
    let mut job = Job::retry(
        JOURNAL_JOB.into(),
        clock(),
        Map::from_iter([(ubuntu.id.into(), json!(["zcode"]))]),
    );
    writer.save(&job).expect("running checkpoint");

    let mut writer = Some(writer);
    let saved = storage::load_with_checkpoint(dir.path(), || {
        let Some(writer) = writer.take() else {
            return;
        };
        job.results
            .push(rows::blank(ubuntu, "zcode", "current", "current"));
        job.host_done(ubuntu);
        job.finish();
        writer.save(&job).expect("terminal checkpoint");
        drop(writer);
    })
    .expect("job");
    assert_eq!(saved.state, "completed");
    assert_eq!(recorded_row(&saved, ubuntu, "zcode")["status"], "current");
    assert!(retry_scope(&saved).is_none());
}

#[test]
fn journal_recovery_reclaims_a_legacy_identity_free_marker_for_a_reused_pid() {
    let dir = tempfile::tempdir().expect("fixture root");
    let writer = storage::Writer::claim(dir.path(), JOURNAL_JOB).expect("job lease");
    writer
        .save(&Job::new(JOURNAL_JOB.into(), clock()))
        .expect("running job");
    drop(writer);
    let marker = dir.path().join("dashboard-update.lock");
    let now = std::time::SystemTime::now();
    let day_old = now
        .checked_sub(Duration::from_secs(86_400))
        .expect("old date");
    let marker_file = std::fs::File::create(&marker).expect("fixture marker");
    std::io::Write::write_all(
        &mut &marker_file,
        &serde_json::to_vec(&json!({
            "pid":std::process::id(), "identity":null
        }))
        .expect("legacy lease bytes"),
    )
    .expect("legacy marker");
    marker_file
        .set_times(std::fs::FileTimes::new().set_modified(day_old))
        .expect("stale publication date");
    drop(marker_file);

    assert_eq!(storage::load(dir.path()).expect("orphan").state, "failed");
    let _new = storage::Writer::claim(dir.path(), NEXT_JOURNAL_JOB)
        .expect("unrelated PID cannot keep the lease");
}

#[test]
fn journal_recovery_keeps_a_result_missing_from_a_damaged_full_scope() {
    let dir = tempfile::tempdir().expect("fixture root");
    let writer = storage::Writer::claim(dir.path(), JOURNAL_JOB).expect("job lease");
    let ubuntu = journal_host("ubuntu");
    let mut job = Job::new(JOURNAL_JOB.into(), clock());
    job.results
        .push(rows::blank(ubuntu, "omp", "current", "current"));
    writer.save(&job).expect("checkpoint");
    drop(writer);
    std::fs::remove_file(dir.path().join(EXPANDED_JOURNAL)).expect("lose expanded copy");
    let legacy = dir.path().join(LEGACY_JOURNAL);
    let mut saved: Value =
        serde_json::from_slice(&std::fs::read(&legacy).expect("legacy")).expect("journal");
    saved["fullScope"]["ubuntu"]
        .as_array_mut()
        .expect("Ubuntu scope")
        .retain(|app| app != "omp");
    std::fs::write(&legacy, serde_json::to_vec(&saved).expect("damaged JSON"))
        .expect("damaged scope");

    let saved = storage::load(dir.path()).expect("recover saved facts");
    assert_eq!(saved.expected_results, Some(84));
    assert_eq!(recorded_row(&saved, ubuntu, "omp")["status"], "current");
    assert!(
        !retry_scope(&saved).expect("unknown rows")["ubuntu"]
            .as_array()
            .expect("retry apps")
            .contains(&json!("omp"))
    );
}

#[tokio::test]
async fn journal_recovery_does_not_publish_an_unsaved_terminal_result() {
    let dir = tempfile::tempdir().expect("fixture root");
    let (send, mut events) = mpsc::unbounded_channel();
    let service = AppUpdates::with_events(
        dir.path().to_owned(),
        Arc::new(crate::agent_transport::Agents::with_default(
            dir.path().into(),
            true,
        )),
        Some(Box::new(move |event| {
            send.send(event).expect("event receiver");
        })),
    );
    let root = dir.path().join("app-updates");
    let lease = storage::Writer::claim(&root, JOURNAL_JOB).expect("job lease");
    let ubuntu = journal_host("ubuntu");
    let mut job = Job::retry(
        JOURNAL_JOB.into(),
        clock(),
        Map::from_iter([(ubuntu.id.into(), json!(["zcode"]))]),
    );
    lease.save(&job).expect("running checkpoint");
    std::fs::remove_file(root.join(LEGACY_JOURNAL)).expect("remove checkpoint path");
    std::fs::create_dir(root.join(LEGACY_JOURNAL)).expect("block checkpoint replacement");
    job.results
        .push(rows::blank(ubuntu, "zcode", "current", "current"));
    job.host_done(ubuntu);
    let cancel = CancellationToken::new();
    *service.active.lock().await = Some(Active {
        published: job.clone(),
        job,
        lease,
        cancel: cancel.clone(),
    });
    tokio::time::timeout(
        Duration::from_secs(30),
        service
            .clone()
            .execute(JOURNAL_JOB.into(), cancel, Some(Map::new())),
    )
    .await
    .expect("synthetic completion must not dispatch an installer");

    while let Ok(event) = events.try_recv() {
        assert_ne!(
            serde_json::to_value(event).expect("progress event")["job"]["state"],
            "completed"
        );
    }
    assert_ne!(service.status().await.body["job"]["state"], "completed");
}

#[tokio::test]
async fn failed_cancel_checkpoint_returns_only_the_published_job() {
    let dir = tempfile::tempdir().expect("fixture root");
    let root = dir.path().join("app-updates");
    let lease = storage::Writer::claim(&root, JOURNAL_JOB).expect("job lease");
    let service = AppUpdates::new(dir.path().to_owned());
    let published = Job::new(JOURNAL_JOB.into(), clock());
    lease.save(&published).expect("saved job");
    let expanded = root.join(EXPANDED_JOURNAL);
    std::fs::remove_file(&expanded).expect("remove expanded checkpoint");
    std::fs::create_dir(&expanded).expect("block the checkpoint write");
    let mut job = published.clone();
    let ubuntu = journal_host("ubuntu");
    job.results
        .push(rows::blank(ubuntu, "zcode", "current", "current"));
    let cancel = CancellationToken::new();
    *service.active.try_lock().expect("install fixture job") = Some(Active {
        published,
        job,
        lease,
        cancel: cancel.clone(),
    });

    tokio::time::timeout(Duration::from_secs(30), async {
        let saved = service.status().await.body["job"].clone();
        let reply = service.cancel().await;
        assert_eq!(reply.status, 202);
        assert_eq!(reply.body["cancelling"], true);
        assert!(cancel.is_cancelled());
        assert_eq!(reply.body["job"], saved);
        assert_eq!(service.status().await.body["job"], saved);
    })
    .await
    .expect("cancellation and status must finish within 30 seconds");
}

#[test]
fn journal_recovery_uses_an_expanded_checkpoint_ahead_of_its_rollback_projection() {
    let dir = tempfile::tempdir().expect("fixture root");
    let writer = storage::Writer::claim(dir.path(), JOURNAL_JOB).expect("job lease");
    let alexis = journal_host("alexis");
    let ubuntu = journal_host("ubuntu");
    let scope = Map::from_iter([
        (alexis.id.into(), json!(["omp"])),
        (ubuntu.id.into(), json!(["zcode"])),
    ]);
    let mut job = Job::retry(JOURNAL_JOB.into(), clock(), scope);
    writer.save(&job).expect("running checkpoint");
    let legacy = dir.path().join(LEGACY_JOURNAL);
    let previous = std::fs::read(&legacy).expect("old projection");
    for (host, app) in [(alexis, "omp"), (ubuntu, "zcode")] {
        job.results
            .push(rows::blank(host, app, "current", "current"));
        job.host_done(host);
    }
    job.finish();
    writer.save(&job).expect("commit final expanded checkpoint");
    std::fs::write(&legacy, &previous).expect("interrupt before projection replacement");
    drop(writer);

    let saved = storage::load(dir.path()).expect("job");
    assert_eq!(saved.state, "completed");
    assert_eq!(saved.results, job.results);
    assert!(retry_scope(&saved).is_none());
    assert_eq!(
        std::fs::read(legacy).expect("unchanged projection"),
        previous
    );
}

#[test]
fn a_failed_second_checkpoint_write_keeps_the_expanded_omp_result() {
    let dir = tempfile::tempdir().expect("fixture root");
    let writer = storage::Writer::claim(dir.path(), JOURNAL_JOB).expect("job lease");
    let alexis = journal_host("alexis");
    let ubuntu = journal_host("ubuntu");
    let scope = Map::from_iter([
        (alexis.id.into(), json!(["omp"])),
        (ubuntu.id.into(), json!(["zcode"])),
    ]);
    let mut job = Job::retry(JOURNAL_JOB.into(), clock(), scope);
    writer.save(&job).expect("running OMP checkpoint");
    let legacy = dir.path().join(LEGACY_JOURNAL);
    let before = std::fs::read(&legacy).expect("prior rollback projection");
    job.results
        .push(rows::blank(alexis, "omp", "current", "current"));
    job.host_done(alexis);
    let previous = dir.path().join("previous-projection");
    writer
        .save_before_projection(&job, || {
            std::fs::rename(&legacy, &previous).expect("set the previous projection aside");
            std::fs::create_dir(&legacy).expect("block the next atomic projection write");
        })
        .expect_err("the actual projection write must fail when the destination is a directory");
    assert!(
        legacy.is_dir(),
        "the failed write left the blocked destination untouched"
    );
    std::fs::remove_dir(&legacy).expect("unblock the projection");
    std::fs::rename(previous, &legacy).expect("restore the old projection");
    drop(writer);
    assert_eq!(
        std::fs::read(legacy).expect("preserved rollback projection"),
        before
    );

    let saved = storage::load(dir.path()).expect("recover the newer expanded checkpoint");
    assert_eq!(recorded_row(&saved, alexis, "omp")["status"], "current");
    let retry = retry_scope(&saved).expect("the unfinished Ubuntu result can be retried");
    assert!(retry.get("alexis").is_none());
    assert_eq!(retry["ubuntu"], json!(["zcode"]));
}

#[test]
fn journal_recovery_replaces_an_older_result_with_the_newer_legacy_row() {
    let dir = tempfile::tempdir().expect("fixture root");
    let writer = storage::Writer::claim(dir.path(), JOURNAL_JOB).expect("job lease");
    let alexis = journal_host("alexis");
    let ubuntu = journal_host("ubuntu");
    let scope = Map::from_iter([
        (alexis.id.into(), json!(["omp"])),
        (ubuntu.id.into(), json!(["zcode"])),
    ]);
    let mut job = Job::retry(JOURNAL_JOB.into(), clock(), scope);
    job.results
        .push(rows::blank(alexis, "omp", "current", "current"));
    job.results
        .push(rows::blank(ubuntu, "zcode", "failed", "update_failed"));
    writer.save(&job).expect("first checkpoint");
    let expanded = dir.path().join(EXPANDED_JOURNAL);
    let previous = std::fs::read(&expanded).expect("old expanded checkpoint");
    job.results[1] = rows::blank(ubuntu, "zcode", "current", "current");
    job.finish();
    writer.save(&job).expect("save final results");
    std::fs::write(expanded, previous).expect("older-format interrupted checkpoint");
    drop(writer);

    let saved = storage::load(dir.path()).expect("job");
    assert_eq!(saved.state, "completed");
    assert_eq!(saved.results, job.results);
    assert!(retry_scope(&saved).is_none());
}

#[test]
fn journal_recovery_does_not_merge_a_checkpoint_from_another_job() {
    let dir = tempfile::tempdir().expect("fixture root");
    let alexis = journal_host("alexis");
    let writer = storage::Writer::claim(dir.path(), JOURNAL_JOB).expect("first job lease");
    let mut old = Job::new(JOURNAL_JOB.into(), clock());
    old.results
        .push(rows::blank(alexis, "omp", "current", "current"));
    writer.save(&old).expect("first job");
    let expanded = dir.path().join(EXPANDED_JOURNAL);
    let previous = std::fs::read(&expanded).expect("first expanded job");
    drop(writer);

    let writer = storage::Writer::claim(dir.path(), NEXT_JOURNAL_JOB).expect("second job lease");
    writer
        .save(&Job::new(NEXT_JOURNAL_JOB.into(), clock()))
        .expect("second job");
    std::fs::write(expanded, previous).expect("interrupt before second job companion");
    drop(writer);

    let saved = storage::load(dir.path()).expect("job");
    assert_eq!(saved.id, NEXT_JOURNAL_JOB);
    assert_eq!(recorded_row(&saved, alexis, "omp")["status"], "unknown");
    assert!(
        retry_scope(&saved).expect("interrupted rows")["alexis"]
            .as_array()
            .expect("retry apps")
            .contains(&json!("omp"))
    );
}

#[test]
fn journal_recovery_checks_the_real_writer_identity_and_job_generation() {
    let dir = tempfile::tempdir().expect("fixture root");
    let writer = storage::Writer::claim(dir.path(), JOURNAL_JOB).expect("job lease");
    writer
        .save(&Job::new(JOURNAL_JOB.into(), clock()))
        .expect("running job");
    let path = dir.path().join("dashboard-update.lock");
    let mut marker: Value =
        serde_json::from_slice(&std::fs::read(&path).expect("real marker bytes"))
            .expect("marker JSON");
    assert_eq!(marker["pid"], std::process::id());
    assert_eq!(marker["jobId"], JOURNAL_JOB);
    let identity = marker["identity"].as_str().expect("platform fingerprint");
    assert!(!identity.is_empty());
    #[cfg(windows)]
    assert!(identity.starts_with("windows:"));
    #[cfg(target_os = "macos")]
    assert!(identity.starts_with("mac:"));
    assert!(storage::load(dir.path()).expect("live writer").running());
    drop(writer);

    marker["identity"] = json!("previous-process-with-the-same-pid");
    std::fs::write(
        path,
        serde_json::to_vec(&marker).expect("reused PID marker"),
    )
    .expect("stale marker");
    assert_eq!(
        storage::load(dir.path()).expect("orphaned journal").state,
        "failed"
    );
    let _new = storage::Writer::claim(dir.path(), NEXT_JOURNAL_JOB)
        .expect("new writer reclaims stale PID");
}

#[test]
fn journal_recovery_accepts_a_live_release_78_style_lease() {
    let dir = tempfile::tempdir().expect("fixture root");
    let writer = storage::Writer::claim(dir.path(), JOURNAL_JOB).expect("job lease");
    let marker_path = dir.path().join("dashboard-update.lock");
    let mut marker: Value =
        serde_json::from_slice(&std::fs::read(&marker_path).expect("real marker"))
            .expect("marker JSON");
    drop(writer);

    marker
        .as_object_mut()
        .expect("lease fields")
        .remove("jobId");
    #[cfg(not(target_os = "linux"))]
    {
        marker["identity"] = Value::Null;
    }
    let lease = aac_files::presence::Presence::claim(
        &marker_path,
        &serde_json::to_vec(&marker).expect("legacy marker"),
    )
    .expect("release 78 style lease");
    let saved = json!({"job": {
        "id": JOURNAL_JOB,
        "state": "running",
        "startedAt": clock(),
        "scope": {"ubuntu": ["zcode"]},
        "hosts": {"ubuntu": {"state":"running","currentApp":"zcode","phase":"checking"}},
        "expectedResults": 1,
        "results": [],
    }});
    write_saved_job(dir.path(), LEGACY_JOURNAL, &saved);
    assert!(
        storage::load(dir.path())
            .expect("live legacy job")
            .running()
    );
    assert!(storage::Writer::claim(dir.path(), NEXT_JOURNAL_JOB).is_err());
    drop(lease);
    assert_eq!(
        storage::load(dir.path())
            .expect("interrupted legacy job")
            .state,
        "failed"
    );
}

fn assert_orphaned_lease_is_reclaimed(pid: u32, published: std::time::SystemTime) {
    let dir = tempfile::tempdir().expect("fixture root");
    let writer = storage::Writer::claim(dir.path(), JOURNAL_JOB).expect("job lease");
    let ubuntu = journal_host("ubuntu");
    let mut job = Job::retry(
        JOURNAL_JOB.into(),
        clock(),
        Map::from_iter([(ubuntu.id.into(), json!(["omp", "zcode"]))]),
    );
    job.results
        .push(rows::blank(ubuntu, "omp", "current", "current"));
    writer.save(&job).expect("running checkpoint");
    drop(writer);

    for contents in [
        json!({"pid":pid, "identity":"previous-writer", "jobId":JOURNAL_JOB}),
        json!({"pid":pid, "identity":null}),
    ] {
        let path = dir.path().join("dashboard-update.lock");
        write_saved_job(dir.path(), "dashboard-update.lock", &contents);
        let marker = std::fs::OpenOptions::new()
            .write(true)
            .open(path)
            .expect("marker");
        marker
            .set_times(std::fs::FileTimes::new().set_modified(published))
            .expect("marker time");
        drop(marker);

        let saved = storage::load(dir.path()).expect("foreign PID must not hide the saved job");
        assert_eq!(saved.state, "failed", "{contents}");
        assert_eq!(recorded_row(&saved, ubuntu, "omp")["status"], "current");
        assert_eq!(
            retry_scope(&saved),
            Some(Map::from_iter([(ubuntu.id.into(), json!(["zcode"]))]))
        );
        let _new = storage::Writer::claim(dir.path(), NEXT_JOURNAL_JOB)
            .expect("foreign PID must not block the next writer");
    }
}

#[test]
fn journal_recovery_reclaims_the_pid_one_lease() {
    assert_orphaned_lease_is_reclaimed(1, std::time::UNIX_EPOCH);
}

#[cfg(windows)]
#[test]
fn journal_recovery_reclaims_a_windows_system_process_lease() {
    assert_orphaned_lease_is_reclaimed(4, std::time::UNIX_EPOCH);
}

#[test]
fn journal_recovery_rechecks_a_changed_journal_when_the_lease_is_still_missing() {
    let dir = tempfile::tempdir().expect("fixture root");
    let writer = storage::Writer::claim(dir.path(), JOURNAL_JOB).expect("first job lease");
    writer
        .save(&Job::new(JOURNAL_JOB.into(), clock()))
        .expect("interrupted checkpoint");
    drop(writer);

    let mut replace = Some(|| {
        let writer =
            storage::Writer::claim(dir.path(), NEXT_JOURNAL_JOB).expect("second job lease");
        let ubuntu = journal_host("ubuntu");
        let mut job = Job::retry(
            NEXT_JOURNAL_JOB.into(),
            clock(),
            Map::from_iter([(ubuntu.id.into(), json!(["zcode"]))]),
        );
        job.results
            .push(rows::blank(ubuntu, "zcode", "current", "current"));
        job.host_done(ubuntu);
        job.finish();
        writer.save(&job).expect("completed replacement checkpoint");
    });
    let saved = storage::load_with_checkpoint(dir.path(), || {
        if let Some(replace) = replace.take() {
            replace();
        }
    })
    .expect("job");

    assert_eq!(saved.id, NEXT_JOURNAL_JOB);
    assert_eq!(saved.state, "completed");
    assert!(retry_scope(&saved).is_none());
}

#[test]
fn journal_recovery_resamples_a_changed_lease_when_the_journal_is_unchanged() {
    let dir = tempfile::tempdir().expect("fixture root");
    let writer = storage::Writer::claim(dir.path(), JOURNAL_JOB).expect("job lease");
    writer
        .save(&Job::new(JOURNAL_JOB.into(), clock()))
        .expect("running checkpoint");
    let mut writer = Some(writer);
    let mut observations = 0;
    let saved = storage::load_with_checkpoint(dir.path(), || {
        observations += 1;
        drop(writer.take());
    })
    .expect("interrupted job");

    assert_eq!(
        observations, 2,
        "the reader must observe a stable lease before reporting interruption"
    );
    assert_eq!(saved.id, JOURNAL_JOB);
    assert_eq!(saved.state, "failed");
}
