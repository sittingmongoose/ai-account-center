//! Trusted host-agent pin verification.
use crate::build::{self, Kind, Result, read_json};
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq, Eq)]
enum PinState {
    Pinned,
    Stale,
    Unpinned,
    Missing,
}

impl PinState {
    fn name(&self) -> &'static str {
        match self {
            Self::Pinned => "pinned",
            Self::Stale => "stale",
            Self::Unpinned => "unpinned",
            Self::Missing => "missing",
        }
    }
}

#[derive(Debug)]
struct PinRow {
    target: String,
    built_from: Option<String>,
    state: PinState,
}

#[derive(Debug)]
struct PinCheck {
    source_sha256: String,
    rows: Vec<PinRow>,
}

impl PinCheck {
    fn ok(&self) -> bool {
        !self.rows.is_empty() && self.rows.iter().all(|row| row.state == PinState::Pinned)
    }
}

fn prebuilt_note(root: &Path, target: &str) -> Option<serde_json::Value> {
    let binary = Kind::Agent.binary(target);
    read_json(
        &root
            .join("crates/aac-agent/prebuilt")
            .join(target)
            .join(format!("{binary}.json")),
    )
    .ok()
}

fn check(root: &Path, prebuilt_root: &Path) -> Result<PinCheck> {
    let current = build::source_hash(root, Kind::Agent)?;
    let catalog = read_json(&root.join("config/agent-artifacts.json"))?;
    let mut rows = Vec::new();
    for artifact in catalog["artifacts"]
        .as_array()
        .ok_or("Missing agent pins")?
    {
        let file = artifact["file"].as_str().unwrap_or("");
        if !file.starts_with("dist/agent/") {
            continue;
        }
        let target = artifact["target"].as_str().unwrap_or("").to_owned();
        let note = prebuilt_note(prebuilt_root, &target);
        let built_from = note
            .as_ref()
            .and_then(|note| note["sourceSha256"].as_str().map(str::to_owned));
        let state = if note.is_none() {
            PinState::Missing
        } else if built_from.as_deref() != Some(current.as_str()) {
            PinState::Stale
        } else if note.as_ref().and_then(|n| n["sha256"].as_str()) != artifact["sha256"].as_str() {
            PinState::Unpinned
        } else {
            PinState::Pinned
        };
        rows.push(PinRow {
            target,
            built_from,
            state,
        });
    }
    Ok(PinCheck {
        source_sha256: current,
        rows,
    })
}

fn closure_paths() -> Vec<String> {
    build::CRATES
        .iter()
        .map(|path| format!("{path}/src/"))
        .chain(build::EMBEDDED.iter().map(|path| (*path).to_owned()))
        .collect()
}

fn short(hash: Option<&str>) -> &str {
    hash.map(|hash| &hash[..hash.len().min(12)])
        .unwrap_or("none")
}

fn report(result: &PinCheck) {
    println!("agent sources: {}", short(Some(&result.source_sha256)));
    for row in &result.rows {
        let note = if row.state == PinState::Pinned {
            &result.source_sha256
        } else {
            row.built_from.as_deref().unwrap_or("")
        };
        println!(
            "  {:<26} {:<8} note {}",
            row.target,
            row.state.name(),
            short(Some(note))
        );
    }
}

/// Verify every catalogued agent pin against this tree's source fingerprint.
pub fn run(root: &Path, args: &[String]) -> Result<()> {
    let prebuilt_root = match args {
        [] => root.to_path_buf(),
        [one] => std::path::absolute(PathBuf::from(one))?,
        _ => {
            return Err(
                "Usage: aac-xtask release verify-agent-pins [<checkout holding crates/aac-agent/prebuilt>]".into(),
            )
        }
    };
    let result = check(root, &prebuilt_root)?;
    report(&result);
    if result.rows.is_empty() {
        eprintln!("[X] config/agent-artifacts.json pins no agent under dist/agent/.");
    } else if result.ok() {
        println!("[OK] Every pinned agent was built from this tree's agent sources.");
        return Ok(());
    }
    if !result.rows.is_empty() {
        eprintln!("[X] This tree cannot produce the pinned aac-agent binaries:");
        for row in result
            .rows
            .iter()
            .filter(|row| row.state != PinState::Pinned)
        {
            eprintln!(
                "    {}: {} (note {}, tree {})",
                row.target,
                row.state.name(),
                short(row.built_from.as_deref()),
                short(Some(&result.source_sha256))
            );
        }
        let closure = closure_paths();
        eprintln!(
            "[i] Agent closure (aac-xtask build agent CRATES + EMBEDDED), {} paths:",
            closure.len()
        );
        eprintln!("    {}", closure.join(" "));
        eprintln!(
            "[i] A change to any of them makes every prebuilt agent stale: revert it, or rebuild"
        );
        eprintln!(
            "    with `bun run agent:build` on Nas1, the Mac and the Windows host, then pin again."
        );
    }
    Err(Box::new(crate::SilentExit(1)))
}

#[cfg(test)]
mod tests {
    use super::{PinState, check, closure_paths};
    use crate::build::{CRATES, write_json};
    use serde_json::json;
    use std::fs;

    fn fixture_root() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("temp");
        for path in CRATES {
            fs::create_dir_all(dir.path().join(path)).expect("crate");
        }
        fs::write(dir.path().join("Cargo.toml"), "[workspace]\n").expect("cargo");
        fs::write(dir.path().join("Cargo.lock"), "version = 4\n").expect("lock");
        fs::write(dir.path().join("rust-toolchain.toml"), "").expect("toolchain");
        fs::create_dir_all(dir.path().join(".cargo")).expect("cargo dir");
        fs::write(dir.path().join(".cargo/config.toml"), "").expect("cargo config");
        dir
    }

    #[test]
    fn reports_missing_stale_unpinned_and_pinned_rows() {
        let root = fixture_root();
        let target = "x86_64-unknown-linux-gnu";
        write_json(
            &root.path().join("config/agent-artifacts.json"),
            &json!({"artifacts":[{"target":target,"file":"dist/agent/x86_64-unknown-linux-gnu/aac-agent","sha256":"pinnedsha","version":"1"}]}),
        )
        .expect("catalog");
        let result = check(root.path(), root.path()).expect("check");
        assert_eq!(result.rows[0].state, PinState::Missing);
        let source = result.source_sha256.clone();
        let note = root.path().join("crates/aac-agent/prebuilt").join(target);
        fs::create_dir_all(&note).expect("prebuilt");
        write_json(
            &note.join("aac-agent.json"),
            &json!({"sourceSha256":"other","sha256":"pinnedsha"}),
        )
        .expect("note");
        let result = check(root.path(), root.path()).expect("check");
        assert_eq!(result.rows[0].state, PinState::Stale);
        write_json(
            &note.join("aac-agent.json"),
            &json!({"sourceSha256":source,"sha256":"other"}),
        )
        .expect("note");
        let result = check(root.path(), root.path()).expect("check");
        assert_eq!(result.rows[0].state, PinState::Unpinned);
        write_json(
            &note.join("aac-agent.json"),
            &json!({"sourceSha256":result.source_sha256,"sha256":"pinnedsha"}),
        )
        .expect("note");
        let result = check(root.path(), root.path()).expect("check");
        assert_eq!(result.rows[0].state, PinState::Pinned);
        assert!(result.ok());
    }

    #[test]
    fn closure_names_crate_sources_and_embedded_inputs() {
        let closure = closure_paths();
        assert!(closure.iter().any(|p| p == "crates/aac-agent/src/"));
        assert!(closure.iter().any(|p| p == "tests/spec/wire-words.json"));
    }
}
