#![cfg(test)]

use super::*;
use std::{
    io::{BufRead, BufReader},
    os::unix::fs::PermissionsExt,
    process::Child,
};

struct Fixture {
    native: Native,
    _root: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("temporary fixture");
        let native = Native::new(
            root.path().into(),
            root.path().into(),
            std::env::current_exe().expect("test executable"),
            root.path().join("state"),
        );
        fs::create_dir_all(native.socket().parent().expect("socket parent")).expect("control");
        Self {
            native,
            _root: root,
        }
    }

    fn spec(&self, child: bool) -> LaunchSpec {
        LaunchSpec {
            app: "codex-app-server".into(),
            exe: self.native.executable.to_str().expect("test binary").into(),
            args: [
                "--exact",
                "codex_update::native::tests::helper_process_fixture",
            ]
            .map(str::to_owned)
            .into(),
            cwd: Some(self.native.home.to_str().expect("fixture root").into()),
            env: Some(vec![
                (
                    "CODEX_HOME".into(),
                    self.native.home.to_str().expect("home").into(),
                ),
                (
                    "AAC_D1_FIXTURE".into(),
                    if child { "child" } else { "server" }.into(),
                ),
            ]),
            log_file: None,
        }
    }
}

/// Owns the child handle for each fixture explicitly launched by this test.
struct TestChild(Child);
impl Drop for TestChild {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.wait();
    }
}

fn other_process(exe: &Path, home: &Path, args: &[&str]) -> TestChild {
    TestChild(
        std::process::Command::new(exe)
            .args(["-c", "read -r _", "codex", "app-server"])
            .args(args)
            .env_clear()
            .env("CODEX_HOME", home)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("unowned fixture"),
    )
}

fn ssh_proxy(exe: &Path, home: &Path) -> (TestChild, u32) {
    let sshd = home.join("sshd-session");
    fs::copy("/bin/bash", &sshd).expect("SSH supervisor fixture");
    let mut wrapper = TestChild(
        std::process::Command::new(sshd)
            .args([
                "-c",
                r#"exec 3<&0; "$1" -c 'read -r _' codex app-server proxy <&3 & child=$!; printf '%s\n' "$child"; wait "$child""#,
                "sshd-session",
            ])
            .arg(exe)
            .env_clear()
            .env("CODEX_HOME", home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("SSH fixture"),
    );
    let mut line = String::new();
    BufReader::new(wrapper.0.stdout.take().expect("proxy pid pipe"))
        .read_line(&mut line)
        .expect("proxy pid");
    (wrapper, line.trim().parse().expect("proxy pid number"))
}

fn assert_alive(proc: &Path) {
    let stat = fs::read_to_string(proc.join("stat")).expect("fixture process remains");
    let (_, fields) = stat.rsplit_once(") ").expect("fixture process state");
    assert!(!matches!(
        fields.split_ascii_whitespace().next(),
        Some("X" | "Z")
    ));
}

#[tokio::test]
async fn unrecorded_helpers_are_never_signalled() {
    let mut f = Fixture::new();
    let managed = f.native.home.join("managed");
    fs::create_dir(&managed).expect("managed fixture");
    let managed = managed.join("codex");
    fs::copy("/bin/bash", &managed).expect("managed binary");
    f.native.executable = managed.clone();
    let other = f.native.home.join("codex");
    fs::copy("/bin/bash", &other).expect("alternate install");
    let mut alternate = other_process(&other, &f.native.home, &["--listen", "unix://"]);
    let (_ssh, proxy) = ssh_proxy(&managed, &f.native.home);
    let mut hand_started = other_process(&managed, &f.native.home, &["--listen", "unix://"]);
    let socket = f.native.socket();
    let listener = tokio::net::UnixListener::bind(&socket).expect("unowned socket");

    assert_eq!(f.native.stop().await, Ok((false, 0)));
    assert!(matches!(f.native.start().await, Ok(Started::Manual)));
    assert!(f.native.record().is_none());
    assert!(alternate.0.try_wait().expect("alternate").is_none());
    assert_alive(Path::new(&format!("/proc/{proxy}")));
    assert!(hand_started.0.try_wait().expect("hand started").is_none());
    drop(listener);
    assert!(socket.exists());
}

#[tokio::test]
async fn recorded_helper_restarts_and_its_unrelated_child_survives() {
    let f = Fixture::new();
    assert!(matches!(
        f.native.start_helper(f.spec(true)).await,
        Ok(Started::Launched)
    ));
    let first = f
        .native
        .verify()
        .await
        .expect("owned hello")
        .expect("first identity");
    assert_eq!(
        fs::metadata(f.native.state.join(RECORD))
            .expect("record")
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    let child_file = f.native.home.join("child-pid");
    let child = fs::read_to_string(&child_file)
        .expect("child pid")
        .parse::<i32>()
        .expect("number");
    let child_proc = PathBuf::from(format!("/proc/{child}"));

    // An updater process that starts fresh can reconstruct the stop proof from disk.
    let mut updater = Native::new(
        f.native.user_home.clone(),
        f.native.home.clone(),
        f.native.executable.clone(),
        f.native.state.clone(),
    );
    let record = updater.record().expect("valid launch record");
    let mut wrong_start = serde_json::to_value(&record).expect("encoded fixture");
    wrong_start["start_ticks"] = (record.start_ticks() + 1).into();
    aac_files::share::write_atomically(&updater.state, RECORD, &wrong_start.to_string(), 0o600)
        .expect("stale fixture");
    assert_eq!(updater.stop().await, Ok((false, 0)));
    ready(&updater.socket(), record.pid())
        .await
        .expect("the stale record must leave the live process alone");
    record
        .write(&updater.state, RECORD)
        .expect("restore the test's launch record");

    assert_eq!(updater.stop().await, Ok((true, 0)));
    assert_alive(&child_proc);
    assert!(updater.restart_pending());
    updater.release();
    fs::remove_file(updater.socket()).expect("remove the stopped fixture socket");
    assert!(matches!(
        updater.start_helper(f.spec(false)).await,
        Ok(Started::Launched)
    ));
    assert_ne!(updater.verify().await.expect("owned hello"), Some(first));

    assert_eq!(updater.stop().await, Ok((true, 0)));
    std::fs::write(f.native.home.join("child-done"), b"done").expect("release fixture child");
    // The orphaned child has a bounded lifetime even when the assertion fails.
    for _ in 0..100 {
        let Ok(stat) = fs::read_to_string(child_proc.join("stat")) else {
            return;
        };
        if stat
            .rsplit_once(") ")
            .is_some_and(|(_, rest)| rest.starts_with("Z "))
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("fixture child did not exit");
}

#[test]
fn helper_process_fixture() {
    let Some(mode) = std::env::var_os("AAC_D1_FIXTURE") else {
        return;
    };
    let home = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .expect("fixture home");
    let socket = home.join("app-server-control/app-server-control.sock");
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("fixture runtime")
        .block_on(async {
            if mode == "child" {
                let child = tokio::process::Command::new("/bin/sh")
                    .args([
                        "-c",
                        r#"i=0; while [ "$i" -lt 100 ] && [ ! -f child-done ]; do sleep .1; i=$((i+1)); done"#,
                    ])
                    .current_dir(&home)
                    .spawn()
                    .expect("unrelated fixture child");
                let pid = child.id().expect("fixture pid");
                fs::write(home.join("child-pid"), pid.to_string()).expect("write child pid");
                // It deliberately outlives this fixture server and exits by itself.
                drop(child);
            }
            let listener = tokio::net::UnixListener::bind(&socket).expect("fixture socket");
            let serve = async {
                loop {
                    let (stream, _) = listener.accept().await.expect("fixture accept");
                    tokio::spawn(serve_fixture(stream, "idle", false));
                }
            };
            let _ = tokio::time::timeout(Duration::from_secs(15), serve).await;
        });
}

async fn serve_fixture(stream: UnixStream, status: &str, repeat: bool) {
    let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await else {
        return;
    };
    while let Some(Ok(Message::Text(text))) = ws.next().await {
        let request: serde_json::Value = serde_json::from_str(&text).expect("fixture request");
        let result = match request["method"].as_str().expect("fixture method") {
            "initialize" => serde_json::json!({}),
            "initialized" => continue,
            "thread/loaded/list" => serde_json::json!({
                "data": ["fixture"],
                "nextCursor": if repeat { Some("again") } else { None },
            }),
            "thread/read" => {
                assert_eq!(request["params"]["includeTurns"], false);
                serde_json::json!({"thread":{"status":{"type":status}}})
            }
            method => panic!("unexpected fixture method: {method}"),
        };
        if ws
            .send(Message::Text(
                serde_json::json!({
                    "id": request["id"],
                    "result": result,
                })
                .to_string()
                .into(),
            ))
            .await
            .is_err()
        {
            break;
        }
    }
}

#[tokio::test]
async fn idle_check_rejects_wrong_peer_busy_unknown_and_repeating_pages() {
    let own_pid = i32::try_from(std::process::id()).expect("fixture pid");
    for (pid, status, repeat, expected) in [
        (own_pid, "idle", false, Ok(())),
        (own_pid, "active", false, Err(Error::Busy)),
        (own_pid, "missing", false, Err(Error::Busy)),
        (own_pid, "idle", true, Err(Error::Busy)),
        (own_pid + 1, "idle", false, Err(Error::Busy)),
    ] {
        let f = Fixture::new();
        let socket = f.native.socket();
        let listener = tokio::net::UnixListener::bind(&socket).expect("socket");
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.expect("accept");
            serve_fixture(stream, status, repeat).await;
        });
        assert_eq!(check_idle(&socket, pid).await, expected);
        server.await.expect("fixture server");
    }
}

#[tokio::test]
async fn startup_locks_cover_native_and_legacy_socket_paths() {
    let mut f = Fixture::new();
    let target = f.native.home.join("native.sock");
    let _listener = std::os::unix::net::UnixListener::bind(&target).expect("socket");
    std::os::unix::fs::symlink(&target, f.native.socket()).expect("link");
    f.native.lock().await.expect("locks");
    let native = File::open(f.native.home.join("native.sock.lock")).expect("native lock");
    let legacy = File::open(
        f.native
            .home
            .join("app-server-control/app-server-startup.lock"),
    )
    .expect("legacy lock");
    assert!(native.try_lock_exclusive().is_err());
    assert!(legacy.try_lock_exclusive().is_err());
    drop(f.native);
    assert!(native.try_lock_exclusive().is_ok());
    assert!(legacy.try_lock_exclusive().is_ok());
}
