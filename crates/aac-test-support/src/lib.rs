extern crate tempfile as tempfile_crate;

pub mod tempfile {
    pub use tempfile_crate::{
        Builder, NamedTempFile, TempDir, TempPath, tempdir_in, tempfile, tempfile_in,
    };

    pub fn tempdir() -> std::io::Result<tempfile_crate::TempDir> {
        tempfile_crate::tempdir_in(crate::temp_root_without_links())
    }
}

mod clock;
pub use clock::{DrivenClock, Heartbeat};

use std::path::PathBuf;
#[cfg(unix)]
use std::{
    io::{self, Write},
    path::Path,
    process::{Command, Stdio},
};

pub fn temp_root_without_links() -> PathBuf {
    let given = std::env::temp_dir();
    #[cfg(unix)]
    let given = std::fs::canonicalize(given).expect("the temporary folder exists");
    given
}

pub fn t3_codex_settings(named: &[(&str, &str)]) -> String {
    let mut entries = vec![
        r#""codex":{"driver":"codex","config":{"homePath":"","shadowHomePath":""}}"#.to_owned(),
    ];
    for (index, (shadow, label)) in named.iter().enumerate() {
        entries.push(format!(
            r#""codex_{index}":{{"driver":"codex","displayName":{label:?},"config":{{"homePath":"~/.codex","shadowHomePath":"~/.codex-t3/{shadow}"}}}}"#
        ));
    }
    format!(r#"{{"providerInstances":{{{}}}}}"#, entries.join(","))
}

pub fn t3_shadow_name(
    home: &std::path::Path,
    sorts_before_the_shared_home: bool,
    sha256_hex: impl Fn(&[u8]) -> String,
) -> String {
    let locator = |folder: PathBuf| {
        let file = folder.join("auth.json").display().to_string();
        sha256_hex(format!(r#"["codex",{file:?}]"#).as_bytes())
    };
    let shared = locator(home.join(".codex"));
    (0..100_000)
        .map(|number| format!("gmail-{number}"))
        .find(|name| {
            let shadow = locator(home.join(".codex-t3").join(name));
            (shadow < shared) == sorts_before_the_shared_home
        })
        .expect("a shadow home that sorts that way")
}

#[cfg(unix)]
pub fn built_program(package: &str, program: &str) -> PathBuf {
    let running = std::env::current_exe().expect("the running test program");
    let profile = running
        .ancestors()
        .nth(2)
        .expect("the build profile folder");
    let target = profile.parent().expect("the target folder");
    let mut build = Command::new(env!("CARGO"));
    build
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "build",
            "--locked",
            "--quiet",
            "--package",
            package,
            "--bin",
            program,
        ])
        .arg("--target-dir")
        .arg(target);
    if profile.ends_with("release") {
        build.arg("--release");
    }
    let status = build.status().expect("cargo runs");
    assert!(status.success(), "{program} was not built");
    profile.join(program)
}

#[cfg(unix)]
pub fn write_executable(
    path: impl AsRef<Path>,
    body: impl AsRef<[u8]>,
    mode: u32,
) -> io::Result<()> {
    let mut child = Command::new("/bin/sh")
        .args([
            "-c",
            include_str!("../../../tests/support/write-executable.sh"),
            "write-executable",
        ])
        .arg(path.as_ref())
        .arg(format!("{mode:o}"))
        .stdin(Stdio::piped())
        .spawn()?;
    let written = child
        .stdin
        .take()
        .expect("piped fixture input")
        .write_all(body.as_ref());
    let status = child.wait()?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "executable fixture writer exited with {status}"
        )));
    }
    written
}

#[cfg(target_os = "linux")]
pub fn gated_read_shim(folder: &Path) -> io::Result<PathBuf> {
    let shim = folder.join("gated-read.so");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gated-read.c");
    let built = Command::new("cc")
        .args(["-shared", "-fPIC", "-O1", "-o"])
        .arg(&shim)
        .arg(&source)
        .arg("-ldl")
        .status()?;
    if !built.success() {
        return Err(io::Error::other("the gated-read shim needs a C compiler"));
    }
    Ok(shim)
}
