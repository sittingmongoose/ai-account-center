//! L2: the boot JSON carries each private-file registry row's writer as TS resolved it at start.
//! The service starts only when that map names exactly the registry's rows and gives the service
//! no row that does not move with a route group. Real binary, real socket, temporary data only.
//! Failed against the base (12b4a400c): a boot with `files` never started.
#![cfg(unix)]
#![allow(clippy::unwrap_used)]
#[path = "support/private_root.rs"]
mod support;

use serde_json::{Map, Value, json};
use std::{
    fs,
    io::{Read, Write},
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const SECRET: &str = "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";
const BOOT_ID: &str = "0123456789abcdef01234567";

fn private(path: &Path) {
    fs::create_dir_all(path).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

/// What a start attempt left behind: whether health answered, its stderr, and its exit code.
struct Started {
    healthy: bool,
    stderr: String,
    code: Option<i32>,
}

/// Start the service with `files` (or none) and report whether it answered health, plus what it
/// said on the way out: a refusal that crashes, panics or misses the deadline is not the refusal
/// this test is about (TEST-AUDIT HD-13).
fn starts(files: Option<Value>) -> Started {
    let dir = support::private_root("aac-http-").unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let boot = root.join("run").join(format!("aac-http-{BOOT_ID}"));
    private(&root.join("run"));
    private(&boot);
    let socket = boot.join("http.sock");
    let mut child = Command::new(env!("CARGO_BIN_EXE_aac-http"))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .env_clear()
        .env("HOME", &root)
        .env("CCS_HOME", &root)
        .spawn()
        .unwrap();
    let mut line = json!({"ccsDir":root,"socketPath":socket,"secret":SECRET,"bootId":BOOT_ID});
    if let Some(files) = files {
        line["files"] = files;
    }
    writeln!(child.stdin.as_mut().unwrap(), "{line}").unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let healthy = loop {
        if child.try_wait().unwrap().is_some() {
            break false;
        }
        if socket.exists() && health(&socket) {
            break true;
        }
        if Instant::now() >= deadline {
            break false;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let _ = child.kill();
    let status = child.wait().ok();
    let mut stderr = String::new();
    if let Some(mut pipe) = child.stderr.take() {
        let _ = pipe.read_to_string(&mut stderr);
    }
    Started {
        healthy,
        stderr,
        code: status.and_then(|status| status.code()),
    }
}

fn health(socket: &Path) -> bool {
    let Ok(mut stream) = UnixStream::connect(socket) else {
        return false;
    };
    let principal = json!({"kind":"session","id":"public-health","role":"public"});
    let _ = write!(
        stream,
        "GET /api/health HTTP/1.1\r\nHost: private\r\nConnection: close\r\nx-aac-boot-secret: {SECRET}\r\nx-aac-principal: {principal}\r\n\r\n"
    );
    let mut raw = String::new();
    let _ = stream.read_to_string(&mut raw);
    raw.starts_with("HTTP/1.1 200")
}

fn owners() -> Map<String, Value> {
    let registry: Value =
        serde_json::from_str(include_str!("../../../config/private-files.json")).unwrap();
    registry["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (row["id"].as_str().unwrap().to_owned(), row["owner"].clone()))
        .collect()
}

#[test]
fn the_service_starts_only_with_the_registrys_owners() {
    // Without the map (a test harness), and with TS's resolved map: every row's own owner.
    for started in [starts(None), starts(Some(Value::Object(owners())))] {
        assert!(started.healthy, "{}", started.stderr);
        assert_eq!(started.stderr, "", "a boot that starts says nothing");
    }
    let mut settings = owners();
    settings.insert("account-refresh-settings".into(), json!("rust-service"));
    assert!(starts(Some(Value::Object(settings))).healthy);
    // A row missing, an unknown row, a row given to the service that moves with no group, or
    // an owner word the registry does not know: the boot is refused.
    let mut missing = owners();
    missing.remove("account-keys");
    let mut unknown = owners();
    unknown.insert("zz-unknown".into(), json!("ts"));
    let mut moved = owners();
    moved.insert("usage-hub-key".into(), json!("rust-service"));
    let mut word = owners();
    word.insert("account-visibility".into(), json!("python"));
    for (name, files) in [
        ("missing", missing),
        ("unknown", unknown),
        ("moved", moved),
        ("word", word),
    ] {
        let started = starts(Some(Value::Object(files)));
        assert!(!started.healthy, "{name}: a mismatched map must refuse");
        // The refusal names the reason and is not a panic, a crash or the ten-second deadline: the
        // boot parsed and the owners check refused it (TEST-AUDIT HD-13).
        assert_eq!(started.code, Some(1), "{name}: {}", started.stderr);
        assert!(
            started
                .stderr
                .contains("boot owners differ from the registry"),
            "{name}: the refusal must name the reason: {}",
            started.stderr
        );
        assert!(!started.stderr.contains("panicked"), "{name}");
        assert!(
            !started.stderr.contains("invalid boot input"),
            "{name}: the boot parsed; the owners check is what refused: {}",
            started.stderr
        );
    }
    // A `files` value that is not the map shape never reaches the owners check.
    let shape = starts(Some(json!(["ts"])));
    assert!(!shape.healthy);
    assert_eq!(shape.code, Some(1));
    assert!(
        shape.stderr.contains("invalid boot input"),
        "{}",
        shape.stderr
    );
}
