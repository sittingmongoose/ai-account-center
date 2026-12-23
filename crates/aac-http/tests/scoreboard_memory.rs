#![doc = "Scoreboard compose peak heap regression."]
#![cfg(unix)]
#[path = "support/private_root.rs"]
mod support;

use flate2::read::GzDecoder;
use serde_json::{Value, json};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    error::Error,
    fs,
    io::{BufRead, BufReader, Read, Write},
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::Path,
    sync::atomic::{AtomicIsize, Ordering},
    time::{Duration, Instant},
};

struct Counting;

static LIVE: AtomicIsize = AtomicIsize::new(0);
static PEAK: AtomicIsize = AtomicIsize::new(0);

fn record_delta(delta: isize) {
    let now = LIVE.fetch_add(delta, Ordering::Relaxed) + delta;
    PEAK.fetch_max(now, Ordering::Relaxed);
}

#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record_delta(layout.size() as isize);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        record_delta(-(layout.size() as isize));
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        record_delta(new_size as isize - layout.size() as isize);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

type TestResult<T> = Result<T, Box<dyn Error>>;

const SECRET: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const BOOT_ID: &str = "0123456789abcdef01234567";

struct HttpReply {
    status: u16,
    etag: Option<String>,
    content_encoding: Option<String>,
    raw_length: Option<usize>,
    body: Vec<u8>,
}

fn send_unix_request(
    socket: &Path,
    method: &str,
    path: &str,
    role: &str,
    extra_headers: &[(&str, &str)],
    body: Option<&str>,
) -> TestResult<HttpReply> {
    let mut stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    let id = if role == "service" {
        "front-door"
    } else {
        "scoreboard-mem-test"
    };
    let principal = json!({"kind": "session", "id": id, "role": role}).to_string();
    let payload = body.unwrap_or("");
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nx-aac-boot-secret: {SECRET}\r\nx-aac-principal: {principal}\r\n"
    );
    for (name, value) in extra_headers {
        req.push_str(&format!("{name}: {value}\r\n"));
    }
    if !payload.is_empty() {
        req.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            payload.len()
        ));
    }
    req.push_str("\r\n");
    req.push_str(payload);
    stream.write_all(req.as_bytes())?;
    stream.flush()?;

    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    reader.read_line(&mut status_line)?;
    let status = status_line
        .split_whitespace()
        .nth(1)
        .ok_or("missing HTTP status")?
        .parse::<u16>()?;
    let mut etag = None;
    let mut content_encoding = None;
    let mut raw_length = None;
    let mut chunked = false;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line)?;
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((name, value)) = trimmed.split_once(':') {
            let lower = name.trim().to_ascii_lowercase();
            let val = value.trim();
            match lower.as_str() {
                "etag" => etag = Some(val.to_string()),
                "content-encoding" => content_encoding = Some(val.to_string()),
                "x-aac-raw-length" => raw_length = val.parse::<usize>().ok(),
                "transfer-encoding" if val.to_ascii_lowercase().contains("chunked") => {
                    chunked = true;
                }
                _ => {}
            }
        }
    }
    let body = if chunked {
        let mut out = Vec::new();
        loop {
            let mut size_line = String::new();
            reader.read_line(&mut size_line)?;
            let size_hex = size_line.trim().split(';').next().unwrap_or("");
            let chunk_size = usize::from_str_radix(size_hex, 16)?;
            if chunk_size == 0 {
                break;
            }
            let mut chunk = vec![0u8; chunk_size];
            reader.read_exact(&mut chunk)?;
            out.extend_from_slice(&chunk);
            let mut crlf = [0u8; 2];
            reader.read_exact(&mut crlf)?;
        }
        out
    } else {
        let mut out = Vec::new();
        reader.read_to_end(&mut out)?;
        out
    };
    Ok(HttpReply {
        status,
        etag,
        content_encoding,
        raw_length,
        body,
    })
}

fn gunzip(bytes: &[u8]) -> TestResult<Vec<u8>> {
    let mut decoder = GzDecoder::new(bytes);
    let mut out = Vec::new();
    decoder.read_to_end(&mut out)?;
    Ok(out)
}

fn populate_scoreboard_fixture(reports: &Path) -> TestResult<usize> {
    fs::create_dir_all(reports.join("v1/catalog"))?;
    let runs_dir = reports.join("v1/writers/vm.bench/runs/2026-11-05");
    let rev_dir = reports.join("v1/writers/mac.reviews/runs/2026-11-05");
    fs::create_dir_all(&runs_dir)?;
    fs::create_dir_all(&rev_dir)?;

    let task_types = ["scout", "plan", "worknode-create", "build", "fix", "test"];
    let models = [
        ("anthropic/claude-opus-5-5", "anthropic", "claude-code"),
        ("anthropic/claude-sonnet-5-5", "anthropic", "claude-code"),
        ("anthropic/claude-haiku-5-5", "anthropic", "claude-code"),
        ("openai/gpt-6.1-sol", "openai", "codex"),
        ("openai/gpt-6.2-sol", "openai", "codex"),
        ("openai/gpt-6-astra", "openai", "codex"),
    ];

    let mut total_written = 0usize;
    let mut seq_num = 0usize;

    for (ti, task_type) in task_types.iter().enumerate() {
        for (mi, (model_id, provider, harness)) in models.iter().enumerate() {
            for (effort, count, benchmark) in [
                ("high", 4usize, None),
                ("xhigh", 6usize, None),
                ("max", 4usize, Some("swe-bench-lite")),
            ] {
                for r in 0..count {
                    seq_num += 1;
                    let id = format!("vm.bench--{task_type}-{mi}-{effort}-{r}");
                    let minute = (seq_num / 60) % 60;
                    let second = seq_num % 60;
                    let hour = 10 + (seq_num / 3600) % 10;
                    let ended = format!("2026-11-05T{hour:02}:{minute:02}:{second:02}Z");
                    let source = if benchmark.is_some() {
                        "benchmark"
                    } else {
                        "observed"
                    };
                    let doc = json!({
                        "schema": "agent-reports/run@1",
                        "id": id,
                        "writer": "vm.bench",
                        "seq": 1,
                        "writtenAt": ended,
                        "source": source,
                        "benchmark": benchmark,
                        "project": "example-alpha",
                        "stream": "CORE",
                        "task": {
                            "id": format!("task-{ti}-{mi}-{effort}-{r}"),
                            "type": task_type,
                            "title": format!("Synthetic {task_type} run {r} for {model_id} covering scoreboard composition memory"),
                            "size": {"tasks": 1, "items": 5, "files": 4, "words": 1200}
                        },
                        "model": {
                            "provider": provider,
                            "id": model_id,
                            "harness": harness,
                            "effort": effort
                        },
                        "startedAt": Value::Null,
                        "endedAt": ended,
                        "wallSeconds": 90 + (seq_num % 70) as u64,
                        "outcome": if r == 3 && effort == "high" { "failed" } else { "done" },
                        "scope": {"filesAssigned": 4, "filesRead": 4},
                        "cost": {
                            "credits": 1.25 + (r as f64) * 0.1,
                            "usd": 0.18 + (r as f64) * 0.02,
                            "quota": {"account": "acct-1", "window": "five_hour", "deltaPct": 1.5}
                        },
                        "flags": if r == 0 {
                            json!([{
                                "kind": "incomplete-read",
                                "detail": format!("Synthetic flag detail for {id} verifying flags serialization"),
                                "evidence": format!("evidence/{id}.md"),
                                "reportedBy": "mac.reviews"
                            }])
                        } else {
                            json!([])
                        },
                        "evidence": [
                            {"label": "diff", "path": format!("evidence/{id}-diff.patch")},
                            {"label": "log", "path": format!("evidence/{id}-test.log")}
                        ]
                    });
                    fs::write(runs_dir.join(format!("{id}.json")), doc.to_string())?;
                    total_written += 1;

                    if effort == "xhigh" && benchmark.is_none() {
                        let rev_id = format!("mac.reviews--rev-{ti}-{mi}-{r}");
                        let rev_ended = format!("2026-11-05T21:{minute:02}:{second:02}Z");
                        let rev_doc = json!({
                            "schema": "agent-reports/run@1",
                            "id": rev_id,
                            "writer": "mac.reviews",
                            "seq": 1,
                            "writtenAt": rev_ended,
                            "source": "observed",
                            "benchmark": Value::Null,
                            "project": "example-alpha",
                            "stream": "CORE",
                            "task": {
                                "id": format!("rev-task-{ti}-{mi}-{r}"),
                                "type": "review",
                                "title": format!("Blind review of {id}"),
                                "size": {"tasks": 1}
                            },
                            "model": {
                                "provider": "openai",
                                "id": "openai/gpt-6.1-sol",
                                "harness": "codex",
                                "effort": "max"
                            },
                            "startedAt": Value::Null,
                            "endedAt": rev_ended,
                            "wallSeconds": 45,
                            "outcome": "done",
                            "review": {
                                "of": id,
                                "verdict": if r == 5 { "fail" } else { "pass" },
                                "findings": {"high": 0, "medium": 0, "low": 0},
                                "overturned": r == 5,
                                "disputed": false
                            },
                            "evidence": [
                                {"label": "review", "path": format!("reviews/{rev_id}.md")}
                            ]
                        });
                        fs::write(rev_dir.join(format!("{rev_id}.json")), rev_doc.to_string())?;
                        total_written += 1;
                    }
                }
            }
        }
    }

    Ok(total_written)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cold_scoreboard_compose_stays_bounded_relative_to_output_size() -> TestResult<()> {
    let root = support::private_root("aac-sb-mem-")?;
    let ccs = fs::canonicalize(root.path())?;
    fs::set_permissions(&ccs, fs::Permissions::from_mode(0o700))?;
    let run_dir = ccs.join("run").join(format!("aac-http-{BOOT_ID}"));
    let store_dir = ccs.join("store");
    let reports = ccs.join("reports");
    let registry = ccs.join("registry");
    for dir in [&run_dir, &store_dir, &reports, &registry] {
        fs::create_dir_all(dir)?;
    }
    fs::set_permissions(ccs.join("run"), fs::Permissions::from_mode(0o700))?;
    fs::set_permissions(&run_dir, fs::Permissions::from_mode(0o700))?;

    let expected_runs = populate_scoreboard_fixture(&reports)?;
    let socket = run_dir.join("http.sock");
    let boot: aac_http::Boot = serde_json::from_value(json!({
        "ccsDir": ccs,
        "socketPath": socket,
        "secret": SECRET,
        "bootId": BOOT_ID,
        "store": {
            "bindingIdentity": aac_store::build_identity(),
            "dir": store_dir,
            "retentionDays": 31
        },
        "owned": {
            "reportsRoot": reports,
            "registryDir": registry,
            "status": false,
            "scoreboard": true
        }
    }))?;

    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        let _ = aac_http::serve(boot, async {
            let _ = stop_rx.await;
        })
        .await;
    });

    let deadline = Instant::now() + Duration::from_secs(30);
    while !socket.exists() {
        assert!(Instant::now() < deadline, "service socket did not appear");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    loop {
        assert!(Instant::now() < deadline, "store ingest did not finish");
        if reports.join("v1/catalog/models.json").exists()
            && let Ok(reply) = send_unix_request(
                &socket,
                "POST",
                "/internal/store/runsStatus",
                "service",
                &[],
                Some("{}"),
            )
            && reply.status == 200
            && let Ok(val) = serde_json::from_slice::<Value>(&reply.body)
            && val["runs"].as_u64().unwrap_or(0) >= expected_runs as u64
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    tokio::time::sleep(Duration::from_millis(200)).await;

    let now_ms = 1_793_920_000_000i64;
    let feed = json!({
        "now": now_ms,
        "clock": "2026-11-05 23:06",
        "day": "2026-11-05",
        "timeZone": "UTC",
        "from": Value::Null,
        "to": Value::Null,
        "source": "all",
        "taskType": Value::Null,
        "fromMs": Value::Null,
        "toMs": Value::Null
    })
    .to_string();

    let (cold_reply, peak_delta) = loop {
        assert!(Instant::now() < deadline, "scoreboard stayed unavailable");
        let start_live = LIVE.load(Ordering::SeqCst);
        PEAK.store(start_live, Ordering::SeqCst);
        let reply = send_unix_request(
            &socket,
            "GET",
            "/api/scoreboard",
            "admin",
            &[("x-aac-feed", &feed), ("x-aac-accept-gzip", "1")],
            None,
        )?;
        let delta = PEAK.load(Ordering::SeqCst) - start_live;
        if reply.status == 503 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        }
        break (reply, delta);
    };

    assert_eq!(cold_reply.status, 200);
    assert_eq!(cold_reply.content_encoding.as_deref(), Some("gzip"));
    let cold_etag = cold_reply.etag.clone().ok_or("missing etag")?;
    let raw_bytes = gunzip(&cold_reply.body)?;
    assert_eq!(cold_reply.raw_length, Some(raw_bytes.len()));
    assert!(
        raw_bytes.len() >= 512 * 1024,
        "fixture should produce a substantial scoreboard view, got {} bytes",
        raw_bytes.len()
    );

    let parsed: Value = serde_json::from_slice(&raw_bytes)?;
    assert_eq!(parsed["cached"], json!(true));
    assert_eq!(parsed["cacheAgeSeconds"], json!(0));
    assert_eq!(parsed["refreshing"], json!(false));
    assert!(parsed["byModel"].is_object());
    assert!(parsed["groups"].is_object());

    let plain_reply = send_unix_request(
        &socket,
        "GET",
        "/api/scoreboard",
        "admin",
        &[("x-aac-feed", &feed)],
        None,
    )?;
    assert_eq!(plain_reply.status, 200);
    assert_eq!(plain_reply.content_encoding, None);
    assert_eq!(plain_reply.etag.as_deref(), Some(cold_etag.as_str()));
    assert_eq!(plain_reply.body, raw_bytes);

    let not_mod = send_unix_request(
        &socket,
        "GET",
        "/api/scoreboard",
        "admin",
        &[
            ("x-aac-feed", &feed),
            ("x-aac-accept-gzip", "1"),
            ("if-none-match", &cold_etag),
        ],
        None,
    )?;
    assert_eq!(not_mod.status, 304);

    let warm_feed = json!({
        "now": now_ms + 5_000,
        "clock": "2026-11-05 23:06",
        "day": "2026-11-05",
        "timeZone": "UTC",
        "from": Value::Null,
        "to": Value::Null,
        "source": "all",
        "taskType": Value::Null,
        "fromMs": Value::Null,
        "toMs": Value::Null
    })
    .to_string();
    let warm_reply = send_unix_request(
        &socket,
        "GET",
        "/api/scoreboard",
        "admin",
        &[("x-aac-feed", &warm_feed), ("x-aac-accept-gzip", "1")],
        None,
    )?;
    assert_eq!(warm_reply.status, 200);
    assert_eq!(warm_reply.etag.as_deref(), Some(cold_etag.as_str()));
    let warm_parsed: Value = serde_json::from_slice(&gunzip(&warm_reply.body)?)?;
    assert_eq!(warm_parsed["cacheAgeSeconds"], json!(5));

    let _ = stop_tx.send(());
    let _ = server.await;

    let ratio = peak_delta as f64 / raw_bytes.len() as f64;
    println!(
        "scoreboard_memory: raw={} B ({:.2} MiB) peak_delta={} B ({:.2} MiB) ratio={:.2}x",
        raw_bytes.len(),
        raw_bytes.len() as f64 / (1024.0 * 1024.0),
        peak_delta,
        peak_delta as f64 / (1024.0 * 1024.0),
        ratio,
    );

    let max_allowed = (raw_bytes.len() as isize) * 5;
    assert!(
        peak_delta <= max_allowed,
        "cold scoreboard compose peaked at {:.2} MiB ({peak_delta} B) for {:.2} MiB ({} B) raw JSON ({ratio:.1}x, limit 5.0x)",
        peak_delta as f64 / (1024.0 * 1024.0),
        raw_bytes.len() as f64 / (1024.0 * 1024.0),
        raw_bytes.len(),
    );

    Ok(())
}
