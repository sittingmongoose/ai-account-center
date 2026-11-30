//! Windows host coverage for the SSH policy: the local-OS branches that `transport.rs` and
//! `path_identity.rs` keep behind `#![cfg(unix)]`.
//!
//! The product hands OpenSSH an `-o` option path for the pin, for the control directory and for
//! the identity file. On Windows those paths are native spellings (`C:\...`), and OpenSSH's option
//! parser reads a backslash as an escape, so `option_path` rewrites them before they enter argv.
//! A test that only looks at the argv could agree with a broken spelling, so every case here also
//! asks the real OpenSSH client to parse the argv (`ssh -G`) and reads back the values it accepted.
//!
//! The client must be on PATH (Windows 10+ ships one under `%ProgramFiles%\OpenSSH`); a machine
//! without it fails here with `SSH executable unavailable` rather than skipping.
#![allow(clippy::unwrap_used)]
#![cfg(windows)]
use aac_transport::SshPolicy;
use std::path::PathBuf;
use std::process::Command;

/// The `-o` values in argv order, as `(name, value)` split at the first `=`.
fn options(argv: &[std::ffi::OsString]) -> Vec<(String, String)> {
    let mut options = Vec::new();
    for pair in argv.windows(2) {
        if pair[0] != "-o" {
            continue;
        }
        let text = pair[1].to_string_lossy().into_owned();
        let (name, value) = text.split_once('=').unwrap_or((text.as_str(), ""));
        options.push((name.to_owned(), value.to_owned()));
    }
    options
}

fn is_hex(text: &str, len: usize) -> bool {
    text.len() == len && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn option<'a>(options: &'a [(String, String)], name: &str) -> &'a str {
    &options
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .unwrap_or_else(|| panic!("no {name} option"))
        .1
}

/// What OpenSSH's own config parser read back for `key`, after `ssh -G` normalized it.
fn parsed(argv: &[std::ffi::OsString], key: &str) -> String {
    let mut command = Command::new("ssh");
    command.args(["-G", "-F", "none"]);
    command.args(argv);
    command.arg("fixture.invalid");
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "OpenSSH rejected the pinned argv: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let config = String::from_utf8_lossy(&output.stdout).into_owned();
    config
        .lines()
        .find_map(|line| line.strip_prefix(&format!("{key} ")))
        .unwrap_or_else(|| panic!("OpenSSH did not report {key}:\n{config}"))
        .to_owned()
}

/// A Windows run directory deep past the 24-character shortening point, holding a space.
fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
    let root = tempfile::Builder::new()
        .prefix("aac ssh policy ")
        .tempdir()
        .unwrap();
    let run = root.path().join("run");
    std::fs::create_dir(&run).unwrap();
    let pin = root.path().join("known hosts");
    std::fs::write(&pin, "pinned.example.invalid ssh-ed25519 AAAA\n").unwrap();
    let key = root.path().join("key with space");
    std::fs::write(&key, "fixture key\n").unwrap();
    (root, run, pin, key)
}

#[tokio::test]
async fn windows_option_paths_are_forward_slashes_the_openssh_client_parses() {
    let (_root, run, pin, key) = fixture();
    let policy = SshPolicy::new(pin.clone(), run.clone());
    let argv = policy.argv(&key, false).await.unwrap();
    let options = options(&argv);
    for (name, value) in &options {
        assert!(
            !value.contains('\\'),
            "{name} kept a Windows backslash in an OpenSSH option: {value}"
        );
    }
    let known_hosts = option(&options, "UserKnownHostsFile").to_owned();
    assert!(
        known_hosts.trim_matches('"').ends_with("/known hosts"),
        "pin spelling lost: {known_hosts}"
    );
    // The parser must read back exactly the path the policy chose: a backslash that survived, or a
    // quote that paired wrongly, changes the value OpenSSH would open.
    assert_eq!(
        parsed(&argv, "userknownhostsfile"),
        pin.to_string_lossy().replace('\\', "/"),
        "OpenSSH parsed a different pin path than the policy passed"
    );
    let control = parsed(&argv, "controlpath");
    assert!(
        control.starts_with(&format!(
            "{}/aac-",
            std::env::temp_dir()
                .to_string_lossy()
                .replace('\\', "/")
                .trim_end_matches('/')
        )),
        "control path is not under the Windows temp directory: {control}"
    );
    // `<cm>-<16 hex policy hash>-<40 hex %C>`: OpenSSH expands %C while parsing, so the master name
    // it would create is readable here without opening a connection.
    let (_, master) = control
        .split_once("/cm-")
        .expect("control path has no master name");
    let (policy_hash, connection) = master.split_once('-').expect("no %C expansion");
    assert!(
        is_hex(policy_hash, 16) && is_hex(connection, 40),
        "control path master name is not <hash>-<connection hash>: {control}"
    );
    assert_eq!(
        parsed(&argv, "stricthostkeychecking"),
        "true",
        "the pinned policy did not survive OpenSSH parsing"
    );
}

#[tokio::test]
async fn windows_control_directory_shortens_to_the_temp_directory_and_this_process() {
    let (_root, run, pin, key) = fixture();
    assert!(run.to_string_lossy().len() > 24);
    let policy = SshPolicy::new(pin, run.clone());
    let argv = policy.argv(&key, false).await.unwrap();
    let control = option(&options(&argv), "ControlPath")
        .trim_matches('"')
        .to_owned();
    let temp = std::env::temp_dir();
    let temp = temp.to_string_lossy().replace('\\', "/");
    let temp = temp.trim_end_matches('/');
    assert!(
        control.starts_with(&format!("{temp}/aac-{}-", std::process::id())),
        "shortened control directory is not the per-process temp directory: {control}"
    );
    assert!(
        !control.contains(&run.to_string_lossy().replace('\\', "/")),
        "a run directory past the socket path limit was used as the control directory: {control}"
    );
}

#[tokio::test]
async fn windows_unsupported_option_paths_are_refused_before_any_launch() {
    let (root, run, pin, key) = fixture();
    for spelling in ["%h", "~other", "${ENV}"] {
        let poisoned = root.path().join(spelling);
        for policy in [
            SshPolicy::new(poisoned.clone(), run.clone()),
            SshPolicy::new(pin.clone(), poisoned.clone()),
        ] {
            assert!(
                matches!(policy.argv(&key, false).await, Err(error) if error.cause == aac_core::Cause::Refused),
                "{spelling} was accepted as an OpenSSH option path"
            );
        }
    }
    // A control character is refused before the option spelling is ever considered.
    let control = root.path().join("bad\nname");
    let policy = SshPolicy::new(control, run);
    assert!(
        matches!(policy.argv(&key, false).await, Err(error) if error.cause == aac_core::Cause::Refused)
    );
}
