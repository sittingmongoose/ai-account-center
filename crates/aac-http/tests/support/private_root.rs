//! A private temp root short enough for the fixtures' Unix socket path.
//!
//! Every native HTTP fixture spawns the service on `<root>/run/aac-http-<boot id>/http.sock`.
//! `tempfile::tempdir()` honours `TMPDIR`, and `sun_path` is 108 bytes on Linux (104 on macOS),
//! so a long private `TMPDIR` pushes that path over the limit and every fixture fails before it
//! asserts anything (TOOL-ISSUES row 6, pair2-astra-T2). The base is chosen so the classic path
//! fits, keeping `TMPDIR` whenever it is short enough.

use std::path::PathBuf;

/// `run/aac-http-<24 hex>/http.sock`: what every fixture appends to its root.
const CLASSIC_SUFFIX: usize = "run/aac-http-".len() + 24 + "/http.sock".len();
/// `sun_path` is 108 bytes on Linux and 104 on macOS; leave room for a longer boot folder.
const LIMIT: usize = 100;
/// `tempfile`'s own suffix on top of the prefix.
const RANDOM_SUFFIX: usize = 9;

/// A temp root whose classic socket path fits the platform's address limit.
pub fn private_root(prefix: &str) -> std::io::Result<tempfile::TempDir> {
    for base in bases() {
        let needed = base.as_os_str().len() + prefix.len() + RANDOM_SUFFIX + CLASSIC_SUFFIX;
        if needed <= LIMIT
            && let Ok(dir) = tempfile::Builder::new().prefix(prefix).tempdir_in(&base)
        {
            return Ok(dir);
        }
    }
    // No short base exists: the caller still gets a root, and the socket path reports why it failed.
    tempfile::Builder::new().prefix(prefix).tempdir()
}

fn bases() -> Vec<PathBuf> {
    let candidates = [
        std::env::temp_dir(),
        PathBuf::from("/tmp"),
        PathBuf::from("/dev/shm"),
    ];
    candidates
        .into_iter()
        .filter(|base| base.is_dir())
        .collect()
}
