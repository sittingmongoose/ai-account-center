#![cfg(unix)]
#![allow(missing_docs)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const PHASES: [&str; 1] = ["ui:validate"];
const UI_PATH: &str = "web-dashboard/leptos/src/lib.rs";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

struct HookResult {
    status: Option<i32>,
    output: String,
    phases: Vec<String>,
}

fn run_hook(
    failed_phase: &str,
    extra_env: &[(&str, &str)],
    built_ui: bool,
    host: &str,
    staged_path: &str,
) -> HookResult {
    let dir = tempfile::tempdir().expect("fixture home");
    let scratch = dir.path();
    let write_tool = |name: &str, body: &str| {
        let path = scratch.join(name);
        fs::write(&path, body).expect("fixture tool");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).expect("fixture tool mode");
    };
    write_tool(
        "bun",
        "#!/bin/sh\nprintf \"%s\\n\" \"$2\" >> \"$AAC_HOOK_FIXTURE_LOG\"\nif [ \"$2\" = \"$AAC_HOOK_FIXTURE_FAIL\" ]; then exit 17; fi\n",
    );
    write_tool(
        "hostname",
        &format!("#!/bin/sh\nprintf \"%s\\n\" \"{host}\"\n"),
    );
    if built_ui {
        fs::create_dir_all(scratch.join("dist/ui")).expect("fixture dist");
    }
    let root = repo_root();
    let inputs = "crates/aac-xtask/src/ui-inputs.txt";
    let fixture_inputs = scratch.join(inputs);
    fs::create_dir_all(fixture_inputs.parent().expect("input list folder")).expect("fixture");
    fs::copy(root.join(inputs), &fixture_inputs).expect("fixture input list");
    let staged = scratch.join(staged_path);
    fs::create_dir_all(staged.parent().expect("staged file folder")).expect("fixture");
    fs::write(staged, "fixture\n").expect("staged file");
    for args in [
        &["init", "--quiet"][..],
        &["add", "--", inputs][..],
        &[
            "-c",
            "user.name=Hook Fixture",
            "-c",
            "user.email=hook@example.invalid",
            "-c",
            "core.hooksPath=/dev/null",
            "commit",
            "--quiet",
            "-m",
            "fixture",
        ][..],
        &["add", "--", staged_path][..],
    ] {
        let result = Command::new("git")
            .args(args)
            .current_dir(scratch)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .output()
            .expect("fixture git");
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    let log = scratch.join("phases");
    let hook = root.join(".husky/pre-commit");
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-e", hook.to_str().expect("hook path")])
        .current_dir(scratch)
        .env_clear()
        .env("PATH", format!("{}:/usr/bin:/bin", scratch.display()))
        .env("AAC_HOOK_FIXTURE_LOG", &log)
        .env("AAC_HOOK_FIXTURE_FAIL", failed_phase)
        .env("AAC_NO_LOCAL_RUST_BUILD", "");
    for (key, value) in extra_env {
        cmd.env(key, value);
    }
    let out = cmd.output().expect("hook run");
    let phases = fs::read_to_string(&log)
        .map(|text| {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                vec![]
            } else {
                trimmed.lines().map(str::to_owned).collect()
            }
        })
        .unwrap_or_default();
    HookResult {
        status: out.status.code(),
        output: format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
        phases,
    }
}

#[test]
fn pre_commit_stops_after_ui_validate_fails() {
    let result = run_hook("ui:validate", &[], true, "build-host", UI_PATH);
    assert_eq!(result.status, Some(17));
    assert_eq!(result.phases, PHASES);
}

#[test]
fn pre_commit_accepts_successful_source_and_ui_checks() {
    let result = run_hook("", &[], true, "build-host", UI_PATH);
    assert_eq!(result.status, Some(0), "{}", result.output);
    assert_eq!(result.phases, PHASES);
}

// A commit on a machine that must not build Rust never starts `cargo run` (TOOL-ISSUES
// husky-hook-vm: three lanes had a plain git commit start a cargo build on the VM).
#[test]
fn pre_commit_never_builds_on_a_machine_that_opts_out_of_local_rust() {
    let result = run_hook(
        "",
        &[("AAC_NO_LOCAL_RUST_BUILD", "1")],
        true,
        "build-host",
        UI_PATH,
    );
    assert_eq!(result.status, Some(0), "{}", result.output);
    assert!(result.phases.is_empty());
    assert!(result.output.contains("NOT CHECKED"), "{}", result.output);
    assert!(
        result.output.contains("AAC_NO_LOCAL_RUST_BUILD"),
        "{}",
        result.output
    );
}

#[test]
fn pre_commit_never_builds_on_the_landing_vm() {
    let result = run_hook("", &[], true, "ubuntuserver", UI_PATH);
    assert_eq!(result.status, Some(0), "{}", result.output);
    assert!(result.phases.is_empty());
    assert!(result.output.contains("ubuntuserver"), "{}", result.output);
}

#[test]
fn pre_commit_warns_instead_of_building_without_dist_ui() {
    let result = run_hook("", &[], false, "build-host", UI_PATH);
    assert_eq!(result.status, Some(0), "{}", result.output);
    assert!(result.phases.is_empty());
    assert!(result.output.contains("dist/ui"), "{}", result.output);
}

#[test]
fn a_worker_only_commit_runs_ui_validation() {
    let result = run_hook("", &[], true, "build-host", "crates/aac-sw/src/lib.rs");
    assert_eq!(result.status, Some(0), "{}", result.output);
    assert_eq!(result.phases, PHASES);
}
