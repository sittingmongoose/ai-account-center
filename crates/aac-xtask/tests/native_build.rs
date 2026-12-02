//! Exercise native dashboard staging through the xtask command with offline Cargo fixtures.
use aac_xtask::build;
use serde_json::json;
use std::fs;
#[cfg(unix)]
use std::path::Path;

const PACKAGED_COMMANDS: &[&str] = &[
    "ai-account-center",
    "ccs",
    "ccs-droid",
    "ccsd",
    "ccs-codex",
    "ccsx",
    "ccsxp",
];

#[test]
fn dashboard_aliases_and_package_metadata_match_the_shipped_layout() {
    let temp = tempfile::tempdir().expect("fixture");
    let artifacts = temp.path().join("artifacts");
    let package = temp.path().join("package");
    let output = package.join("dist/native");
    fs::create_dir_all(&artifacts).expect("artifacts");
    let ext = std::env::consts::EXE_SUFFIX;
    for name in ["aac-http", "ccs"] {
        fs::write(artifacts.join(format!("{name}{ext}")), name).expect("binary");
    }
    build::stage_dashboard(&output, &artifacts).expect("stage");
    assert_eq!(fs::read_dir(&output).expect("binaries").count(), 8);
    assert_eq!(
        fs::read(output.join(format!("aac-http{ext}"))).expect("listener"),
        b"aac-http"
    );
    for name in PACKAGED_COMMANDS {
        let file = output.join(format!("{name}{ext}"));
        assert_eq!(fs::read(&file).expect("alias"), b"ccs", "{name}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(file).expect("mode").permissions().mode() & 0o777,
                0o755
            );
        }
    }
    let package_json = package.join("package.json");
    build::write_json(&package_json, &json!({"bin":{},"name":"fixture"})).expect("package");
    build::stage_manifest(&package).expect("platform metadata");
    let manifest = build::read_json(&package_json).expect("metadata");
    assert_eq!(manifest["name"], "fixture");
    assert_eq!(
        manifest["bin"].as_object().expect("bins").len(),
        PACKAGED_COMMANDS.len()
    );
    for name in PACKAGED_COMMANDS {
        assert_eq!(manifest["bin"][name], format!("dist/native/{name}{ext}"));
    }
    fs::remove_file(output.join(format!("ccs{ext}"))).expect("remove alias");
    assert!(
        build::stage_manifest(&package)
            .expect_err("missing alias")
            .to_string()
            .contains("Missing")
    );
    for source_marker in [".git", "src"] {
        fs::create_dir(package.join(source_marker)).expect("source checkout marker");
        let error = build::stage_manifest(&package)
            .expect_err("source checkout")
            .to_string();
        assert!(error.contains("package staging directory"), "{error}");
        fs::remove_dir(package.join(source_marker)).expect("cleanup");
    }
}

#[cfg(unix)]
fn dashboard_command(root: &Path, mode: Option<&str>, assets: bool) -> std::process::Output {
    let tools = root.join("bin");
    let target = root.join("output");
    fs::create_dir_all(&tools).expect("fake bin");
    fs::create_dir_all(root.join("config/tables")).expect("fake workspace");
    fs::write(root.join("Cargo.toml"), "[workspace]\n").expect("workspace");
    fs::write(root.join("config/tables/providers.json"), "[]").expect("workspace marker");
    let cargo = tools.join("cargo");
    fs::write(
        &cargo,
        "#!/bin/sh\nprintf '%s\\n' \"$*\" \"$CARGO_PROFILE_RELEASE_LTO/$CARGO_PROFILE_RELEASE_CODEGEN_UNITS\" \"$CARGO_TARGET_DIR\" > cargo.log\n",
    ).expect("fake cargo");
    build::mode(&cargo, 0o755).expect("executable fixture");
    if assets {
        let release = target.join("release");
        fs::create_dir_all(&release).expect("release");
        for name in ["aac-http", "ccs"] {
            fs::write(release.join(name), name).expect("prebuilt binary");
        }
    }
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_aac-xtask"));
    command
        .args(["build", "dashboard"])
        .current_dir(root)
        .env("PATH", tools)
        .env("CARGO_TARGET_DIR", target)
        .env("CARGO_BUILD_JOBS", "3")
        .env_remove("AAC_NO_LOCAL_RUST_BUILD");
    if let Some(mode) = mode {
        command.env("AAC_NO_LOCAL_RUST_BUILD", mode);
    }
    command.output().expect("xtask")
}

#[cfg(unix)]
#[test]
fn dashboard_build_opt_out_skips_cargo_and_reports_missing_prebuilt_binaries() {
    let root = tempfile::tempdir().expect("fixture");
    let result = dashboard_command(root.path(), Some("1"), false);
    assert!(result.status.success(), "{result:?}");
    assert!(String::from_utf8_lossy(&result.stderr).contains("AAC_NO_LOCAL_RUST_BUILD=1"));
    assert!(!root.path().join("dist/native").exists());
    assert!(!root.path().join("cargo.log").exists());
}

#[cfg(unix)]
#[test]
fn dashboard_build_opt_out_stages_prebuilt_binaries_without_cargo() {
    let root = tempfile::tempdir().expect("fixture");
    let result = dashboard_command(root.path(), Some("1"), true);
    assert!(result.status.success(), "{result:?}");
    assert!(!root.path().join("cargo.log").exists());
    assert_eq!(
        fs::read(root.path().join("dist/native/ai-account-center")).expect("alias"),
        b"ccs"
    );
}

#[cfg(unix)]
#[test]
fn dashboard_build_runs_cargo_with_the_shipped_release_profile() {
    let root = tempfile::tempdir().expect("fixture");
    let result = dashboard_command(root.path(), None, true);
    assert!(result.status.success(), "{result:?}");
    let invocation = fs::read_to_string(root.path().join("cargo.log")).expect("cargo called");
    assert_eq!(
        invocation,
        format!(
            "build --release --locked -j 3 -p aac-http --bin aac-http --bin ccs\nthin/16\n{}\n",
            root.path().join("output").display()
        )
    );
}
