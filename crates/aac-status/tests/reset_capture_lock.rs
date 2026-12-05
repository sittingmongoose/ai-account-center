#![allow(clippy::unwrap_used)]
use aac_status::reset::{Identity, Store};
#[cfg(unix)]
use std::time::Instant;
use std::{
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

fn identity(account: &str) -> Identity {
    Identity {
        provider: "claude".into(),
        account: account.into(),
        organization: "fixture-organization".into(),
        profile: "fixture-profile".into(),
        host: "fixture-host".into(),
    }
}

fn claims_dir() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let db = dir.path().join("claims.sqlite");
    (dir, db)
}

fn blocking_capture(
    db: PathBuf,
    account: &'static str,
    login: &'static str,
    entered: mpsc::Sender<()>,
    release: mpsc::Receiver<()>,
) -> std::thread::JoinHandle<Result<String, &'static str>> {
    std::thread::spawn(move || {
        let mut store = Store::open(&db).unwrap();
        let (_, ticket) = store.capture_identity_read(account, || {
            let _ = entered.send(());
            let _ = release.recv();
            Ok(((), identity(login)))
        })?;
        Ok(ticket.sequence)
    })
}

#[test]
fn second_capture_for_the_same_account_is_already_running() {
    let (_dir, db) = claims_dir();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let holder = blocking_capture(db.clone(), "claude:dual", "account-a", entered_tx, release_rx);
    entered_rx
        .recv_timeout(Duration::from_secs(15))
        .expect("first capture must enter its step");

    let mut second = Store::open(&db).unwrap();
    let refused = second
        .capture_identity_read("claude:dual", || Ok(((), identity("account-a"))))
        .map(|_| ())
        .unwrap_err();
    assert_eq!(refused, "already-running");
    let refused_plain = second.capture_read("claude:dual", || Ok(())).map(|_| ()).unwrap_err();
    assert_eq!(refused_plain, "already-running");

    release_tx.send(()).unwrap();
    let first_sequence = holder.join().unwrap().unwrap();

    let (_, ticket) = second
        .capture_identity_read("claude:dual", || Ok(((), identity("account-a"))))
        .unwrap();
    assert!(
        ticket.sequence.parse::<i64>().unwrap() > first_sequence.parse::<i64>().unwrap(),
        "after release a later capture runs and takes a later ticket"
    );
}

#[test]
fn captures_for_different_accounts_run_in_parallel() {
    let (_dir, db) = claims_dir();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let holder = blocking_capture(db.clone(), "claude:one", "account-a", entered_tx, release_rx);
    entered_rx
        .recv_timeout(Duration::from_secs(15))
        .expect("first capture must enter its step");

    let mut other = Store::open(&db).unwrap();
    let (_, ticket) = other
        .capture_identity_read("claude:two", || Ok(((), identity("account-b"))))
        .unwrap();
    assert!(!ticket.sequence.is_empty());

    release_tx.send(()).unwrap();
    holder.join().unwrap().unwrap();
}

#[test]
fn capture_lock_file_is_private_and_never_names_the_account() {
    let (dir, db) = claims_dir();
    let mut store = Store::open(&db).unwrap();
    store
        .capture_identity_read("claude:person@example.test", || Ok(((), identity("account-a"))))
        .unwrap();
    let names: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        names.iter().all(|n| !n.contains("person@example.test")),
        "no entry may carry the account text: {names:?}"
    );
    let locks: Vec<&String> = names.iter().filter(|n| n.ends_with(".lock")).collect();
    assert_eq!(locks.len(), 1, "one per-account lock file: {names:?}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.path().join(locks[0]))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }
    let bytes = std::fs::read(dir.path().join(locks[0])).unwrap();
    assert!(bytes.is_empty(), "lock file stays empty");
}

#[cfg(unix)]
#[test]
fn a_finished_capture_frees_the_lease_while_a_forked_child_still_holds_its_handle() {
    use std::io::{Read, Write};
    use std::os::fd::AsRawFd;
    use std::os::unix::process::CommandExt;

    let (_dir, db) = claims_dir();
    let (mut forked, mut tell_forked) = std::io::pipe().unwrap();
    let (mut may_exec, mut let_exec) = std::io::pipe().unwrap();
    let parents_end = let_exec.as_raw_fd();
    let mut store = Store::open(&db).unwrap();
    let (child, _) = store
        .capture_identity_read("claude:dual", || {
            let child = std::thread::spawn(move || {
                let mut command = std::process::Command::new("true");
                unsafe {
                    command.pre_exec(move || {
                        libc::close(parents_end);
                        tell_forked.write_all(b"f")?;
                        may_exec.read_exact(&mut [0u8; 1])
                    });
                }
                command.status()
            });
            forked.read_exact(&mut [0u8; 1]).unwrap();
            Ok((child, identity("account-a")))
        })
        .unwrap();

    let next = store
        .capture_identity_read("claude:dual", || Ok(((), identity("account-a"))))
        .map(|_| ());
    let_exec.write_all(b"g").unwrap();
    assert!(child.join().unwrap().unwrap().success());
    assert_eq!(
        next,
        Ok(()),
        "a child forked during the capture and not yet started kept the finished capture's lease"
    );
}

#[test]
#[ignore = "child entry point: the crash test spawns this binary"]
fn capture_lock_child_holder() {
    let Ok(dir) = std::env::var("AAC_CAPTURE_LOCK_CHILD_DIR") else {
        return;
    };
    let db = Path::new(&dir).join("claims.sqlite");
    let mut store = Store::open(&db).unwrap();
    let _: Result<_, _> = store.capture_identity_read("claude:dual", || -> Result<((), Identity), &'static str> {
        std::fs::write(Path::new(&dir).join("ready"), b"held").unwrap();
        loop {
            std::thread::sleep(Duration::from_secs(60));
        }
    });
}

#[cfg(unix)]
struct KillOnDrop(std::process::Child);
#[cfg(unix)]
impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(unix)]
#[test]
fn crashed_holder_releases_the_capture_lock() {
    let (dir, db) = claims_dir();
    let exe = std::env::current_exe().unwrap();
    let mut child = KillOnDrop(
        std::process::Command::new(exe)
            .args(["--exact", "capture_lock_child_holder", "--nocapture", "--ignored"])
            .env("AAC_CAPTURE_LOCK_CHILD_DIR", dir.path())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap(),
    );
    let ready = dir.path().join("ready");
    let deadline = Instant::now() + Duration::from_secs(60);
    while !ready.is_file() {
        assert!(Instant::now() < deadline, "child holder never entered its step");
        assert!(child.0.try_wait().unwrap().is_none(), "child holder exited early");
        std::thread::sleep(Duration::from_millis(25));
    }
    let mut store = Store::open(&db).unwrap();
    let refused = store
        .capture_identity_read("claude:dual", || Ok(((), identity("account-a"))))
        .map(|_| ())
        .unwrap_err();
    assert_eq!(refused, "already-running");

    child.0.kill().unwrap();
    child.0.wait().unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        match store.capture_identity_read("claude:dual", || Ok(((), identity("account-a")))) {
            Ok(_) => break,
            Err("already-running") if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(other) => panic!("capture after holder crash failed: {other}"),
        }
    }
}
