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

struct Started {
    healthy: bool,
    stderr: String,
    code: Option<i32>,
}

fn starts_raw(raw_line: &str) -> Started {
    let dir = support::private_root("aac-http-").unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let boot = root.join("run").join(format!("aac-http-{BOOT_ID}"));
    private(&root.join("run"));
    private(&boot);
    let socket = boot.join("http.sock");
    let raw_line = raw_line
        .replace("__CCS_DIR__", &root.to_string_lossy())
        .replace("__SOCKET_PATH__", &socket.to_string_lossy());
    let mut child = Command::new(env!("CARGO_BIN_EXE_aac-http"))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .env_clear()
        .env("HOME", &root)
        .env("CCS_HOME", &root)
        .spawn()
        .unwrap();
    if !raw_line.is_empty() {
        writeln!(child.stdin.as_mut().unwrap(), "{raw_line}").unwrap();
    } else {
        drop(child.stdin.take());
    }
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

fn starts(files: Option<Value>) -> Started {
    let mut line = json!({
        "ccsDir": "__CCS_DIR__",
        "socketPath": "__SOCKET_PATH__",
        "secret": SECRET,
        "bootId": BOOT_ID,
    });
    if let Some(files) = files {
        line["files"] = files;
    }
    starts_raw(&line.to_string())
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
    for started in [starts(None), starts(Some(Value::Object(owners())))] {
        assert!(started.healthy, "{}", started.stderr);
        assert_eq!(started.stderr, "", "a boot that starts says nothing");
    }
    let mut settings = owners();
    settings.insert("account-refresh-settings".into(), json!("rust-service"));
    assert!(starts(Some(Value::Object(settings))).healthy);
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
    let shape = starts(Some(json!(["ts"])));
    assert!(!shape.healthy);
    assert_eq!(shape.code, Some(1));
    assert!(
        shape.stderr.contains("invalid boot input"),
        "{}",
        shape.stderr
    );
}

#[test]
fn a_newer_or_malformed_boot_line_logs_its_refusal_reason() {
    let newer = starts_raw(
        &json!({
            "ccsDir": "__CCS_DIR__",
            "socketPath": "__SOCKET_PATH__",
            "secret": SECRET,
            "bootId": BOOT_ID,
            "futureBootOption": true,
        })
        .to_string(),
    );
    assert!(!newer.healthy);
    assert_eq!(newer.code, Some(1));
    assert!(
        newer.stderr.contains("invalid boot input")
            && newer.stderr.contains("unexpected boot key")
            && newer.stderr.contains("futureBootOption"),
        "expected unexpected boot key reason: {}",
        newer.stderr
    );
    assert!(!newer.stderr.contains(SECRET));

    let missing = starts_raw(
        &json!({
            "ccsDir": "__CCS_DIR__",
            "socketPath": "__SOCKET_PATH__",
            "secret": SECRET,
        })
        .to_string(),
    );
    assert!(!missing.healthy);
    assert_eq!(missing.code, Some(1));
    assert!(
        missing.stderr.contains("missing boot key") && missing.stderr.contains("bootId"),
        "expected missing boot key reason: {}",
        missing.stderr
    );
    assert!(!missing.stderr.contains(SECRET));

    let duplicate = starts_raw(&format!(
        r#"{{"ccsDir":"__CCS_DIR__","socketPath":"__SOCKET_PATH__","secret":"{SECRET}","bootId":"{BOOT_ID}","bootId":"{BOOT_ID}"}}"#
    ));
    assert!(!duplicate.healthy);
    assert_eq!(duplicate.code, Some(1));
    assert!(
        duplicate.stderr.contains("duplicate boot key") && duplicate.stderr.contains("bootId"),
        "expected duplicate boot key reason: {}",
        duplicate.stderr
    );
    assert!(!duplicate.stderr.contains(SECRET));

    let bad_files = starts(Some(json!(["ts"])));
    assert!(!bad_files.healthy);
    assert_eq!(bad_files.code, Some(1));
    assert!(
        bad_files.stderr.contains("invalid boot field") && bad_files.stderr.contains("files"),
        "expected invalid boot field reason: {}",
        bad_files.stderr
    );
    assert!(!bad_files.stderr.contains(SECRET));

    let bad_secret = starts_raw(
        &json!({
            "ccsDir": "__CCS_DIR__",
            "socketPath": "__SOCKET_PATH__",
            "secret": [SECRET],
            "bootId": BOOT_ID,
        })
        .to_string(),
    );
    assert!(!bad_secret.healthy);
    assert_eq!(bad_secret.code, Some(1));
    assert!(
        bad_secret.stderr.contains("invalid boot field") && bad_secret.stderr.contains("secret"),
        "expected invalid boot field reason without secret: {}",
        bad_secret.stderr
    );
    assert!(!bad_secret.stderr.contains(SECRET));

    let empty = starts_raw("");
    assert!(!empty.healthy);
    assert_eq!(empty.code, Some(1));
    assert!(
        empty.stderr.contains("empty boot line"),
        "expected empty boot line reason: {}",
        empty.stderr
    );
}
