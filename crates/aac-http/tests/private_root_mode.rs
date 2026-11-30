//! The fixture roots' creation mode, checked where a later chmod cannot hide it: with a permissive umask the
//! folder has to be owner-only from `mkdir` on. A binary of its own because `umask` belongs to the process, and
//! the check must not race the fixtures that spawn services in `socket.rs`.
#![cfg(unix)]
#[path = "support/private_root.rs"]
mod support;

use std::error::Error;
use std::os::unix::fs::PermissionsExt;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn mode(path: &std::path::Path) -> u32 {
    std::fs::metadata(path)
        .expect("fixture root")
        .permissions()
        .mode()
        & 0o777
}

/// Review round 5, group 4: both branches used to create the root at the ambient mode and chmod it afterwards,
/// so a permissive umask left the fixture's data in a world-writable folder until the chmod ran.
// `umask` is process-wide state that only libc exposes, and the crate denies `unsafe_code`; the two calls below
// are the whole window, they create folders only, and the assertion proves the umask was in force.
#[allow(unsafe_code)]
#[test]
fn the_private_root_is_created_owner_only_under_a_permissive_umask() -> Result<()> {
    // SAFETY: `umask` takes and returns a mode and touches no memory.
    let saved = unsafe { libc::umask(0o000) };
    let ambient = tempfile::Builder::new().prefix("aac-root-umask-").tempdir();
    let created = support::private_root("aac-root-created-");
    unsafe { libc::umask(saved) };
    assert_eq!(mode(ambient?.path()), 0o777, "the umask did not apply");
    let created = created?;
    assert_eq!(mode(created.path()), 0o700, "{}", created.path().display());
    Ok(())
}
