#![cfg(unix)]

use std::io::{self, Write};
use std::path::Path;
use std::process::{Command, Stdio};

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
