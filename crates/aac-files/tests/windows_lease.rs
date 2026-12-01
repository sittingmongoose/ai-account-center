//! Windows lease release and private-store roots.
//!
//! Measured on Windows 11 (rustc 1.99.1 MSVC): a directory rename refuses a move while any handle
//! to it or to a child stays open, so the Antigravity maintenance lease could not be claimed at
//! all, and every rename or remove answered Busy (`lifecycle_antigravity` and `lifecycle_label`
//! failed on Windows for exactly that). The release path closes its handles for the same Windows
//! rule, so the marker does not outlive the lease.
#![cfg(windows)]
use aac_files::OwnedStore;
use aac_files::profile_writes::AntigravityMaintenanceLease;

/// A claim is taken, and its release leaves no marker for the next claim to refuse.
#[test]
fn a_released_maintenance_lease_leaves_no_transaction_lock() {
    let root = tempfile::tempdir().expect("create the fixture root");
    let root = std::fs::canonicalize(root.path()).expect("canonicalize the fixture root");
    AntigravityMaintenanceLease::initialize(&root).expect("initialize the maintenance lease");
    let marker = root.join("antigravity-profiles/.transaction-lock");
    let lease = AntigravityMaintenanceLease::claim(&root, b"fixture-holder")
        .expect("a Windows host claims the maintenance lease");
    assert!(marker.is_dir(), "the claim did not publish its marker");
    drop(lease);
    let left: Vec<String> = std::fs::read_dir(&marker)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    assert!(
        !marker.exists(),
        "the released lease left .transaction-lock behind (entries {left:?}), so every later \
         claim answers Busy"
    );
    AntigravityMaintenanceLease::claim(&root, b"second-holder")
        .expect("a released lease must not block the next claim");
}

/// The private-store writer takes the canonical root `fs::canonicalize` answers on Windows.
#[test]
fn a_canonical_windows_root_takes_a_private_store_claim() {
    let root = tempfile::tempdir().expect("create the fixture root");
    let root = std::fs::canonicalize(root.path()).expect("canonicalize the fixture root");
    let store = OwnedStore::claim_dashboard_service(&root)
        .expect("a canonical Windows root is a private store root");
    store
        .write(b"{\"fixture\":true}")
        .expect("the claimed store writes");
}
