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
    let policy = aac_files::read::ReadPolicy::capped(4096)
        .mode(aac_files::read::Mode::OwnerOnly)
        .ancestors(aac_files::read::Ancestors::NoLinkBelow(&root));
    assert!(matches!(
        aac_files::read::read(store.path(), &policy),
        aac_files::read::Read::Bytes(ref bytes, _) if bytes == b"{\"fixture\":true}"
    ));
}

#[test]
fn windows_reference_folder_lease_enforces_exclusion_owner_only_writes_and_junction_refusal() {
    let dir = tempfile::tempdir().expect("create the fixture root");
    let root = std::fs::canonicalize(dir.path()).expect("canonicalize the fixture root");
    let first =
        aac_files::registry::claim_as_agent("account-keys", &root, Some("zai-12345678.json"))
            .expect("claim account-keys folder lease");
    first
        .write(b"{\"fixture\":1}")
        .expect("write key under folder lease");
    let busy =
        aac_files::registry::claim_as_agent("account-keys", &root, Some("zai-87654321.json"));
    assert_eq!(
        busy.expect_err("competing folder lease must be busy").cause,
        aac_core::Cause::Busy
    );
    let policy = aac_files::read::ReadPolicy::capped(4096)
        .mode(aac_files::read::Mode::OwnerOnly)
        .ancestors(aac_files::read::Ancestors::NoLinkBelow(&root));
    assert!(matches!(
        aac_files::read::read(first.path(), &policy),
        aac_files::read::Read::Bytes(ref bytes, _) if bytes == b"{\"fixture\":1}"
    ));
    assert!(root.join("account-usage/keys/.writer.lock").is_file());
    drop(first);

    let outside = tempfile::tempdir().expect("create outside target");
    let link_root = tempfile::tempdir().expect("create link fixture root");
    let link_root_path = std::fs::canonicalize(link_root.path()).expect("canonicalize link root");
    let usage = link_root_path.join("account-usage");
    std::fs::create_dir(&usage).expect("create account-usage");
    let keys_junction = usage.join("keys");
    let status = std::process::Command::new("cmd.exe")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(&keys_junction)
        .arg(outside.path())
        .status()
        .expect("create keys junction");
    assert!(status.success(), "mklink /J failed");
    assert!(
        aac_files::registry::claim_as_agent(
            "account-keys",
            &link_root_path,
            Some("zai-12345678.json"),
        )
        .is_err()
    );
    assert_eq!(
        std::fs::read_dir(outside.path())
            .expect("read outside target")
            .count(),
        0
    );
}
