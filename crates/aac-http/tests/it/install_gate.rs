//! The shipped installer must read the deployment ledger before accepting a package.
use aac_files::install_gate::{COMMANDS, LEDGER, OVERRIDE};
use serde_json::json;
use std::{env::consts::EXE_SUFFIX, fs, path::PathBuf, process::Command};

#[test]
fn postinstall_refuses_an_excluded_ledger_through_dot_segments() {
    let dir = tempfile::tempdir().expect("package fixture");
    let root = dir.path();
    let native = root.join("dist/native");
    fs::create_dir_all(&native).expect("native folder");
    let cli = native.join(format!("ai-account-center{EXE_SUFFIX}"));
    let shipped = env!("CARGO_BIN_EXE_ai-account-center");
    #[cfg(unix)]
    aac_test_support::write_executable(&cli, fs::read(shipped).expect("shipped CLI"), 0o755)
        .expect("shipped CLI");
    #[cfg(not(unix))]
    fs::copy(shipped, &cli).expect("shipped CLI");
    let bins: serde_json::Map<_, _> = COMMANDS
        .iter()
        .map(|name| {
            let file = format!("{name}{EXE_SUFFIX}");
            if *name != "ai-account-center" {
                fs::write(native.join(&file), "fixture").expect("compatibility binary");
            }
            (name.to_string(), json!(format!("dist/native/{file}")))
        })
        .collect();
    fs::write(root.join("package.json"), json!({"bin":bins}).to_string()).expect("manifest");
    fs::write(native.join(format!("aac-http{EXE_SUFFIX}")), "fixture").expect("dashboard binary");
    fs::create_dir_all(root.join("dist/ui/app")).expect("dashboard folder");
    fs::write(root.join("dist/ui/app/index.html"), "fixture").expect("dashboard shell");
    let package = "a".repeat(40);
    let deployed = "b".repeat(40);
    fs::write(
        root.join("dist/build-info.json"),
        json!({"version":1,"commit":package,"branch":"main","dirty":false,"onMain":true,"lineage":[package]}).to_string(),
    )
    .expect("build metadata");
    for storage in ["storage", "storage/.ccs"] {
        fs::create_dir_all(root.join(storage)).expect("storage");
        fs::write(
            root.join(storage).join(LEDGER),
            json!({"version":1,"commit":deployed,"branch":"fix/retained","dirty":false})
                .to_string(),
        )
        .expect("deployment ledger");
    }

    let results = [
        ("CCS_DIR", root.join("missing-dir/../storage")),
        ("CCS_HOME", PathBuf::from("missing-home/../storage")),
    ]
    .map(|(key, path)| {
        Command::new(&cli)
            .arg("--postinstall")
            .current_dir(root)
            .env_remove("CCS_DIR")
            .env("CCS_HOME", root)
            .env_remove(OVERRIDE)
            .env(key, path)
            .output()
            .expect("postinstall")
    });
    for output in results {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(
            stderr.contains("does not contain bbbbbbbb (fix/retained)"),
            "{stderr}"
        );
    }
}
