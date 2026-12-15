//! Exercise the development command over HTTP using synthetic fixtures and the packaged service worker.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

struct Server {
    child: Child,
    address: String,
}

impl Server {
    fn start(fixture: Option<&Path>) -> Self {
        Self::start_in(&root(), fixture)
    }

    fn start_in(workspace: &Path, fixture: Option<&Path>) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_aac-xtask"));
        command.args(["dev", "serve", "0"]);
        if let Some(fixture) = fixture {
            command.arg(fixture);
        }
        let mut server = Self {
            child: command
                .current_dir(workspace)
                .stdout(Stdio::piped())
                .spawn()
                .expect("spawn fixture server"),
            address: String::new(),
        };
        let mut line = String::new();
        BufReader::new(server.child.stdout.take().expect("server stdout"))
            .read_line(&mut line)
            .expect("read fixture server startup");
        let port = line
            .trim()
            .strip_prefix("fixture server on http://0.0.0.0:")
            .and_then(|rest| rest.strip_suffix("/app/status"))
            .expect("fixture server announces its bound port");
        server.address = format!("127.0.0.1:{port}");
        server
    }

    fn request(&self, method: &str, path: &str, headers: &str, body: &str) -> Reply {
        let mut stream = TcpStream::connect(&self.address).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("set timeout");
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nContent-Length: {}\r\n{headers}\r\n{body}",
            self.address,
            body.len()
        )
        .expect("write request");
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).expect("read response");
        let header_end = bytes
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .expect("response header");
        let headers = String::from_utf8(bytes[..header_end].to_vec()).expect("header text");
        let status = headers
            .split_whitespace()
            .nth(1)
            .expect("status code")
            .parse()
            .expect("numeric status");
        Reply {
            status,
            headers,
            body: bytes.split_off(header_end + 4),
        }
    }

    fn get(&self, path: &str) -> Reply {
        self.request("GET", path, "", "")
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Reply {
    status: u16,
    headers: String,
    body: Vec<u8>,
}

impl Reply {
    fn header(&self, key: &str) -> Option<&str> {
        self.headers
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case(key))
            .map(|(_, value)| value.trim())
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).expect("JSON response")
    }
}

fn analytics(server: &Server, query: &str) -> Reply {
    server.get(&format!("/api/accounts/analytics?{query}"))
}

#[test]
fn serves_packaged_computers_byte_for_byte() {
    let packaged = read_packaged("computers.json");
    let server = Server::start(None);
    let reply = server.get("/computers.json");
    assert_eq!(reply.status, 200);
    assert_eq!(reply.header("cache-control"), Some("no-cache"));
    assert_eq!(reply.body, packaged);
}

#[test]
fn serves_the_dev_frame_without_a_worker_when_the_package_is_incomplete() {
    let workspace = tempfile::tempdir().expect("fixture workspace");
    for (name, contents) in [
        ("Cargo.toml", "[workspace]\n"),
        ("config/tables/providers.json", "{}"),
        (
            "web-dashboard/leptos/fixtures/status-design-view.json",
            "{}",
        ),
        ("web-dashboard/leptos/index.html", "{{PKG}} {{CSS}}"),
        ("dist/ui/sw.js", "incomplete worker"),
        ("dist/ui/sw-runtime.js", "incomplete runtime"),
    ] {
        let path = workspace.path().join(name);
        std::fs::create_dir_all(path.parent().expect("fixture parent")).expect("fixture directory");
        std::fs::write(path, contents).expect("fixture file");
    }

    let server = Server::start_in(workspace.path(), None);
    let reply = server.get("/app/status");
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, b"/app/pkg /app/app.css");
    assert_eq!(server.get("/sw.js").status, 404);
    assert_eq!(server.get("/sw-runtime.js").status, 404);
}

#[test]
fn serves_empty_reset_inventory_and_empty_analytics_contracts() {
    let server = Server::start(None);
    let reply = server.get("/api/accounts/synthetic-account/reset-claims");
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.json(),
        json!({"status": "ok", "grants": [], "history": [], "pendingAttempt": null}),
    );

    let reply = analytics(&server, "platform=mac&range=7d&provider=all&account=all");
    assert_eq!(reply.status, 200);
    let view = reply.json();
    assert_eq!(view["schemaVersion"], 1);
    assert_eq!(view["accounts"], json!([]));
    assert_eq!(view["providers"], json!([]));
    assert_eq!(view["range"]["preset"], "7d");
    let date = |key| {
        chrono::DateTime::parse_from_rfc3339(view["range"][key].as_str().expect("range time"))
            .expect("ISO timestamp")
    };
    assert_eq!((date("to") - date("from")).num_days(), 7);
    assert_eq!(
        view["filters"],
        json!({"platform": "mac", "provider": "all", "account": "all"})
    );
    assert_eq!(view["summary"]["accountCount"], 0);
    assert_eq!(view["history"]["sampleCount"], 0);
    assert_eq!(
        view["activity"],
        json!({
            "status": "unavailable", "scope": "multi-host-cli", "timezone": "America/New_York",
            "accountAttribution": "unavailable", "costBasis": "estimated-api-equivalent",
            "fetchedAt": null, "message": "Fixture server: no local CLI activity.", "totals": null,
            "providers": [], "byDay": [], "byHour": [], "models": [], "byDayModel": [],
            "sessions": null, "anomalies": null, "sources": [],
        })
    );
}

#[test]
fn custom_ranges_use_whole_days_and_the_requested_zone() {
    let server = Server::start(None);
    for (query, first, last, zone, from, to) in [
        (
            "",
            "2026-11-01",
            "2026-11-01",
            "America/New_York",
            "2026-11-01T04:00:00.000Z",
            "2026-11-02T04:59:59.000Z",
        ),
        (
            "&tz=america/new_york",
            "2026-11-01",
            "2026-11-01",
            "America/New_York",
            "2026-11-01T04:00:00.000Z",
            "2026-11-02T04:59:59.000Z",
        ),
        (
            "&tz=US%2FEastern",
            "2026-11-01",
            "2026-11-01",
            "America/New_York",
            "2026-11-01T04:00:00.000Z",
            "2026-11-02T04:59:59.000Z",
        ),
        (
            "&tz=UTC",
            "2026-03-08",
            "2026-03-08",
            "UTC",
            "2026-03-08T00:00:00.000Z",
            "2026-03-08T23:59:59.000Z",
        ),
    ] {
        let reply = analytics(
            &server,
            &format!("range=custom&from={first}&to={last}{query}"),
        );
        assert_eq!(reply.status, 200, "{query}");
        let view = reply.json();
        assert_eq!(view["range"]["preset"], "custom");
        assert_eq!(view["range"]["days"], json!({"from": first, "to": last}));
        assert_eq!(view["range"]["from"], from);
        assert_eq!(view["range"]["to"], to);
        assert_eq!(view["range"]["tz"], zone);
        assert_eq!(view["range"]["dayBucketTz"], zone);
        assert_eq!(view["activity"]["timezone"], zone);
    }
}

#[test]
fn invalid_analytics_ranges_and_zones_return_the_product_errors() {
    let server = Server::start(None);
    for query in [
        "range=custom&from=bad&to=2026-11-01",
        "range=custom&from=2026-11-01",
        "range=custom&from=2026-11-03&to=2026-11-01",
        "range=custom&from=2026-10-01&to=2026-11-01",
        "range=custom&from=9999-12-31&to=9999-12-31",
        "range=7d&from=2026-11-01",
        "range=yesterday",
        "range=",
    ] {
        let reply = analytics(&server, query);
        assert_eq!(reply.status, 400, "{query}");
        assert_eq!(
            reply.json(),
            json!({
                "code": "invalid_range",
                "error": "Select whole days from the oldest stored day through today, with the start date on or before the end date.",
            }),
            "{query}"
        );
    }
    for query in [
        "range=7d&tz=not-a-zone",
        "range=7d&tz=",
        "range=7d&tz=Not/AZone",
    ] {
        let reply = analytics(&server, query);
        assert_eq!(reply.status, 400, "{query}");
        assert_eq!(
            reply.json(),
            json!({"code": "invalid_tz", "error": "Select a valid IANA time zone."}),
        );
    }
    assert_eq!(analytics(&server, "range=7d").status, 200);
}

#[test]
fn serves_shells_and_media_ranges() {
    let packaged = read_packaged("app/index.html");
    let server = Server::start(None);
    let template = std::fs::read_to_string(root().join("web-dashboard/leptos/index.html"))
        .expect("frame template")
        .replace("{{PKG}}", "/app/pkg")
        .replace("{{CSS}}", "/app/app.css");
    for path in [
        "/",
        "/app/home",
        "/app/accounts",
        "/app/analytics",
        "/app/status",
        "/app/scoreboard",
        "/__fixture/start-cover",
    ] {
        let reply = server.get(path);
        assert_eq!(reply.status, 200, "{path}");
        assert_eq!(
            reply.header("content-type"),
            Some("text/html; charset=utf-8")
        );
        let expected = if path == "/__fixture/start-cover" {
            template.as_bytes()
        } else {
            &packaged
        };
        assert!(reply.body == expected, "{path} did not serve its frame");
    }
    let cover = server.get("/__fixture/offline-cover");
    assert_eq!(cover.status, 200);
    assert_eq!(
        cover.body,
        std::fs::read(root().join("web-dashboard/leptos/fixtures/offline-cover.html"))
            .expect("offline cover captured from the old service worker"),
    );
    for path in [
        "/app/app.css",
        "/app/MartianMono.ttf",
        "/manifest.webmanifest",
    ] {
        assert_eq!(server.get(path).status, 200, "{path}");
    }
    let path = "/api/status/files/option-b.mp4";
    let full = server.get(path);
    assert_eq!(full.status, 200);
    assert_eq!(full.header("accept-ranges"), Some("bytes"));
    assert_eq!(full.header("content-type"), Some("video/mp4"));
    for (range, start, end) in [
        ("bytes=1-5", 1, 5),
        ("bytes=0-1,4-5", 0, 1),
        ("bytes=5-", 5, full.body.len() - 1),
        ("bytes=-5", full.body.len() - 5, full.body.len() - 1),
    ] {
        let partial = server.request("GET", path, &format!("Range: {range}\r\n"), "");
        assert_eq!(partial.status, 206, "{range}");
        assert_eq!(
            partial.header("content-range"),
            Some(format!("bytes {start}-{end}/{}", full.body.len()).as_str())
        );
        assert_eq!(partial.body, full.body[start..=end], "{range}");
    }
    assert_eq!(server.get("/app/nothing").status, 404);
}

#[test]
fn missing_routes_keep_the_plain_404_without_a_media_type() {
    let server = Server::start(None);
    for (method, path) in [
        ("GET", "/api/status/files/missing.mp4"),
        ("GET", "/api/logins/delivery/missing"),
        ("POST", "/api/accounts/synthetic-account/reset-claims"),
    ] {
        let reply = server.request(method, path, "", "");
        assert_eq!(reply.status, 404, "{method} {path}");
        assert_eq!(reply.header("content-type"), None, "{method} {path}");
        assert_eq!(reply.body, b"not found", "{method} {path}");
    }
}

fn read_packaged(name: &str) -> Vec<u8> {
    let path = root().join("dist/ui").join(name);
    std::fs::read(&path).unwrap_or_else(|err| {
        panic!(
            "Cannot read {}: {err}. Run `bun run build` before running the fixture server tests.",
            path.display()
        )
    })
}

#[test]
fn serves_the_packaged_service_worker_and_its_import_byte_for_byte() {
    let loader = read_packaged("sw.js");
    let script = std::str::from_utf8(&loader).expect("UTF-8 service worker loader");
    assert!(
        script.contains("importScripts('./sw-runtime.js');"),
        "The packaged service worker loader must import sw-runtime.js"
    );
    let manifest: Value = serde_json::from_slice(&read_packaged("ui-build-manifest.json"))
        .expect("packaged UI manifest");
    let server = Server::start(None);

    for path in ["/sw.js", "/sw-runtime.js"] {
        let reply = server.get(path);
        assert_eq!(reply.status, 200, "{path}");
        assert_eq!(
            reply.header("content-type"),
            Some("text/javascript"),
            "{path}"
        );
        let file = manifest["files"]
            .as_array()
            .expect("packaged files")
            .iter()
            .find(|entry| entry["path"] == path[1..])
            .expect("manifest names the worker file");
        assert_eq!(file["bytes"], reply.body.len(), "{path} manifest length");
        assert_eq!(
            file["sha256"],
            aac_core::sha256_hex(&reply.body),
            "{path} manifest SHA-256"
        );
        println!(
            "{path} returned HTTP {} with {} packaged bytes",
            reply.status,
            reply.body.len()
        );
    }
}

#[test]
fn serves_each_packed_landscape_recording_with_its_media_type_and_exact_hash() {
    let manifest: Value = serde_json::from_slice(&read_packaged("ui-build-manifest.json"))
        .expect("packaged UI manifest");
    let server = Server::start(None);
    let mut recordings = 0;
    for entry in manifest["files"].as_array().expect("packaged files") {
        let path = entry["path"].as_str().expect("asset path");
        if path.ends_with(".mp3") {
            let response = server.get(&format!("/{path}"));
            assert_eq!(response.status, 200, "{path}");
            assert_eq!(response.header("content-type"), Some("audio/mpeg"));
            assert_eq!(entry["bytes"], response.body.len(), "{path}");
            let digest = aac_core::sha256_hex(&response.body);
            assert_eq!(entry["sha256"], digest);
            assert!(path.starts_with(&format!("pkg/{}/", &digest[..12])));
            recordings += 1;
        }
    }
    assert_eq!(recordings, 17);
}

#[test]
fn installs_the_packaged_service_worker_from_real_fixture_responses() {
    read_packaged("ui-build-manifest.json");
    let server = Server::start(None);
    let output = Command::new("node")
        .arg(root().join("crates/aac-xtask/tests/oracles/dev-worker-install.mjs"))
        .arg(format!("http://{}", server.address))
        .arg(root().join("dist/ui/ui-build-manifest.json"))
        .output()
        .expect("run the packaged worker install check with Node");
    assert!(
        output.status.success(),
        "packaged worker install failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn rejects_a_worker_from_another_release_and_keeps_served_bytes_consistent() {
    let workspace = tempfile::tempdir().expect("fixture workspace");
    let source = root();
    let copy = |relative: &Path| {
        let destination = workspace.path().join(relative);
        std::fs::create_dir_all(destination.parent().expect("fixture parent"))
            .expect("fixture directory");
        std::fs::copy(source.join(relative), destination).expect("copy fixture input");
    };
    for input in include_str!("../src/ui-inputs.txt")
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .chain([
            "web-dashboard/leptos/fixtures",
            "web-dashboard/public",
            "dist/ui",
        ])
    {
        let path = source.join(input);
        if path.is_file() {
            copy(Path::new(input));
        } else {
            for name in aac_xtask::ui::list_files(&path).expect("fixture files") {
                copy(&Path::new(input).join(name));
            }
        }
    }

    let package = workspace.path().join("dist/ui");
    let runtime = package.join("sw-runtime.js");
    let compressed = package.join("sw-runtime.js.gz");
    let original = read_packaged("sw-runtime.js");
    let original_compressed = read_packaged("sw-runtime.js.gz");
    let release_66_gzip = include_bytes!("fixtures/sw-runtime-r66.js.gz");
    let mut release_66 = Vec::new();
    flate2::read::GzDecoder::new(&release_66_gzip[..])
        .read_to_end(&mut release_66)
        .expect("read the published release 66 runtime");
    assert_eq!(
        aac_core::sha256_hex(&release_66),
        "f19dce7dd6ca111a5255fbc23fdf38b2131ddce6a4af69955f637a16b83f0639"
    );
    assert_ne!(release_66, original);
    let server = Server::start_in(workspace.path(), None);
    assert_eq!(server.get("/sw-runtime.js").body, original);

    std::fs::write(&runtime, release_66).expect("swap in the release 66 worker");
    let mixed = Server::start_in(workspace.path(), None);
    assert_eq!(mixed.get("/sw.js").status, 404);
    assert_eq!(mixed.get("/sw-runtime.js").status, 404);
    assert_eq!(server.get("/sw-runtime.js").body, original);

    std::fs::write(&runtime, &original).expect("restore the matching runtime");
    std::fs::write(&compressed, release_66_gzip).expect("swap the compressed runtime alone");
    let mixed = Server::start_in(workspace.path(), None);
    assert_eq!(mixed.get("/sw.js").status, 404);
    assert_eq!(mixed.get("/sw-runtime.js").status, 404);

    std::fs::write(&compressed, original_compressed).expect("restore the matching gzip copy");
    let restored = Server::start_in(workspace.path(), None);
    assert_eq!(restored.get("/sw.js").status, 200);
    assert_eq!(restored.get("/sw-runtime.js").body, original);
}

#[test]
fn serves_reads_and_the_analytics_head_only_view() {
    let server = Server::start(None);
    for path in [
        "/api/auth/check",
        "/api/auth/setup",
        "/api/auth/session",
        "/api/auth/devices",
        "/api/auth/network",
        "/api/accounts/dashboard",
        "/api/accounts/settings",
        "/api/accounts/preferences",
        "/api/accounts/registry",
        "/api/claude/desktop-profiles",
        "/api/antigravity/profiles",
        "/api/app-updates/status",
        "/api/scoreboard",
    ] {
        let reply = server.get(path);
        assert_eq!(reply.status, 200, "{path}");
        assert!(reply.json().is_object(), "{path}");
    }

    for (path, expected) in [
        (
            "/api/accounts/logins",
            json!({"version": 1, "rows": [], "counts": {"total": 0, "needsYou": 0, "expiring": 0}, "notes": []}),
        ),
        (
            "/api/accounts/logins/delivery",
            json!({"version": 1, "checkedAt": null, "computers": [], "accounts": [], "kinds": [], "logins": []}),
        ),
    ] {
        let reply = server.get(path);
        assert_eq!(reply.status, 200, "{path}");
        let mut value = reply.json();
        let timestamp = value
            .as_object_mut()
            .expect("object")
            .remove("generatedAt")
            .expect("timestamp");
        chrono::DateTime::parse_from_rfc3339(timestamp.as_str().expect("timestamp text"))
            .expect("ISO timestamp");
        assert_eq!(value, expected);
    }

    let path = "/api/views/analytics";
    let full = server.get(path).json();
    let post = server.request(
        "POST",
        path,
        "content-type: application/json\r\n",
        r#"{"probe":[],"zone":{"from":0,"to":1,"offsets":[]},"page":{"range":"7d"}}"#,
    );
    assert_eq!(post.status, 200);
    assert_eq!(post.json()["view"], full["view"]);
    let head = server.request(
        "GET",
        path,
        "x-aac-analytics-context: {\"headOnly\":true}\r\n",
        "",
    );
    assert_eq!(head.status, 200);
    let head = head.json();
    assert_eq!(head["head"], full["view"]["usage"]["head"]);
    assert!(head.get("view").is_none());
    assert_eq!(head["facts"]["activity"]["status"], "ok");
}

#[test]
fn analytics_post_rejects_invalid_context_shapes() {
    let server = Server::start(None);
    let path = "/api/views/analytics";
    let headers = "content-type: application/json; charset=utf-8\r\n";
    for body in [
        r#"{"probe":[],"zone":[0,1,[]],"page":{"range":"7d"}}"#,
        r#"{"probe":[],"zone":{"from":0,"to":1,"offsets":[]},"page":{"range":"7d"},"dashboard":[]}"#,
        r#"{"probe":[],"zone":{"from":0,"to":1,"offsets":[]},"page":{"range":"7d"},"dashboard":{"accounts":{}}}"#,
        r#"{"page":{"range":"7d"}}"#,
        "{",
    ] {
        let reply = server.request("POST", path, headers, body);
        assert_eq!(reply.status, 400, "{body}");
        assert_eq!(reply.json()["code"], "analytics_context_invalid");
    }
    for dashboard in ["null", r#"{"accounts":[]}"#] {
        let body = format!(
            r#"{{"probe":[],"zone":{{"from":0,"to":1,"offsets":[]}},"page":{{"range":"7d"}},"dashboard":{dashboard}}}"#
        );
        let reply = server.request("POST", path, headers, &body);
        assert_eq!(reply.status, 200, "{body}");
        assert!(reply.json()["view"].is_object());
    }
    let reply = server.request("POST", path, "", "{}");
    assert_eq!(reply.status, 415);
    assert_eq!(reply.json()["code"], "analytics_context_content_type");
}

#[test]
fn status_answers_edit_only_the_in_memory_fixture_until_reset() {
    let scratch = tempfile::tempdir().expect("scratch");
    let fixture = scratch.path().join("fixture.json");
    let initial = json!({
        "fixture": "integration test",
        "cards": {
            "open": [{"id": "fixture-question", "seq": 17, "cardSha256": "fixture", "askedAgo": 600, "notes": []}],
            "answered": [],
            "batches": [{"cardIds": ["fixture-question"]}],
        },
        "simlock": {"leases": []},
    });
    std::fs::write(&fixture, initial.to_string()).expect("custom fixture");
    let server = Server::start(Some(&fixture));
    let status = || server.get("/api/status").json();
    let answer = |seq, choice: Value| {
        let body = json!({"answers": [{
            "cardId": "fixture-question", "cardSeq": seq, "cardSha256": "fixture", "kind": "answer",
            "choice": choice, "note": "fixture note", "via": "fixture",
        }]});
        let reply = server.request("POST", "/api/status/answers", "", &body.to_string());
        assert_eq!(reply.status, 200);
        reply.json()
    };
    let view = status();
    assert_eq!(view["fixture"], "integration test");
    assert_eq!(view["cards"]["open"][0]["ageSeconds"], 600);
    assert!(view["spendByStream"].is_object());
    assert_eq!(
        answer(18, json!(["choice"]))["results"][0]["code"],
        "card_changed"
    );
    let post_answers = |answers| {
        let body = json!({"answers": answers}).to_string();
        server.request("POST", "/api/status/answers", "", &body)
    };
    let reply = post_answers(json!([
        {"cardId": "missing", "cardSeq": 1, "cardSha256": "missing"},
        {"cardId": "fixture-question", "cardSeq": 17, "cardSha256": "fixture", "choice": []}
    ]));
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.json(),
        json!({"results": [
            {"cardId": "missing", "outcome": "card_changed", "code": "card_changed", "error": "The question changed."},
            {"cardId": "fixture-question", "outcome": "recorded", "code": "", "error": ""}
        ]})
    );
    let notes_before = status()["cards"]["open"][0]["notes"].clone();
    let reply = post_answers(json!([
        {"cardId": "fixture-question", "cardSeq": 17, "cardSha256": "fixture", "choice": []},
        {"cardId": "fixture-question", "cardSeq": 17, "cardSha256": "fixture"}
    ]));
    assert_eq!(reply.status, 400);
    assert_eq!(status()["cards"]["open"][0]["notes"], notes_before);
    assert_eq!(server.get("/__reset").status, 200);
    assert_eq!(answer(17, json!([]))["results"][0]["outcome"], "recorded");
    assert_eq!(
        status()["cards"]["open"][0]["notes"][0]["note"],
        "fixture note"
    );
    assert_eq!(
        answer(17, json!(["choice"]))["results"][0]["outcome"],
        "recorded"
    );
    let view = status();
    assert_eq!(view["cards"]["open"], json!([]));
    assert_eq!(view["cards"]["batches"][0]["cardIds"], json!([]));
    assert_eq!(
        view["cards"]["answered"][0]["answer"]["choice"],
        json!(["choice"])
    );
    assert_eq!(
        view["cards"]["answered"][0]["answer"]["delivery"]["detail"],
        "Fixture server: nothing was sent."
    );
    assert_eq!(server.get("/__reset").json(), json!({"ok": true}));
    assert_eq!(status()["cards"]["open"][0]["notes"], json!([]));
    assert_eq!(
        serde_json::from_slice::<Value>(&std::fs::read(fixture).expect("fixture")).expect("JSON"),
        initial
    );
}
