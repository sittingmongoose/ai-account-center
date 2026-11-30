//! H1 on Windows: a verified file is launched by the path it was verified at, never through
//! Windows' own name resolution.
//!
//! `path_identity.rs` proves the same rule on Unix with a `#!/bin/sh` agent and a PATH copy.
//! Windows cannot start a script — `CreateProcess` needs a PE image and Rust refuses a `.bat` — so
//! this file uses Windows' own resolution rule instead: a program named without an extension gets
//! `.exe` appended and the result is searched on PATH. The recorder sits at
//! `verified/fixture-agent.exe`, right beside the verified file `verified/fixture-agent`; if the
//! client ever handed the bare name to the loader, the recorder would run and leave its mark.
#![allow(clippy::unwrap_used)]
#![cfg(windows)]
use aac_config::{ComputerConfig, OperatingSystem, TransportConfig};
use aac_core::{ComputerId, sha256_hex};
use aac_protocol::Handshake;
use aac_transport::{AgentArtifact, AgentClient, CallOptions, Computer, SshPolicy};
use std::path::Path;
use std::time::Duration;

/// Build the recorder: a real PE image that writes `marker` and exits with a code no handshake
/// accepts. A Windows host that can build this test binary can build it.
fn record_launch(marker: &Path, output: &Path) {
    let source = output.with_extension("rs");
    std::fs::write(
        &source,
        format!(
            "fn main() {{\n    let _ = std::fs::write(r\"{}\", b\"ran\");\n    std::process::exit(3);\n}}\n",
            marker.display()
        ),
    )
    .unwrap();
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_owned());
    let status = std::process::Command::new(rustc)
        .args(["--edition", "2021", "-O"])
        .arg(&source)
        .arg("-o")
        .arg(output)
        .status()
        .unwrap();
    assert!(status.success(), "the recorder did not build");
}

#[test]
fn regression_h1_local_artifact_never_searches_path() {
    let root = tempfile::tempdir().unwrap();
    let verified = root.path().join("verified");
    std::fs::create_dir(&verified).unwrap();
    let marker = root.path().join("path-was-executed");
    record_launch(&marker, &verified.join("fixture-agent.exe"));
    let bytes = b"verified cwd file, not an executable".to_vec();
    std::fs::write(verified.join("fixture-agent"), &bytes).unwrap();
    let saved = std::env::current_dir().unwrap();
    std::env::set_current_dir(&verified).unwrap();
    let loaded = AgentArtifact::load(
        "fixture-agent".into(),
        sha256_hex(&bytes),
        Handshake {
            name: "aac-agent".into(),
            version: "0.1.0".into(),
            protocol: 1,
            target: "fixture-target".into(),
        },
    );
    std::env::set_current_dir(saved).unwrap();
    // Before the guard in `AgentArtifact::load`, this manifest loaded and the launch then ran
    // `fixture-agent.exe` — a file that was never verified. Measured on Windows 11.
    assert!(
        loaded.is_err(),
        "a Windows artifact spelling with no extension is ambiguous: the loader would append .exe"
    );
    assert!(
        !marker.exists(),
        "the loader appended .exe and ran a file that was never verified"
    );
    // The spelling the catalog uses — a name with the `.exe` extension — still loads and still
    // launches the file it verified.
    let named = verified.join("fixture-agent-named.exe");
    record_launch(&marker, &named);
    let bytes = std::fs::read(&named).unwrap();
    let artifact = AgentArtifact::load(
        named.clone(),
        sha256_hex(&bytes),
        Handshake {
            name: "aac-agent".into(),
            version: "0.1.0".into(),
            protocol: 1,
            target: "fixture-target".into(),
        },
    )
    .unwrap();
    let computer = Computer::new(
        ComputerConfig {
            id: ComputerId::new("fixture").unwrap(),
            label: "Fixture".into(),
            os: OperatingSystem::Windows,
            transport: TransportConfig::Local,
            roles: Vec::new(),
            metadata: Default::default(),
        },
        SshPolicy::new(root.path().join("known_hosts"), root.path().join("run")),
    )
    .unwrap();
    let outcome = tokio::runtime::Runtime::new().unwrap().block_on(
        AgentClient::new(computer, artifact)
            .ensure(&CallOptions::new(Duration::from_secs(5), 4096)),
    );
    assert!(
        outcome.is_err(),
        "the verified file is the recorder, and its handshake is invalid"
    );
    assert!(
        marker.exists(),
        "the verified file must be the one that ran when it is named exactly"
    );
}
