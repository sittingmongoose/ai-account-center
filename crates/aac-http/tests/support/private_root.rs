//! A private temp root short enough for the fixtures' Unix socket path.
//!
//! Every native HTTP fixture spawns the service on `<root>/run/aac-http-<boot id>/http.sock`.
//! `tempfile::tempdir()` honours `TMPDIR`, and `sun_path` is 108 bytes on Linux (104 on macOS),
//! so a long private `TMPDIR` pushes that path over the limit and every fixture fails before it
//! asserts anything (TOOL-ISSUES row 6, pair2-astra-T2). The base is chosen so the classic path
//! fits, keeping `TMPDIR` whenever it is short enough.

use std::path::{Path, PathBuf};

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
            && let Ok(dir) = private_root_in(&base, prefix)
        {
            return Ok(dir);
        }
    }
    // No short base exists: the caller still gets a root, and the socket path reports why it failed.
    private_root_in(&std::env::temp_dir(), prefix)
}

/// A fresh root that only the test may enter. The mode is set at creation — `tempfile::Builder::permissions`
/// reaches `DirBuilderExt::mode` — so the folder is never briefly the ambient mode: on a shared base such as
/// `/tmp`, a permissive umask would otherwise leave the fixture's data — its store, its status answers — in a
/// group- or world-writable folder until a later chmod ran.
fn private_root_in(base: &Path, prefix: &str) -> std::io::Result<tempfile::TempDir> {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::Builder::new()
        .prefix(prefix)
        .permissions(std::fs::Permissions::from_mode(OWNER_ONLY))
        .tempdir_in(base)?;
    // Created 0700. A umask that strips an owner bit is the only way `mkdir` can narrow that; the repair widens
    // back up to 0700 and nothing ever widens a root past it, so there is no window at the ambient mode.
    if std::fs::metadata(dir.path())?.permissions().mode() & OWNER_ONLY != OWNER_ONLY {
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(OWNER_ONLY))?;
    }
    Ok(dir)
}

/// `0700`: only this user may list the root, enter it or write the fixture's data.
const OWNER_ONLY: u32 = 0o700;

/// The runtime folder a fixture hands its child, owner-only, inside the fixture root.
///
/// The dashboard reads the runtime folder during startup: its reset sweep enumerates
/// `<runtime>/aac-reset-codex-<tag>` and reclaims dead reset homes there. A child that inherits the
/// caller's folder therefore enumerates — and deletes — the developer's own homes, and
/// `AAC_RUST_RUN_DIR` takes priority over `XDG_RUNTIME_DIR` when the socket path is long, so both
/// are pointed at this folder.
// Not every test binary that includes this module spawns a child that reads a runtime folder.
#[allow(dead_code)]
pub fn runtime_dir(root: &Path) -> std::io::Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let dir = root.join("runtime");
    std::fs::create_dir_all(&dir)?;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(OWNER_ONLY))?;
    Ok(dir)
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
