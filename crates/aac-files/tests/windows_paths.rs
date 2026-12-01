//! The Windows spelling of an owned directory.
//!
//! `owned_directory` refuses a folder whose canonical spelling is not the spelling it was given, so
//! a link or junction that leads elsewhere cannot pass as the folder itself. On Windows
//! `fs::canonicalize` always answers in the verbatim `\\?\C:\…` form (measured), which never equals
//! the plain spelling a caller writes — so before this seat every profile write, rename and staging
//! step on a Windows host was refused, and `crates/aac-http`'s Windows failures along these routes
//! were the symptom.
#![cfg(windows)]
use aac_files::profile_staging;

/// A directory spelled the ordinary way must be accepted, and then really be used.
#[test]
fn a_plain_windows_directory_is_prepared_as_a_staging_root() {
    let root = tempfile::tempdir().expect("create the fixture root");
    let shared = root.path().join("config.toml");
    std::fs::write(&shared, "model = \"fixture\"\n").expect("write the fixture config");
    profile_staging::prepare(root.path(), ".staging-job_0123456789abcdef", &shared)
        .expect("a plain Windows directory is an owned directory");
    assert!(
        root.path()
            .join("codex-instances/.staging-job_0123456789abcdef")
            .is_dir(),
        "the staging folder was not created"
    );
}

/// The rule the check exists for: a folder reached through a junction is some *other* folder.
#[test]
fn a_directory_reached_through_a_junction_is_refused() {
    let outside = tempfile::tempdir().expect("create the outside fixture root");
    let root = tempfile::tempdir().expect("create the fixture root");
    let shared = outside.path().join("config.toml");
    std::fs::write(&shared, "model = \"fixture\"\n").expect("write the fixture config");
    let link = root.path().join("linked");
    let status = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(&link)
        .arg(outside.path())
        .status()
        .expect("run the junction creation command");
    assert!(status.success(), "mklink /J did not create the junction");
    assert!(
        profile_staging::prepare(&link, ".staging-job_0123456789abcdef", &shared).is_err(),
        "a junction leading to another folder must not pass as the folder"
    );
}
