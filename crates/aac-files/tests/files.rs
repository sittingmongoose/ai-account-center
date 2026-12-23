//! Private-store durability, ownership and bounded IO tests.
#![allow(clippy::unwrap_used)]
use aac_core::Cause;
use aac_files::*;
use std::path::{Path, PathBuf};

static CHILD_PROCESS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn temp_root() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    (dir, root)
}

fn registry(max: usize) -> Registry {
    let mut registry = Registry::default();
    registry
        .register(StoreSpec {
            path: "state.json".into(),
            class: Class::State,
            mode: 0o600,
            max_size: max,
            owner: "fixture-writer".into(),
            schema: "fixture.v1".into(),
            backup: BackupClass::Snapshot,
        })
        .unwrap();
    registry
}

#[test]
fn writer_ownership_and_advisory_lock_are_enforced() {
    let (_root_dir, root) = temp_root();
    let registry = registry(32);
    assert_eq!(
        registry
            .claim(&root, Path::new("state.json"), "other-role")
            .unwrap_err()
            .cause,
        Cause::Refused
    );
    let first = registry
        .claim(&root, Path::new("state.json"), "fixture-writer")
        .unwrap();
    assert_eq!(
        registry
            .claim(&root, Path::new("state.json"), "fixture-writer")
            .unwrap_err()
            .cause,
        Cause::Busy
    );
    drop(first);
    assert!(
        registry
            .claim(&root, Path::new("state.json"), "fixture-writer")
            .is_ok()
    );
}

#[test]
fn failed_partial_write_never_replaces_original_and_staging_is_removed() {
    if let Some(root) = std::env::var_os("AAC_M1_CRASH_ROOT") {
        let root = PathBuf::from(root);
        let store = registry(32)
            .claim(&root, Path::new("state.json"), "fixture-writer")
            .unwrap();
        let _ = store.write_with(|out| {
            out.write_all(b"partial crash")?;
            out.flush()?;
            std::fs::write(root.join("stage-ready"), b"ready")?;
            let mut sink = Vec::new();
            let _ = std::io::Read::read_to_end(&mut std::io::stdin(), &mut sink);
            Ok(())
        });
        return;
    }
    let (_root_dir, root) = temp_root();
    let store = registry(32)
        .claim(&root, Path::new("state.json"), "fixture-writer")
        .unwrap();
    store.write(b"original").unwrap();
    let result = store.write_with(|out| {
        out.write_all(b"partial")?;
        Err(std::io::Error::other("injected failure"))
    });
    assert!(result.is_err());
    assert_eq!(store.read().unwrap(), b"original");
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        store.write_with(|out| {
            out.write_all(b"partial")?;
            panic!("injected writer crash");
        })
    }));
    assert!(panic.is_err());
    assert_eq!(store.read().unwrap(), b"original");
    let mut left: Vec<String> = std::fs::read_dir(&root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    assert_eq!(left, ["state.json", "state.json.lock"]);
}

#[test]
fn killed_writer_keeps_the_committed_file_and_releases_its_lock() {
    let (_root_dir, root) = temp_root();
    let store = registry(32)
        .claim(&root, Path::new("state.json"), "fixture-writer")
        .unwrap();
    store.write(b"committed original").unwrap();
    drop(store);
    let _child_process = CHILD_PROCESS_LOCK.lock().unwrap();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "failed_partial_write_never_replaces_original_and_staging_is_removed",
        ])
        .env("AAC_M1_CRASH_ROOT", &root)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !root.join("stage-ready").exists() {
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("crash fixture did not reach staging");
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    child.kill().unwrap();
    assert!(!child.wait().unwrap().success());
    let store = registry(32)
        .claim(&root, Path::new("state.json"), "fixture-writer")
        .unwrap();
    assert_eq!(store.read().unwrap(), b"committed original");
}

#[test]
fn caps_apply_to_streaming_writes_and_reads() {
    let (_root_dir, root) = temp_root();
    let store = registry(8)
        .claim(&root, Path::new("state.json"), "fixture-writer")
        .unwrap();
    store.write(b"12345678").unwrap();
    assert_eq!(
        store.write(b"123456789").unwrap_err().cause,
        Cause::OutputTooLarge
    );
    assert_eq!(store.read().unwrap(), b"12345678");
    assert_eq!(
        store
            .write_with(|out| {
                let _ = out.write_all(b"too much output");
                Ok(())
            })
            .unwrap_err()
            .cause,
        Cause::OutputTooLarge
    );
    std::fs::write(root.join("state.json"), b"123456789").unwrap();
    assert_eq!(store.read().unwrap_err().cause, Cause::OutputTooLarge);
}

#[test]
fn trash_is_atomic_and_retains_original_bytes() {
    let (_root_dir, root) = temp_root();
    let store = registry(32)
        .claim(&root, Path::new("state.json"), "fixture-writer")
        .unwrap();
    store.write(b"retained").unwrap();
    let trash = store.trash().unwrap();
    assert!(!root.join("state.json").exists());
    assert_eq!(read_bounded(&trash, 32).unwrap(), b"retained");
    store.write(b"new").unwrap();
    assert_eq!(std::fs::read(trash).unwrap(), b"retained");
}

#[test]
fn registry_refuses_weak_modes_duplicates_and_path_escape() {
    for path in [
        "../escape",
        "/absolute",
        "x/../../escape",
        "x\\escape",
        "C:escape",
        "state.json.lock",
        ".trash/entry",
    ] {
        let mut registry = Registry::default();
        assert!(
            registry
                .register(StoreSpec {
                    path: path.into(),
                    class: Class::State,
                    mode: 0o600,
                    max_size: 8,
                    owner: "writer".into(),
                    schema: "v1".into(),
                    backup: BackupClass::Snapshot
                })
                .is_err()
        );
    }
    let mut registry = registry(32);
    assert!(
        registry
            .register(StoreSpec {
                path: PathBuf::from("state.json"),
                class: Class::State,
                mode: 0o644,
                max_size: 8,
                owner: "writer".into(),
                schema: "v1".into(),
                backup: BackupClass::Snapshot
            })
            .is_err()
    );
}

#[cfg(unix)]
#[test]
fn private_modes_and_symlink_refusal() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let (_root_dir, root) = temp_root();
    let store = registry(32)
        .claim(&root, Path::new("state.json"), "fixture-writer")
        .unwrap();
    store.write(b"secret-free fixture").unwrap();
    for file in ["state.json", "state.json.lock"] {
        assert_eq!(
            std::fs::metadata(root.join(file))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
    let target = root.join("outside");
    std::fs::write(&target, b"outside").unwrap();
    std::fs::remove_file(root.join("state.json")).unwrap();
    symlink(&target, root.join("state.json")).unwrap();
    assert!(store.write(b"replacement").is_err());
    assert!(store.read().is_err());
    assert!(store.trash().is_err());
    assert_eq!(std::fs::read(target).unwrap(), b"outside");
    let alias = root.join("alias");
    symlink(&root, &alias).unwrap();
    assert!(
        registry(32)
            .claim(&alias, Path::new("state.json"), "fixture-writer")
            .is_err()
    );
}

#[cfg(unix)]
fn private_file(path: &Path, bytes: &[u8]) {
    let _child_process = CHILD_PROCESS_LOCK.lock().unwrap();
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    std::io::Write::write_all(&mut options.open(path).unwrap(), bytes).unwrap();
}

#[cfg(unix)]
fn private_dir(path: &Path) {
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path).unwrap();
}

#[cfg(unix)]
fn age(path: &Path, seconds: u64) {
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(seconds);
    std::fs::File::options()
        .read(true)
        .open(path)
        .unwrap()
        .set_modified(old)
        .unwrap();
}

#[cfg(unix)]
fn dead_pid() -> u32 {
    let _child_process = CHILD_PROCESS_LOCK.lock().unwrap();
    let mut child = std::process::Command::new("true").spawn().unwrap();
    let pid = child.id();
    child.wait().unwrap();
    pid
}

#[cfg(unix)]
fn with_current_identity(mut claim: serde_json::Value) -> serde_json::Value {
    if let Some(machine) = aac_files::process::machine_id() {
        claim["machineId"] = serde_json::json!(machine);
    }
    if let Some(install) = aac_files::process::installation_id() {
        claim["installId"] = serde_json::json!(install);
    }
    if let Some(boot_instance) = aac_files::process::boot_instance() {
        claim["bootInstance"] = serde_json::json!(boot_instance);
    }
    claim
}

#[test]
#[cfg(unix)]
fn an_aged_legacy_takeover_gate_does_not_block_the_next_session_owner() {
    let (_root_dir, root) = temp_root();
    let auth = root.join("auth");
    private_dir(&auth);
    let (host, boot) = aac_files::process::host_boot().unwrap();
    let claim = with_current_identity(serde_json::json!({
        "pid": dead_pid(), "host": host, "boot": boot, "writer": "rust", "token": "crashed",
        "bootId": aac_files::process::boot_id().expect("this host reports a boot UUID")
    }));
    private_file(
        &auth.join("sessions.owner"),
        &serde_json::to_vec(&claim).unwrap(),
    );
    let gate = auth.join("sessions.owner.lock");
    std::fs::create_dir(&gate).unwrap();
    age(&gate, 61);
    let owner = auth_owner::SessionOwner::take(&root).expect("stale gate is reclaimed");
    owner.verify().unwrap();
    assert!(!gate.exists());
    drop(owner);
    assert!(!auth.join("sessions.owner").exists());
}

#[test]
#[cfg(target_os = "linux")]
fn a_crash_released_takeover_gate_is_reclaimed_immediately() {
    let (_root_dir, root) = temp_root();
    let auth = root.join("auth");
    private_dir(&auth);
    let (host, boot) = aac_files::process::host_boot().unwrap();
    let claim = with_current_identity(serde_json::json!({
        "pid": dead_pid(), "host": host, "boot": boot, "writer": "rust", "token": "crashed",
        "bootId": aac_files::process::boot_id().expect("this host reports a boot UUID")
    }));
    private_file(
        &auth.join("sessions.owner"),
        &serde_json::to_vec(&claim).unwrap(),
    );
    let gate = auth.join("sessions.owner.lock");
    let mut builder = std::fs::DirBuilder::new();
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o1700);
    }
    builder.create(&gate).unwrap();
    let owner = auth_owner::SessionOwner::take(&root).expect("crash-released gate");
    owner.verify().unwrap();
    assert!(!gate.exists());
    drop(owner);
}

#[test]
#[cfg(unix)]
fn a_quiet_claim_from_a_recreated_container_is_reclaimed_after_a_quiet_watch() {
    let (_root_dir, root) = temp_root();
    let auth = root.join("auth");
    private_dir(&auth);
    let claim = serde_json::json!({
        "pid": 7, "host": "killed-container.invalid", "boot": 29_000_000, "writer": "rust", "token": "killed"
    });
    let marker = auth.join("sessions.owner");
    private_file(&marker, &serde_json::to_vec(&claim).unwrap());
    age(&marker, 46);
    let started = std::time::Instant::now();
    let owner = auth_owner::SessionOwner::take(&root).expect("a quiet foreign claim");
    assert!(
        started.elapsed() >= std::time::Duration::from_secs(44),
        "an old-looking foreign claim is watched, not taken at once: {:?}",
        started.elapsed()
    );
    assert!(
        started.elapsed() < std::time::Duration::from_secs(55),
        "{:?}",
        started.elapsed()
    );
    owner.verify().unwrap();
    assert_ne!(
        std::fs::read(&marker).unwrap(),
        serde_json::to_vec(&claim).unwrap()
    );
    drop(owner);
    assert!(!marker.exists());
}

#[test]
#[cfg(unix)]
fn a_claim_from_this_host_with_a_live_pid_is_refused_at_once() {
    let (_root_dir, root) = temp_root();
    let auth = root.join("auth");
    private_dir(&auth);
    let (host, boot) = aac_files::process::host_boot().unwrap();
    let claim = serde_json::to_vec(&serde_json::json!({
        "pid": std::os::unix::process::parent_id(), "host": host, "boot": boot, "writer": "rust", "token": "live"
    }))
    .unwrap();
    let marker = auth.join("sessions.owner");
    private_file(&marker, &claim);
    age(&marker, 600);
    let started = std::time::Instant::now();
    let refused = auth_owner::SessionOwner::take(&root);
    assert_eq!(refused.err().map(|error| error.cause), Some(Cause::Busy));
    assert!(
        started.elapsed() < std::time::Duration::from_secs(1),
        "a same-host live owner is refused without waiting: {:?}",
        started.elapsed()
    );
    assert_eq!(std::fs::read(&marker).unwrap(), claim);
}

#[test]
#[cfg(unix)]
fn a_claim_with_another_installation_identity_is_watched_after_its_legacy_fields_are_ignored() {
    let (_root_dir, root) = temp_root();
    let auth = root.join("auth");
    private_dir(&auth);
    let marker = auth.join("sessions.owner");
    let mut claim: serde_json::Value = {
        let owner = auth_owner::SessionOwner::take(&root).expect("product claim template");
        let claim = serde_json::from_slice(&std::fs::read(&marker).expect("product claim file"))
            .expect("product claim JSON");
        drop(owner);
        claim
    };
    assert!(!marker.exists());
    let (host, boot) = aac_files::process::host_boot().unwrap();
    claim["pid"] = serde_json::json!(dead_pid());
    claim["host"] = serde_json::json!(host);
    claim["boot"] = serde_json::json!(boot);
    claim["token"] = serde_json::json!("another-installation");
    claim["installId"] = serde_json::json!("b".repeat(64));
    claim["bootInstance"] = serde_json::json!("4".repeat(64));
    if let Some(boot_id) = aac_files::process::boot_id() {
        claim["bootId"] = serde_json::json!(boot_id);
    }
    if let Some(boot_count) = aac_files::process::boot_count() {
        claim["bootCount"] = serde_json::json!(boot_count);
    }
    assert_ne!(
        claim["installId"].as_str(),
        aac_files::process::installation_id().as_deref()
    );
    assert_ne!(
        claim["bootInstance"].as_str(),
        aac_files::process::boot_instance().as_deref()
    );
    private_file(&marker, &serde_json::to_vec(&claim).unwrap());
    let started = std::time::Instant::now();
    let owner = auth_owner::SessionOwner::take(&root)
        .expect("another installation's claim is reclaimed after the watch");
    let waited = started.elapsed();
    assert!(
        waited >= std::time::Duration::from_secs(44),
        "the foreign claim was reclaimed after {waited:?}, without the watch"
    );
    assert!(
        waited < std::time::Duration::from_secs(55),
        "the foreign claim was not reclaimed after the watch: {waited:?}"
    );
    assert_ne!(
        std::fs::read(&marker).unwrap(),
        serde_json::to_vec(&claim).unwrap()
    );
    owner.verify().unwrap();
    drop(owner);
    assert!(!marker.exists());
}

#[test]
#[cfg(target_os = "linux")]
fn an_abandoned_empty_legacy_config_marker_is_reclaimed() {
    let (_dir, root) = temp_root();
    let marker = root.join("config.yaml.lock");
    private_file(&marker, b"");
    age(&marker, 6);
    let lock = ConfigLock::take(&root).expect("stale empty marker is reclaimed");
    assert!(marker.exists());
    drop(lock);
    assert!(!marker.exists());
}

#[test]
#[cfg(target_os = "linux")]
fn a_fresh_or_open_empty_config_marker_stays_busy() {
    let (_dir, root) = temp_root();
    let marker = root.join("config.yaml.lock");
    private_file(&marker, b"");
    assert_eq!(ConfigLock::take(&root).unwrap_err().cause, Cause::Busy);
    age(&marker, 6);
    let _child_process = CHILD_PROCESS_LOCK.lock().unwrap();
    let writer = std::fs::OpenOptions::new()
        .write(true)
        .open(&marker)
        .unwrap();
    assert_eq!(ConfigLock::take(&root).unwrap_err().cause, Cause::Busy);
    drop(writer);
    assert!(ConfigLock::take(&root).is_ok());
}

#[cfg(unix)]
#[test]
fn account_keys_folder_lease_exclusion_fsync_and_crash_recovery() {
    use std::os::unix::fs::PermissionsExt;
    if let Some(root) = std::env::var_os("AAC_FOLDER_LEASE_CHILD") {
        let root = PathBuf::from(root);
        let store =
            registry::claim_as_agent("account-keys", &root, Some("zai-12345678.json")).unwrap();
        store.write(b"{\"held\":1}").unwrap();
        std::fs::write(root.join("folder-lease-ready"), b"ready").unwrap();
        let mut sink = Vec::new();
        let _ = std::io::Read::read_to_end(&mut std::io::stdin(), &mut sink);
        return;
    }

    let (_dir, root) = temp_root();
    let _child_process = CHILD_PROCESS_LOCK.lock().unwrap();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "account_keys_folder_lease_exclusion_fsync_and_crash_recovery",
        ])
        .env("AAC_FOLDER_LEASE_CHILD", &root)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let ready = root.join("folder-lease-ready");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !ready.exists() {
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("folder lease fixture child did not become ready");
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    let busy = registry::claim_as_agent("account-keys", &root, Some("zai-87654321.json"));
    assert_eq!(busy.unwrap_err().cause, Cause::Busy);

    let keys = root.join("account-usage/keys");
    assert_eq!(
        std::fs::metadata(&keys).unwrap().permissions().mode() & 0o777,
        0o700
    );
    let mut entries: Vec<String> = std::fs::read_dir(&keys)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    entries.sort();
    assert_eq!(entries, ["zai-12345678.json"]);

    let key_file = keys.join("zai-12345678.json");
    assert_eq!(
        std::fs::metadata(&key_file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let policy = read::ReadPolicy::capped(4096)
        .mode(read::Mode::OwnerOnly)
        .ancestors(read::Ancestors::NoLinkBelow(&root));
    assert!(matches!(
        read::read(&key_file, &policy),
        read::Read::Bytes(ref bytes, _) if bytes == b"{\"held\":1}"
    ));

    child.kill().unwrap();
    assert!(!child.wait().unwrap().success());

    let recovered =
        registry::claim_as_agent("account-keys", &root, Some("zai-12345678.json")).unwrap();
    assert_eq!(recovered.read().unwrap(), b"{\"held\":1}");
    recovered.write(b"{\"recovered\":2}").unwrap();
    assert_eq!(recovered.read().unwrap(), b"{\"recovered\":2}");
    recovered.remove().unwrap();
    assert!(!key_file.exists());
}

#[cfg(all(unix, not(target_os = "linux")))]
#[test]
fn non_linux_writer_lease_enforces_exclusion_waits_and_cleans_up_on_drop() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, root) = temp_root();
    let lease_path = root.join("writer.lock");
    let first = WriterLease::try_take(&lease_path).unwrap();
    assert!(lease_path.is_dir());
    assert_eq!(
        std::fs::symlink_metadata(&lease_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    assert_eq!(
        WriterLease::try_take(&lease_path).unwrap_err().cause,
        Cause::Busy
    );

    let releaser = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(40));
        drop(first);
    });
    let second = WriterLease::take(&lease_path, std::time::Duration::from_secs(2)).unwrap();
    releaser.join().unwrap();
    assert!(lease_path.is_dir());
    drop(second);
    assert!(!lease_path.exists());
}
