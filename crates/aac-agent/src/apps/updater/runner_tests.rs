#![cfg(test)]
//! The in-agent app run: its lock, cancel and deadline, the U13 row whitelist and
//! the token scrub (Python `scrub`'s `_SECRET_PATTERNS`, minimal).
use super::*;
use serde_json::json;

fn job<'a>(root: &'a Path, platform: Platform, cancelled: bool) -> Job<'a> {
    Job {
        host: crate::apps::updater::tests::host(root, platform),
        state: root,
        platform,
        shared: Arc::new(Shared::default()),
        deadline: Instant::now() + Duration::from_secs(60),
        t3_row: None,
        cancelled: Arc::new(move || cancelled),
    }
}

#[test]
fn scrub_redacts_token_like_strings_and_keeps_ordinary_words() {
    for (input, expected) in [
        (
            "Authorization: Bearer abc.def-123",
            "Authorization: <redacted>",
        ),
        ("bearer abcdefgh12345678", "bearer <redacted>"),
        ("api_key=sk-live-123 rest", "api_key=<redacted>"),
        (
            "token eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.sig",
            "token <redacted>",
        ),
        ("ghp_abcdefghijklmnop1234", "<redacted>"),
        ("AKIAABCDEFGHIJKLMNOP", "<redacted>"),
        (
            "https://user:pass@example.com/path?x=1",
            "https://example.com/path",
        ),
        ("mail someone@example.com now", "mail <email> now"),
        ("0123456789abcdef0123456789abcdef", "<redacted>"),
        ("~/.local/bin/codex", "~/.local/bin/codex"),
        ("restart_context", "restart_context"),
    ] {
        assert_eq!(scrub(input), expected, "{input}");
    }
    assert_eq!(scrub(&"a".repeat(5000)), "<redacted><redacted>");
}

#[test]
fn sanitize_keeps_only_wire_fields_and_scrubs_diagnostics() {
    let row = json!({
        "appId": "omp", "platform": "ubuntu", "status": "failed", "previousVersion": "1",
        "version": "1", "manager": "native", "messageCode": "update_failed",
        "updateAttempted": true, "restartedProcesses": 0, "quotaReset": "5 PM",
        "output": "secret installer output",
        "diagnostics": {"cause": "unknown", "stderr": "leak",
                        "owner": {"path": "~/x/ghp_abcdefghijklmnop1234"}}
    });
    let clean = sanitize(row);
    assert!(clean.get("output").is_none());
    assert_eq!(clean["quotaReset"], "5 PM");
    assert!(clean["diagnostics"].get("stderr").is_none());
    assert_eq!(clean["diagnostics"]["owner"]["path"], "~/x/<redacted>");
}

#[tokio::test]
async fn a_held_app_lock_reports_busy_and_runs_nothing() {
    let root = tempfile::tempdir().expect("root");
    let _held = execution_lock(root.path(), "agent-worker-omp.lock").expect("lock");
    let (phases, _events) = tokio::sync::mpsc::unbounded_channel();
    let Outcome::Row(row) = run_app("omp", job(root.path(), Platform::Ubuntu, false), phases).await
    else {
        panic!("a row");
    };
    assert_eq!(
        (row["status"].as_str(), row["messageCode"].as_str()),
        (Some("failed"), Some("busy"))
    );
}

#[tokio::test]
async fn a_cancelled_job_skips_the_app_and_removes_its_stage() {
    let root = tempfile::tempdir().expect("root");
    let (phases, _events) = tokio::sync::mpsc::unbounded_channel();
    let Outcome::Row(row) = run_app("omp", job(root.path(), Platform::Ubuntu, true), phases).await
    else {
        panic!("a row");
    };
    assert_eq!(row["status"], "skipped");
    assert_eq!(row["messageCode"], "skipped_cancelled");
    assert!(!root.path().join("agent-staging/omp").exists());
}

#[tokio::test]
async fn an_absent_cli_is_not_installed_through_the_rust_updater() {
    let root = tempfile::tempdir().expect("root");
    let (phases, _events) = tokio::sync::mpsc::unbounded_channel();
    let Outcome::Row(row) = run_app("omp", job(root.path(), Platform::Ubuntu, false), phases).await
    else {
        panic!("a row");
    };
    assert_eq!(row["status"], "not_installed");
    assert_eq!(row["diagnostics"]["cause"], "none");
}

#[tokio::test]
async fn a_damaged_stage_is_never_removed_and_reports_readiness_unknown() {
    let root = tempfile::tempdir().expect("root");
    std::fs::create_dir_all(root.path().join("agent-staging/omp")).expect("stage");
    std::fs::write(root.path().join("agent-staging/omp/keep"), b"x").expect("file");
    let (phases, _events) = tokio::sync::mpsc::unbounded_channel();
    let Outcome::Row(row) = run_app("omp", job(root.path(), Platform::Ubuntu, false), phases).await
    else {
        panic!("a row");
    };
    assert_eq!(row["messageCode"], "readiness_unknown");
    assert!(root.path().join("agent-staging/omp/keep").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn a_grok_worker_row_carries_no_vendor_text_and_keeps_its_exit_status() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().expect("root");
    let bin = root.path().join("home/.grok/bin");
    std::fs::create_dir_all(&bin).expect("Grok folder");
    let entry = bin.join("agent-host");
    std::fs::write(
        &entry,
        "#!/bin/sh\n\
         if [ \"$1\" = \"--version\" ]; then echo 'grok 2.0.9 (a43f92cc35ed, public 1.0.100) [unified]'; exit 0; fi\n\
         echo 'Checking for updates'\n\
         echo 'error: Authorization: Bearer sk-live-abcdefghijklmnop' >&2\n\
         echo 'error: api_key=supersecretvalue123' >&2\n\
         echo 'error: could not reach the update source' >&2\n\
         exit 1\n",
    )
    .expect("fixture entry");
    std::fs::set_permissions(&entry, std::fs::Permissions::from_mode(0o700)).expect("executable");
    let (phases, _events) = tokio::sync::mpsc::unbounded_channel();
    let Outcome::Row(row) = run_app(
        "grok-build",
        job(root.path(), Platform::Ubuntu, false),
        phases,
    )
    .await
    else {
        panic!("a row");
    };
    assert_eq!(row["status"], "failed", "{row}");
    assert!(row["diagnostics"].get("output").is_none(), "{row}");
    assert_eq!(row["diagnostics"]["exitCode"], 1, "{row}");
    let text = row.to_string();
    for vendor in [
        "sk-live",
        "supersecretvalue123",
        "Authorization",
        "api_key",
        "update source",
    ] {
        assert!(!text.contains(vendor), "{vendor} in {text}");
    }
}

#[test]
fn sanitize_keeps_no_vendor_output_for_any_app() {
    for (app, output) in [
        ("grok-build", "error: could not reach the update source"),
        ("grok-build", "error: token=abcdefgh12345678"),
        ("grok-build", "line one\nline two"),
        ("omp", "error: could not reach the update source"),
    ] {
        let clean = sanitize(
            json!({"appId": app, "platform": "ubuntu", "status": "failed",
               "messageCode": "update_failed",
               "diagnostics": {"cause": "installer_failed", "output": output}}),
        );
        assert!(
            clean["diagnostics"].get("output").is_none(),
            "{app} {output:?}"
        );
        assert_eq!(clean["diagnostics"]["cause"], "installer_failed");
    }
}

#[cfg(unix)]
async fn grok_failure_row(lines: &[&str]) -> Value {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().expect("root");
    let home = root.path().join("home");
    let bin = home.join(".grok/bin");
    std::fs::create_dir_all(&bin).expect("Grok folder");
    let entry = bin.join("agent-host");
    let printed: String = lines
        .iter()
        .map(|line| {
            let line = line
                .replace("{home}", &home.display().to_string())
                .replace("{root}", &root.path().display().to_string());
            format!("printf '%s\\n' '{line}' >&2\n")
        })
        .collect();
    std::fs::write(
        &entry,
        format!(
            "#!/bin/sh\n\
             if [ \"$1\" = \"--version\" ]; then echo 'grok 2.0.9 (a43f92cc35ed, public 1.0.100) [unified]'; exit 0; fi\n\
             {printed}\
             exit 1\n"
        ),
    )
    .expect("fixture entry");
    std::fs::set_permissions(&entry, std::fs::Permissions::from_mode(0o700)).expect("executable");
    let (phases, _events) = tokio::sync::mpsc::unbounded_channel();
    let Outcome::Row(row) = run_app(
        "grok-build",
        job(root.path(), Platform::Ubuntu, false),
        phases,
    )
    .await
    else {
        panic!("a row");
    };
    assert!(row["diagnostics"].get("output").is_none(), "{row}");
    assert_eq!(row["diagnostics"]["exitCode"], 1, "{row}");
    let text = row.to_string();
    for vendor in [
        "example-user",
        "inert-fixture",
        "not writable",
        "Permission",
    ] {
        assert!(!text.contains(vendor), "{vendor} in {text}");
    }
    assert!(!text.contains(&root.path().display().to_string()), "{text}");
    row
}

#[cfg(unix)]
#[tokio::test]
async fn a_grok_worker_row_shows_nothing_from_any_recheck_line() {
    for batch in [
        &[
            "error: could not write //home/example-user/.grok/bin/agent-host",
            "error: mkdir: cannot create directory \u{2018}/home/example-user/.grok\u{2019}: Permission denied",
            "error: grok is not on PATH /usr/local/bin:/home/example-user/.grok/bin",
            "error: could not write /System/Volumes/Data/Users/example-user/.grok/x",
        ][..],
        &[
            "error: could not write /mnt/c/Users/example-user/.grok/x",
            "error: could not write /c/Users/example-user/.grok/x",
            "error: could not write /var/home/example-user/.grok/x",
            "error: could not write file:///C:/Users/example-user/.grok/x",
            "error: could not write \\??\\C:\\Users\\example-user\\.grok\\x",
            "error: cc -I/home/example-user/.grok/include",
            "error: response @/home/example-user/.grok/args",
        ][..],
        &[
            "error: profile /home/example-user --device-code \"inert-fixture-7f3a\"",
            "error: profile /Users/example-user --session-key \"inert-fixture-7f3a\"",
            "error: profile /home/example-user --credential \"inert-fixture-7f3a\"",
            "error: profile /home/example-user --authorization \"inert-fixture-7f3a\"",
            "error: /home/example-user is not writable, free some space and retry",
            "\terror: could not replace the binary in {home}//.grok/bin",
        ][..],
    ] {
        let row = grok_failure_row(batch).await;
        assert_eq!(row["status"], "failed", "{row}");
    }
}

#[cfg(unix)]
async fn grok_update_over_the_capture_cap(update: &str, after: &str) -> (Value, String) {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().expect("root");
    let home = root.path().join("home");
    let bin = home.join(".grok/bin");
    std::fs::create_dir_all(&bin).expect("Grok folder");
    let updated = root.path().join("updated");
    let entry = bin.join("agent-host");
    std::fs::write(
        &entry,
        format!(
            "#!/bin/sh\n\
             if [ \"$1\" = \"--version\" ]; then\n\
             if [ -f '{updated}' ]; then echo 'grok {after} (a43f92cc35ed, public 1.0.100) [unified]'; \
             else echo 'grok 2.0.9 (a43f92cc35ed, public 1.0.100) [unified]'; fi\n\
             exit 0\n\
             fi\n\
             HOME_PATH='{home}'\n\
             {update}\n\
             : > '{updated}'\n\
             exit 0\n",
            updated = updated.display(),
            home = home.display(),
        ),
    )
    .expect("fixture entry");
    std::fs::set_permissions(&entry, std::fs::Permissions::from_mode(0o700)).expect("executable");
    let (phases, _events) = tokio::sync::mpsc::unbounded_channel();
    let Outcome::Row(row) = run_app(
        "grok-build",
        job(root.path(), Platform::Ubuntu, false),
        phases,
    )
    .await
    else {
        panic!("a row");
    };
    (row, home.display().to_string())
}

#[cfg(unix)]
#[tokio::test]
async fn a_zero_exit_grok_update_over_the_capture_cap_is_still_updated() {
    let (row, _) = grok_update_over_the_capture_cap(
        "i=0; while [ $i -lt 3000 ]; do echo \"downloading agent-host chunk $i of 3000\"; i=$((i+1)); done",
        "2.1.0",
    )
    .await;
    assert_eq!(
        (
            row["status"].as_str(),
            row["messageCode"].as_str(),
            row["version"].as_str()
        ),
        (Some("updated"), Some("grok_updated"), Some("2.1.0")),
        "{row}"
    );
    assert_eq!(row["diagnostics"]["exitCode"], 0, "{row}");
}

#[cfg(unix)]
#[tokio::test]
async fn a_zero_exit_grok_downgrade_over_the_capture_cap_keeps_its_status_and_no_vendor_text() {
    for update in [
        "i=0; while [ $i -lt 3000 ]; do echo \"error: retrying agent-host chunk $i of 3000\"; i=$((i+1)); done\n\
         echo \"error: rolled back to 2.0.1 at $HOME_PATH/.grok/bin/agent-host\" >&2",
        "printf 'x token=inert-fixture-7f3a error: refresh failed\\n'\n\
         head -c 21831 /dev/zero | tr '\\0' '\\377'",
        "head -c 70000 /dev/zero | tr '\\0' '\\377'\n\
         printf 'x token=inert-fixture-7f3a error: refresh failed\\n' >&2",
    ] {
        let (row, home) = grok_update_over_the_capture_cap(update, "2.0.1").await;
        assert_eq!(
            (row["status"].as_str(), row["messageCode"].as_str()),
            (Some("failed"), Some("version_went_down")),
            "{row}"
        );
        assert_eq!(row["diagnostics"]["exitCode"], 0, "{row}");
        assert!(row["diagnostics"].get("output").is_none(), "{row}");
        let text = row.to_string();
        for vendor in ["inert-fixture", "rolled back", "retrying", "refresh failed"] {
            assert!(!text.contains(vendor), "{vendor} in {text}");
        }
        assert!(!text.contains(&home), "{text}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn an_unterminated_grok_progress_downgrade_keeps_its_status_and_no_vendor_text() {
    let (row, _) = grok_update_over_the_capture_cap(
        "head -c 65535 /dev/zero | tr '\\0' '.'\n\
         printf 'error: rolled back to 2.0.1\\r\\n' >&2",
        "2.0.1",
    )
    .await;
    assert_eq!(row["messageCode"], "version_went_down", "{row}");
    assert_eq!(row["diagnostics"]["exitCode"], 0, "{row}");
    assert!(row["diagnostics"].get("output").is_none(), "{row}");
}
