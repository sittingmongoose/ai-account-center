extern crate tempfile as tempfile_crate;

pub mod tempfile {
    pub use tempfile_crate::{
        Builder, NamedTempFile, TempDir, TempPath, tempdir_in, tempfile, tempfile_in,
    };

    pub fn tempdir() -> std::io::Result<tempfile_crate::TempDir> {
        tempfile_crate::tempdir_in(crate::temp_root_without_links())
    }
}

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
