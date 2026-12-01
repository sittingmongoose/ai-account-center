//! Real child-process checks of the private boundary; all data is temporary.
#![cfg(unix)]
#[path = "support/private_root.rs"]
mod support;

use serde_json::{Value, json};
use std::{
    error::Error,
    fs,
    io::{BufRead, BufReader, Read, Write},
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
type Result<T> = std::result::Result<T, Box<dyn Error>>;

struct Service {
    child: Child,
    root: tempfile::TempDir,
    socket: PathBuf,
}
impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Service {
    fn start() -> Result<Self> {
        Self::start_with_settings_owner(false)
    }

    fn start_with_settings_owner(owns_settings: bool) -> Result<Self> {
        Self::start_with_settings_owner_and_reports(owns_settings, None)
    }

    /// F16: the Status file routes derive their roots from the service's own environment, so a case
    /// that serves a file hands the child its reports root instead of naming one in the request.
    fn start_with_settings_owner_and_reports(
        owns_settings: bool,
        reports: Option<&std::path::Path>,
    ) -> Result<Self> {
        let root = support::private_root("aac-http-")?;
        let run = root.path().join("run");
        let directory = run.join(format!("aac-http-{}", "a".repeat(24)));
        fs::create_dir_all(&directory)?;
        for p in [&run, &directory] {
            fs::set_permissions(p, fs::Permissions::from_mode(0o700))?;
        }
        let socket = directory.join("http.sock");
        // The reset sweep reads `XDG_RUNTIME_DIR` (and `AAC_RUST_RUN_DIR` outranks it), so the
        // child gets the fixture's folder, never the caller's.
        let runtime = support::runtime_dir(root.path())?;
        let mut command = Command::new(env!("CARGO_BIN_EXE_aac-http"));
        command
            .env("XDG_RUNTIME_DIR", &runtime)
            .env("AAC_RUST_RUN_DIR", &runtime);
        if let Some(reports) = reports {
            command.env("AAC_AGENT_REPORTS_DIR", reports);
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let mut boot = json!({"ccsDir":fs::canonicalize(root.path())?,"socketPath":socket,"secret":"b".repeat(64),"bootId":"a".repeat(24)});
        if owns_settings {
            boot["files"] = json!(settings_owners()?);
        }
        writeln!(child.stdin.as_mut().ok_or("stdin missing")?, "{boot}")?;
        let deadline = Instant::now() + Duration::from_secs(5);
        while !socket.exists() {
            if child.try_wait()?.is_some() || Instant::now() >= deadline {
                return Err("service failed to start".into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        // Socket metadata can exist briefly before chmod, but it cannot be accepted before chmod.
        let service = Self {
            child,
            root,
            socket,
        };
        assert!(
            service
                .await_answer("/api/health", &principal("session", "public"), deadline)?
                .starts_with("HTTP/1.1 200")
        );
        Ok(service)
    }
    fn request(
        &self,
        path: &str,
        secret: Option<&str>,
        principal: Option<&str>,
        method: &str,
    ) -> Result<String> {
        self.request_input(path, secret, principal, method, None)
    }
    /// The socket path exists from `bind()` on, but the listener answers only after `listen()`:
    /// a parallel run can meet a refused connect between the two, so probe until it answers.
    /// `deadline` is the caller's startup deadline: retrying costs the start no extra budget.
    fn await_answer(&self, path: &str, principal: &str, deadline: Instant) -> Result<String> {
        loop {
            match self.request(path, Some(&"b".repeat(64)), Some(principal), "GET") {
                Ok(answer) => return Ok(answer),
                Err(error) => {
                    if Instant::now() >= deadline {
                        return Err(error);
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        }
    }
    fn request_input(
        &self,
        path: &str,
        secret: Option<&str>,
        principal: Option<&str>,
        method: &str,
        input: Option<&Value>,
    ) -> Result<String> {
        let mut stream = UnixStream::connect(&self.socket)?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        let mut wire = Vec::new();
        write!(
            wire,
            "{method} {path} HTTP/1.1\r\nHost: private\r\nConnection: close\r\n"
        )?;
        if let Some(s) = secret {
            write!(wire, "x-aac-boot-secret: {s}\r\n")?;
        }
        if let Some(p) = principal {
            write!(wire, "x-aac-principal: {p}\r\n")?;
        }
        if let Some(input) = input {
            let body = serde_json::to_vec(input)?;
            write!(
                wire,
                "content-type: application/json\r\ncontent-length: {}\r\n\r\n",
                body.len()
            )?;
            wire.extend_from_slice(&body);
        } else {
            wire.extend_from_slice(b"\r\n");
        }
        // Admission can send a refusal and close as soon as it has the headers.
        stream.write_all(&wire)?;
        let mut result = String::new();
        stream.read_to_string(&mut result)?;
        Ok(result)
    }
    fn body(&self, path: &str) -> Result<Value> {
        let result = self.request(
            path,
            Some(&"b".repeat(64)),
            Some(&principal("session", "admin")),
            "GET",
        )?;
        assert!(result.starts_with("HTTP/1.1 200"), "{result}");
        Ok(serde_json::from_str(
            result.split_once("\r\n\r\n").ok_or("no body")?.1,
        )?)
    }
}
fn principal(kind: &str, role: &str) -> String {
    json!({"kind":kind,"id":if role == "public" {"public-health"} else {"fixture-admin"},"role":role}).to_string()
}

fn settings_owners() -> Result<std::collections::BTreeMap<String, String>> {
    Ok(aac_files::registry::rows()?
        .iter()
        .map(|row| {
            let owner = if row.id == "account-refresh-settings" {
                "rust-service"
            } else {
                row.owner.word()
            };
            (row.id.clone(), owner.to_owned())
        })
        .collect())
}

#[test]
fn settings_writes_require_the_session_and_the_registry_lease() -> Result<()> {
    let path = "/api/accounts/settings";
    let secret = "b".repeat(64);
    let session = principal("session", "admin");
    let device = principal("device", "device");
    let value = json!({ "refreshIntervalSeconds": 120 });
    let legacy = Service::start()?;
    assert!(
        legacy
            .request_input(path, Some(&secret), Some(&session), "PUT", Some(&value))?
            .starts_with("HTTP/1.1 503")
    );
    assert!(
        !legacy
            .root
            .path()
            .join("account-refresh-settings.json")
            .exists()
    );

    let service = Service::start_with_settings_owner(true)?;
    let request = |secret: Option<&str>, principal: &str| {
        service.request_input(path, secret, Some(principal), "PUT", Some(&value))
    };
    assert!(request(None, &session)?.starts_with("HTTP/1.1 401"));
    assert!(request(Some(&secret), &device)?.starts_with("HTTP/1.1 401"));

    let root = fs::canonicalize(service.root.path())?;
    let rows = aac_files::registry::rows()?;
    let owners = aac_files::registry::Owners::from_boot(rows, &settings_owners()?)?;
    let held = owners.claim(rows, "account-refresh-settings", &root, None)?;
    assert!(request(Some(&secret), &session)?.starts_with("HTTP/1.1 503"));
    drop(held);

    let target = root.join("unrelated.json");
    let settings = root.join("account-refresh-settings.json");
    let temporary = root.join("account-refresh-settings.json.old.tmp");
    fs::write(&target, b"leave this file alone")?;
    fs::write(&temporary, b"old staging file")?;
    std::os::unix::fs::symlink(&target, &settings)?;
    assert!(request(Some(&secret), &session)?.ends_with(r#"{"refreshIntervalSeconds":120}"#));
    assert_eq!(fs::read(&target)?, b"leave this file alone");
    assert_eq!(
        fs::read_to_string(&settings)?,
        "{\"refreshIntervalSeconds\":120}\n"
    );
    assert_eq!(
        fs::symlink_metadata(&settings)?.permissions().mode() & 0o777,
        0o600
    );
    assert!(!temporary.exists());
    Ok(())
}

#[test]
fn signed_in_settings_write_accepts_headers_before_the_body() -> Result<()> {
    let service = Service::start_with_settings_owner(true)?;
    let stream = UnixStream::connect(&service.socket)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut connection = BufReader::new(stream);
    let body = r#"{"refreshIntervalSeconds":120}"#;
    let secret = "b".repeat(64);
    let session = principal("session", "admin");
    let headers = format!(
        "PUT /api/accounts/settings HTTP/1.1\r\nHost: private\r\nConnection: close\r\n\
         x-aac-boot-secret: {secret}\r\nx-aac-principal: {session}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\nExpect: 100-continue\r\n\r\n",
        body.len()
    );
    connection.get_mut().write_all(headers.as_bytes())?;

    // The interim reply proves the server handled the headers before we sent the body.
    let mut interim = String::new();
    connection.read_line(&mut interim)?;
    assert_eq!(interim, "HTTP/1.1 100 Continue\r\n");
    interim.clear();
    connection.read_line(&mut interim)?;
    assert_eq!(interim, "\r\n");
    connection.get_mut().write_all(body.as_bytes())?;

    let mut reply = String::new();
    connection.read_to_string(&mut reply)?;
    assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
    let returned: Value = serde_json::from_str(reply.split_once("\r\n\r\n").ok_or("no body")?.1)?;
    assert_eq!(returned, json!({"refreshIntervalSeconds": 120}));
    assert_eq!(
        fs::read_to_string(service.root.path().join("account-refresh-settings.json"))?,
        format!("{body}\n")
    );
    Ok(())
}

#[test]
fn unsigned_socket_requests_are_401_and_permissions_are_private() -> Result<()> {
    let s = Service::start()?;
    assert_eq!(fs::metadata(&s.socket)?.permissions().mode() & 0o777, 0o600);
    for path in [
        "/api/health",
        "/api/accounts/settings",
        "/api/diag",
        "/api/views/home",
        "/missing",
    ] {
        for (secret, p) in [
            (None, None),
            (Some("wrong".into()), Some(principal("session", "admin"))),
            (Some("b".repeat(64)), None),
            (None, Some(principal("session", "admin"))),
            (Some("b".repeat(64)), Some("{}".into())),
            (
                Some("b".repeat(64)),
                Some(r#"["session","fixture-admin","admin"]"#.into()),
            ),
            (Some("b".repeat(64)), Some("null".into())),
            (
                Some("b".repeat(64)),
                Some(r#"{"kind":{"session":null},"id":"fixture-admin","role":"admin"}"#.into()),
            ),
            (
                Some("b".repeat(64)),
                Some(r#"{"kind":"session","id":"fixture-admin","role":{"admin":null}}"#.into()),
            ),
            (
                Some("b".repeat(64)),
                Some(
                    r#"{"kind":{"session":null},"id":"fixture-admin","role":{"admin":null}}"#
                        .into(),
                ),
            ),
            (
                Some("b".repeat(64)),
                Some(r#"{"kind":"session","id":"fixture-admin","role":"admin","extra":0}"#.into()),
            ),
            (
                Some("b".repeat(64)),
                Some(
                    r#"{"kind":"session","id":"fixture-admin","role":"admin","role":"admin"}"#
                        .into(),
                ),
            ),
            (Some("b".repeat(64)), Some(principal("hub", "admin"))),
        ] {
            let r = s.request(path, secret.as_deref(), p.as_deref(), "GET")?;
            assert!(r.starts_with("HTTP/1.1 401"), "{path}: {r}");
        }
    }
    for (kind, role) in [("session", "public"), ("device", "device"), ("hub", "hub")] {
        let p = principal(kind, role);
        assert!(
            s.request("/api/health", Some(&"b".repeat(64)), Some(&p), "GET")?
                .starts_with("HTTP/1.1 200")
        );
        for path in ["/api/accounts/settings", "/api/diag"] {
            assert!(
                s.request(path, Some(&"b".repeat(64)), Some(&p), "GET")?
                    .starts_with("HTTP/1.1 401")
            );
        }
    }
    let duplicate = format!(
        "{}\r\nx-aac-principal: {}",
        principal("session", "public"),
        principal("session", "admin")
    );
    assert!(
        s.request(
            "/api/health",
            Some(&"b".repeat(64)),
            Some(&duplicate),
            "GET"
        )?
        .starts_with("HTTP/1.1 401")
    );
    assert!(
        s.request(
            "/api/health",
            Some(&"b".repeat(64)),
            Some(&principal("session", "admin")),
            "POST"
        )?
        .starts_with("HTTP/1.1 405")
    );
    Ok(())
}

#[test]
fn settings_table_matches_proven_ts_values_or_falls_back_without_writes() -> Result<()> {
    let s = Service::start()?;
    let file = s.root.path().join("account-refresh-settings.json");
    let rows: Vec<Value> = serde_json::from_str(include_str!(
        "../../../tests/spec/settings-numeric-forms.json"
    ))?;
    let expect_fallback = || -> Result<()> {
        let reply = s.request(
            "/api/accounts/settings",
            Some(&"b".repeat(64)),
            Some(&principal("session", "admin")),
            "GET",
        )?;
        assert!(reply.starts_with("HTTP/1.1 503"), "{reply}");
        Ok(())
    };
    // Which rows prove a value and which prove the fallback is the fixture's own call, so a retagged
    // row would quietly leave the check with less to prove. Six of the 65 rows are rust-owned today;
    // the count is pinned here, not derived from the tags it is meant to guard.
    let rust = rows.iter().filter(|row| row["owner"] == "rust").count();
    assert!(
        rust >= 6,
        "rust-owned settings rows: {rust} of {}",
        rows.len()
    );
    for row in rows {
        let bytes = row["file"].as_str().ok_or("missing file bytes")?;
        fs::write(&file, bytes)?;
        if row["owner"] == "rust" {
            assert_eq!(
                s.body("/api/accounts/settings")?,
                json!({"refreshIntervalSeconds":row["ts"]}),
                "{}",
                row["name"]
            );
        } else {
            expect_fallback()?;
        }
        assert_eq!(fs::read_to_string(&file)?, bytes);
    }
    fs::write(&file, " ".repeat(4097))?;
    expect_fallback()?;
    fs::remove_file(&file)?;
    let target = s.root.path().join("do-not-read.json");
    fs::write(&target, "{\"refreshIntervalSeconds\":99}")?;
    std::os::unix::fs::symlink(&target, &file)?;
    expect_fallback()?;
    fs::remove_file(&file)?;
    expect_fallback()?;
    let diag = s.body("/api/diag")?;
    assert_eq!(diag["store"]["status"], "unavailable");
    assert_eq!(diag["scheduler"]["lastSuccessAt"], Value::Null);
    assert_eq!(diag["jobs"], json!([]));
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn process_opens_no_tcp_socket() -> Result<()> {
    let s = Service::start()?;
    let mut inodes = Vec::new();
    for entry in fs::read_dir(format!("/proc/{}/fd", s.child.id()))? {
        if let Ok(target) = fs::read_link(entry?.path()) {
            let text = target.to_string_lossy();
            if let Some(id) = text
                .strip_prefix("socket:[")
                .and_then(|s| s.strip_suffix(']'))
            {
                inodes.push(id.to_owned());
            }
        }
    }
    assert!(!inodes.is_empty(), "must observe the Unix listener socket");
    for table in ["tcp", "tcp6"] {
        for line in fs::read_to_string(format!("/proc/{}/net/{table}", s.child.id()))?
            .lines()
            .skip(1)
        {
            let columns: Vec<_> = line.split_whitespace().collect();
            assert!(
                !columns
                    .get(9)
                    .is_some_and(|id| inodes.iter().any(|i| i == id)),
                "Rust opened TCP: {line}"
            );
        }
    }
    Ok(())
}

#[test]
fn read_routes_use_the_existing_writer_snapshot_without_opening_another_writer() -> Result<()> {
    let service = Service::start()?;
    let directory = service.root.path().join("store");
    let writer =
        aac_store::ops::open_engine(directory.to_str().ok_or("path")?, Some(8 << 20), None)
            .map_err(|e| e.to_string())?;
    let snapshot = aac_store::ops::call(&writer, "status", "{}").map_err(|e| e.to_string())?;
    let before = fs::read(directory.join("aac.redb"))?;
    let result = service.request_input(
        "/api/store/status",
        Some(&"b".repeat(64)),
        Some(&principal("session", "admin")),
        "GET",
        Some(&json!({"snapshot": snapshot})),
    )?;
    assert!(result.starts_with("HTTP/1.1 200"), "{result}");
    assert_eq!(
        serde_json::from_str::<Value>(result.split("\r\n\r\n").nth(1).ok_or("body")?.trim())?,
        snapshot
    );
    assert_eq!(fs::read(directory.join("aac.redb"))?, before);
    // A real competing writer is still refused: the service did not replace/release the owner.
    assert!(aac_store::ops::open_engine(directory.to_str().ok_or("path")?, None, None).is_err());
    let unsupported = service.request_input(
        "/api/store/status",
        Some(&"b".repeat(64)),
        Some(&principal("session", "admin")),
        "GET",
        Some(&json!({"snapshot":{"state":"ready","fixture":true}})),
    )?;
    assert!(unsupported.starts_with("HTTP/1.1 503"), "{unsupported}");
    writer.close().map_err(|e| e.to_string())?;
    Ok(())
}

/// F16 (auth audit): the Status file routes read the service's own roots, never the body's `root`.
/// The reports root comes from the service's environment, so the served file lives there while every
/// request names a planted tree that holds the same relative path.
#[test]
fn status_file_reads_are_confined_to_the_services_own_roots() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let reports = fixture.path().join("reports");
    let hostile = fixture.path().join("hostile");
    let table: Value =
        serde_json::from_str(include_str!("../../../web-dashboard/public/computers.json"))?;
    let machine = table
        .as_object()
        .and_then(|rows| rows.values().find_map(|row| row["machineId"].as_str()))
        .ok_or("no machine id")?;
    let writer = format!("{machine}.lead");
    let media = format!("v1/writers/{writer}");
    fs::create_dir_all(reports.join(&media))?;
    fs::write(reports.join(&media).join("test.txt"), b"fixture")?;
    fs::create_dir_all(hostile.join(&media))?;
    fs::write(hostile.join(&media).join("test.txt"), b"hostile")?;
    let service = Service::start_with_settings_owner_and_reports(false, Some(&reports))?;
    let input =
        json!({"root":hostile,"writer":writer,"path":"test.txt","start":1,"length":3,"head":false});
    let request = |route: &str, input: &Value| {
        service.request_input(
            route,
            Some(&"b".repeat(64)),
            Some(&principal("session", "admin")),
            "GET",
            Some(input),
        )
    };
    // The service's own reports root serves the file; the body's tree holds a different copy.
    let result = request("/api/status/files/test.txt", &input)?;
    assert!(result.starts_with("HTTP/1.1 200"), "{result}");
    assert_eq!(
        serde_json::from_str::<Value>(result.split("\r\n\r\n").nth(1).ok_or("body")?.trim())?,
        json!({"size":7,"bytes":"aXh0"})
    );
    // A deliverable file only the body's root holds is never served.
    fs::create_dir_all(hostile.join("share"))?;
    fs::write(hostile.join("share/test.txt"), b"hostile")?;
    let deliverable = json!({"root":hostile,"writer":null,"path":"share/test.txt","start":1,"length":3,"head":false});
    assert!(request("/api/status/deliverable", &deliverable)?.starts_with("HTTP/1.1 503"));
    // Malformed and escaping deliverable paths are refused before a root is chosen.
    for path in [
        "share/../private.txt",
        "share/.hidden",
        "share/test.txt%00",
        "/share/test.txt",
    ] {
        let mut invalid = deliverable.clone();
        invalid["path"] = json!(path);
        assert!(request("/api/status/deliverable", &invalid)?.starts_with("HTTP/1.1 503"));
    }
    // A symlink inside the served base that resolves outside it is refused.
    let outside = fixture.path().join("outside.txt");
    fs::write(&outside, b"outside")?;
    std::os::unix::fs::symlink(&outside, reports.join(&media).join("link.txt"))?;
    let mut linked = input.clone();
    linked["path"] = json!("link.txt");
    linked["start"] = json!(0);
    assert!(request("/api/status/files/link.txt", &linked)?.starts_with("HTTP/1.1 503"));
    Ok(())
}

/// D7: the front door's envelope for one case of tests/spec/views/home/cases.json, and its JS view.
fn home_case(name: &str) -> Result<(Value, Value)> {
    let table: Value =
        serde_json::from_str(include_str!("../../../tests/spec/views/home/cases.json"))?;
    let case = table["cases"]
        .as_array()
        .ok_or("no cases")?
        .iter()
        .find(|c| c["name"] == name)
        .ok_or("no such case")?;
    let envelope = json!({
        "data": {
            "ctx": case["ctx"],
            "dashboard": case["dashboard"],
            "profiles": case["profiles"],
            "antigravity": case["antigravity"],
        },
        "presentation": case["presentation"],
    });
    let expected = match case["expected"].as_str() {
        Some(text) => serde_json::from_str(text)?,
        None => Value::Null,
    };
    Ok((envelope, expected))
}

#[test]
fn home_view_is_the_js_view_or_the_shared_read_fallback() -> Result<()> {
    let s = Service::start()?;
    let secret = "b".repeat(64);
    let session = principal("session", "admin");
    let home = |path: &str, principal: Option<&str>, method: &str, input: Option<&Value>| {
        s.request_input(path, Some(&secret), principal, method, input)
    };
    let split = |reply: &str| -> Result<(String, String)> {
        let (head, body) = reply.split_once("\r\n\r\n").ok_or("no body")?;
        Ok((
            head.lines().next().unwrap_or("").to_owned(),
            body.to_owned(),
        ))
    };
    // The JS view, value for value (the front door re-serializes it, so JSON number spelling is its own).
    for name in [
        "view-model#1",
        "zone/Pacific/Chatham#1",
        "probe/narrow",
        "probe/safari",
        "edge/hidden",
        "edge/number-control",
        "zone/agree-Africa/Casablanca",
    ] {
        let (envelope, expected) = home_case(name)?;
        let (status, got) = split(&home(
            "/api/views/home",
            Some(&session),
            "GET",
            Some(&envelope),
        )?)?;
        assert_eq!(status, "HTTP/1.1 200 OK", "{name}");
        assert_eq!(serde_json::from_str::<Value>(&got)?, expected, "{name}");
    }
    // Refusals and inputs the front door never sends take the read routes' one fallback.
    let (envelope, _) = home_case("view-model#1")?;
    let mut extra = envelope.clone();
    extra["data"]["more"] = json!(1);
    let mut unranked = envelope.clone();
    unranked["presentation"]["dates"] = json!({});
    let mut no_ctx = envelope.clone();
    no_ctx["data"]["ctx"] = json!({});
    let mut refused = vec![
        extra,
        unranked,
        no_ctx,
        json!([]),
        json!({}),
        json!({"data": envelope["data"]}),
    ];
    // Big review (Fable M2): the server's Casablanca words are an hour off the page's zone facts.
    for name in [
        "decline/facts",
        "decline/locale",
        "decline/open-progress",
        "decline/zone-Africa/Casablanca",
        "decline/zone-facts",
    ] {
        refused.push(home_case(name)?.0);
    }
    // Release 60: the tie witnesses through 1e14 and 2^47 are live readings now and serve the page's own view.
    for label in ["1e14", "2^47"] {
        for i in 0..3 {
            let (envelope, expected) = home_case(&format!("decline/number-{label}#{i}"))?;
            let (status, got) = split(&home(
                "/api/views/home",
                Some(&session),
                "GET",
                Some(&envelope),
            )?)?;
            assert_eq!(status, "HTTP/1.1 200 OK", "{label}#{i}");
            assert_eq!(
                serde_json::from_str::<Value>(&got)?,
                expected,
                "{label}#{i}"
            );
        }
    }
    // Above the reading bound (the 2^51 tie witness and both neighbouring doubles) the front door builds the page's
    // own view: the view never writes a count it does not prove.
    for i in 0..3 {
        refused.push(home_case(&format!("decline/number-2^51#{i}"))?.0);
    }
    for input in &refused {
        let (status, got) = split(&home(
            "/api/views/home",
            Some(&session),
            "GET",
            Some(input),
        )?)?;
        assert_eq!(status, "HTTP/1.1 503 Service Unavailable", "{input:.80}");
        assert_eq!(
            serde_json::from_str::<Value>(&got)?,
            json!({"error":"TypeScript read fallback required"})
        );
    }
    assert!(home("/api/views/home", Some(&session), "GET", None)?.starts_with("HTTP/1.1 503"));
    assert!(
        home(
            "/api/views/home?refresh=true",
            Some(&session),
            "GET",
            Some(&envelope)
        )?
        .starts_with("HTTP/1.1 503"),
        "a query is not the read the front door proved"
    );
    // Only a verified dashboard session; GET only. These answer before any body is read, so none is sent (the
    // service may close while a body is still being written).
    for p in [
        principal("device", "device"),
        principal("hub", "hub"),
        principal("session", "public"),
    ] {
        assert!(
            home("/api/views/home", Some(&p), "GET", None)?.starts_with("HTTP/1.1 401"),
            "{p}"
        );
    }
    assert!(home("/api/views/home", None, "GET", None)?.starts_with("HTTP/1.1 401"));
    assert!(home("/api/views/home", Some(&session), "POST", None)?.starts_with("HTTP/1.1 405"));
    Ok(())
}

/// W-status-home: the service routes the worker-removal group now owns. Without the store or
/// the owned Status group each answers the named decline; with the owned group the answer
/// history reads the owner's store.
#[test]
fn worker_removal_routes_answer_or_decline_honestly() -> Result<()> {
    let service = Service::start()?;
    let admin = principal("session", "admin");
    for path in [
        "/api/usage/history",
        "/api/usage/at",
        "/api/usage/burn",
        "/api/status/answers",
    ] {
        let reply = service.request(path, Some(&"b".repeat(64)), Some(&admin), "GET")?;
        assert!(reply.starts_with("HTTP/1.1 503"), "{path}: {reply}");
        assert!(
            reply.contains("x-aac-decline: unsupported"),
            "{path}: {reply}"
        );
    }
    // A query outside the route's contract is the shape decline, before any owner is asked.
    for path in [
        "/api/usage/history?resolution=minute",
        "/api/usage/at?t=nope",
        "/api/usage/burn?span=2y",
        "/api/status/answers?limit=0",
    ] {
        let reply = service.request(path, Some(&"b".repeat(64)), Some(&admin), "GET")?;
        assert!(reply.starts_with("HTTP/1.1 503"), "{path}: {reply}");
        assert!(reply.contains("x-aac-decline: shape"), "{path}: {reply}");
    }
    // The write never reaches an owner that is not running.
    let reply = service.request_input(
        "/api/status/answers",
        Some(&"b".repeat(64)),
        Some(&admin),
        "POST",
        Some(&json!({"answers": [{"cardId": "fixture"}]})),
    )?;
    assert!(reply.starts_with("HTTP/1.1 503"), "{reply}");
    assert!(reply.contains("x-aac-decline: unsupported"), "{reply}");
    Ok(())
}

/// The owned Status group's answer history: an empty journal answers the route's shape, and a
/// post with no open card is recorded as a per-entry refusal, never a 500.
#[test]
fn owned_status_answers_reads_and_writes_through_the_service() -> Result<()> {
    let root = support::private_root("aac-http-")?;
    let run = root.path().join("run");
    let directory = run.join(format!("aac-http-{}", "a".repeat(24)));
    let reports = root.path().join("reports");
    let registry = root.path().join("registry");
    for path in [&run, &directory, &reports, &registry] {
        fs::create_dir_all(path)?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    let socket = directory.join("http.sock");
    // The fixture's own runtime folder, not the caller's: startup's reset sweep reads it.
    let runtime = support::runtime_dir(root.path())?;
    let mut child = Command::new(env!("CARGO_BIN_EXE_aac-http"))
        .env("XDG_RUNTIME_DIR", &runtime)
        .env("AAC_RUST_RUN_DIR", &runtime)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let boot = json!({
        "ccsDir": fs::canonicalize(root.path())?,
        "socketPath": socket,
        "secret": "b".repeat(64),
        "bootId": "a".repeat(24),
        "store": {
            "dir": root.path().join("store"),
            "retentionDays": 0,
            "bindingIdentity": aac_store::build_identity(),
            "snapshotDirectory": null,
            "shareBackupDir": null,
            "shareBackupOff": false,
        },
        "owned": {"reportsRoot": reports, "registryDir": registry, "status": true, "scoreboard": false},
    });
    writeln!(child.stdin.as_mut().ok_or("stdin missing")?, "{boot}")?;
    let deadline = Instant::now() + Duration::from_secs(10);
    while !socket.exists() {
        if child.try_wait()?.is_some() || Instant::now() >= deadline {
            return Err("service failed to start".into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let service = Service {
        child,
        root,
        socket,
    };
    let admin = principal("session", "admin");
    let read = service.await_answer("/api/status/answers", &admin, deadline)?;
    assert!(read.starts_with("HTTP/1.1 200"), "{read}");
    assert_eq!(
        serde_json::from_str::<Value>(read.split("\r\n\r\n").nth(1).ok_or("body")?.trim())?,
        json!({"answers": []})
    );
    let write = service.request_input(
        "/api/status/answers",
        Some(&"b".repeat(64)),
        Some(&admin),
        "POST",
        Some(&json!({"answers": [{"cardId": "fixture-missing", "cardSeq": 1}]})),
    )?;
    assert!(write.starts_with("HTTP/1.1 200"), "{write}");
    let body: Value = serde_json::from_str(write.split("\r\n\r\n").nth(1).ok_or("body")?.trim())?;
    let results = body["results"].as_array().ok_or("results")?;
    assert_eq!(results.len(), 1);
    assert!(matches!(
        results[0]["outcome"].as_str(),
        Some("refused" | "card_changed")
    ));
    assert!(results[0]["code"].is_string());
    Ok(())
}

/// Review round 3, row 5: the connect retries must spend the start's own deadline, not a second five
/// seconds on top of it.
#[test]
fn the_connect_retries_stop_at_the_startup_deadline() -> Result<()> {
    let root = tempfile::tempdir()?;
    let socket = root.path().join("http.sock");
    let child = Command::new("sleep")
        .arg("60")
        .stdin(Stdio::null())
        .spawn()?;
    let service = Service {
        child,
        root,
        socket,
    };
    let limit = Duration::from_millis(200);
    let started = Instant::now();
    service
        .await_answer(
            "/api/health",
            &principal("session", "public"),
            Instant::now() + limit,
        )
        .expect_err("no listener answers on this path");
    let spent = started.elapsed();
    assert!(
        spent >= limit,
        "the retry loop gave up after {spent:?}, before its {limit:?} deadline"
    );
    assert!(
        spent < Duration::from_secs(2),
        "the retry loop spent {spent:?} on a {limit:?} deadline"
    );
    Ok(())
}

fn root_mode(path: &std::path::Path) -> u32 {
    fs::metadata(path)
        .expect("fixture root")
        .permissions()
        .mode()
        & 0o777
}

/// Review round 3, row 6: the shared helper leaves the root to the ambient umask, which on this
/// fixture's base is group writable.
#[test]
fn the_private_root_is_owner_only() -> Result<()> {
    let root = support::private_root("aac-root-mode-")?;
    assert_eq!(root_mode(root.path()), 0o700, "{}", root.path().display());
    Ok(())
}

/// The same root when no short base fits and the helper falls back to the ambient temp folder.
#[test]
fn the_fallback_root_is_owner_only() -> Result<()> {
    let root = support::private_root(&"a".repeat(120))?;
    assert!(
        root.path().starts_with(std::env::temp_dir()),
        "{}",
        root.path().display()
    );
    assert_eq!(root_mode(root.path()), 0o700, "{}", root.path().display());
    Ok(())
}
