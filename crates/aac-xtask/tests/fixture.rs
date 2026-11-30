//! End-to-end parity checks for synthetic fixture commands.
use std::path::Path;
use std::process::Command;

/// Every file under `root`, relative to it, with its bytes — the refused run must leave all of them
/// exactly as the first run wrote them.
fn snapshot(root: &Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("read fixture folder") {
            let entry = entry.expect("fixture entry");
            let path = entry.path();
            if entry.file_type().expect("entry type").is_dir() {
                stack.push(path);
            } else {
                let rel = path
                    .strip_prefix(root)
                    .expect("relative path")
                    .to_path_buf();
                out.push((rel, std::fs::read(&path).expect("fixture bytes")));
            }
        }
    }
    out.sort();
    out
}

#[test]
#[cfg_attr(
    windows,
    ignore = "the Status/Scoreboard and memory fixtures are generated on the Linux gate; on Windows the generator is refused (Access is denied, os error 5)"
)]
fn fixture_commands_are_native_and_refuse_overwrite() {
    let dir = tempfile::tempdir().expect("temp folder").keep();
    for kind in ["status", "scoreboard"] {
        let path = dir.join(kind);
        let args = [
            "fixture",
            kind,
            path.to_str().expect("utf8"),
            "--now",
            "1793534400123",
        ];
        assert!(
            Command::new(env!("CARGO_BIN_EXE_aac-xtask"))
                .env("HOME", &dir)
                .env_remove("CCS_DIR")
                .env_remove("CCS_HOME")
                .args(args)
                .args(if kind == "status" {
                    vec!["--no-video"]
                } else {
                    vec![]
                })
                .status()
                .expect("spawn")
                .success()
        );
        let before = snapshot(&path);
        assert!(!before.is_empty(), "{kind}: the first run wrote a fixture");
        let refused = Command::new(env!("CARGO_BIN_EXE_aac-xtask"))
            .env("HOME", &dir)
            .env_remove("CCS_DIR")
            .env_remove("CCS_HOME")
            .args(args)
            .output()
            .expect("spawn");
        let stderr = String::from_utf8_lossy(&refused.stderr);
        let refusal = if kind == "status" {
            "already holds v1/writers"
        } else {
            "already has a catalog"
        };
        assert_eq!(
            refused.status.code(),
            Some(1),
            "{kind}: the second run refuses with exit 1, not a panic; stderr {stderr}"
        );
        assert!(
            stderr.contains(refusal),
            "{kind}: stderr says why it refused, got {stderr}"
        );
        assert!(
            stderr.contains(&path.display().to_string()),
            "{kind}: stderr names the folder it would have written, got {stderr}"
        );
        let after = snapshot(&path);
        let names = |snap: &[(std::path::PathBuf, Vec<u8>)]| {
            snap.iter().map(|(rel, _)| rel.clone()).collect::<Vec<_>>()
        };
        assert_eq!(
            names(&after),
            names(&before),
            "{kind}: the refused run added or removed a file"
        );
        for ((rel, first), (_, second)) in before.iter().zip(&after) {
            assert_eq!(
                first,
                second,
                "{kind}: the refused run rewrote {}",
                rel.display()
            );
        }
    }
}

#[test]
#[cfg_attr(
    windows,
    ignore = "the Status/Scoreboard and memory fixtures are generated on the Linux gate; on Windows the generator is refused (Access is denied, os error 5)"
)]
fn fixture_matches_javascript_oracles() {
    let status = Command::new("node")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixture-parity.mjs"
        ))
        .arg(env!("CARGO_BIN_EXE_aac-xtask"))
        .status()
        .expect("Node oracle runs");
    assert!(status.success());
}
