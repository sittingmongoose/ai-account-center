use super::{AGENT_REPLY_CAP, HOUR, grok_input, grok_store, now};
use crate::analytics_writers::{Call, scan_answer::Held, scan_state::Checkpoint};
use base64::{Engine, engine::general_purpose::STANDARD_NO_PAD};
use serde_json::json;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufWriter, Seek, Write};
use std::path::Path;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

#[global_allocator]
static ALLOCATOR: crate::allocator::Selected = crate::allocator::SELECTED;

const ROWS: usize = 90_000;
const MESSAGES: usize = 100_000;
const STEADY_KIB: usize = 88 << 10;
const LIMIT_KIB: usize = 335 << 10;
const CHILD: &str = "AAC_GROK_PACKED_BUDGET_CHILD";

fn rss(field: &str) -> usize {
    let status = fs::read_to_string("/proc/self/status").expect("process status");
    status
        .lines()
        .find_map(|line| line.strip_prefix(field))
        .and_then(|line| line.split_whitespace().next())
        .and_then(|size| size.parse().ok())
        .expect("Linux RSS measurement")
}

fn write_fixture(home: &Path, at: i64) -> Vec<u8> {
    let path = home.join("reply.json");
    let file_key = "a".repeat(64);
    let model = format!("grok-{}", "model".repeat(30));
    let mut reply = BufWriter::new(File::create(&path).expect("fixture reply"));
    let kind = json!({
        "state": "ok",
        "verifiedGrokOwnership": true,
        "fingerprints": {file_key.clone(): {"size": 10, "mtimeMs": at, "head": "head", "tail": "tail", "newestUsageMs": at - HOUR}},
    });
    write!(
        reply,
        r#"{{"version":2,"reader":{{"name":"aac-usage-scan"}},"kinds":{{"grok":{kind}}},"rows":["#
    )
    .unwrap();
    let hours: Vec<_> = (1..=150)
        .map(|index| {
            aac_num::ecma::to_iso_string(at.div_euclid(HOUR) * HOUR - index * HOUR).unwrap()[..16]
                .replace('T', " ")
        })
        .collect();
    for index in 0..ROWS {
        let comma = if index == 0 { "" } else { "," };
        let session = index / hours.len();
        let hour = &hours[index % hours.len()];
        write!(reply, r#"{comma}{{"k":"grok","f":"{file_key}","m":"{model}","h":"{hour}","s":"{session:016x}","i":1,"n":1,"costBasis":"stamped"}}"#).unwrap();
    }
    write!(reply, r#"],"srows":[],"messages":["#).unwrap();
    let time = at - HOUR;
    for index in 0..MESSAGES {
        let comma = if index == 0 { "" } else { "," };
        let session = index % 600;
        write!(reply, r#"{comma}{{"k":"grok","f":"{file_key}","key":"{index:016x}","at":{time},"s":"{session:016x}","m":"{model}","i":1,"p":"grok"}}"#).unwrap();
    }
    write!(reply, "]}}").unwrap();
    let raw_size = reply.stream_position().unwrap();
    assert!(
        (48 << 20..=64 << 20).contains(&raw_size),
        "raw fixture has {raw_size} bytes"
    );
    drop(reply);
    let mut compressor = zstd::stream::write::Encoder::new(Vec::new(), 1).unwrap();
    compressor.set_pledged_src_size(Some(raw_size)).unwrap();
    std::io::copy(&mut File::open(&path).unwrap(), &mut compressor).unwrap();
    let zipped = compressor.finish().unwrap();
    let packed = serde_json::to_vec(&json!({
        "version": 2, "reader": {"name": "aac-usage-scan"}, "truncated": true,
        "kinds": {"grok": {"state":"pending", "fingerprints": {}}},
        "rows": [], "srows": [], "grokAtomic": STANDARD_NO_PAD.encode(zipped),
    }))
    .unwrap();
    assert!(
        packed.len() <= AGENT_REPLY_CAP,
        "packed fixture is over the wire budget"
    );
    println!(
        "synthetic packed Grok reply: raw={raw_size} wire={}",
        packed.len()
    );
    packed
}

fn ingest(
    engine: &std::sync::Arc<aac_store::engine::Engine>,
    home: &Path,
    at: i64,
    bytes: Vec<u8>,
) -> serde_json::Value {
    super::super::land_calls(
        engine,
        home,
        "ubuntu",
        (at, at - 31 * 24 * HOUR),
        Checkpoint::load(engine, "ubuntu").expect("checkpoint"),
        vec![(
            vec!["grok".into()],
            Call::Answered {
                packed: HashSet::new(),
                answer: Ok(Held::plain(bytes)),
            },
        )],
        &HashSet::from(["grok".to_owned()]),
    )
    .1
}

fn packed_reply_check() {
    crate::allocator::tune();
    let home = tempfile::tempdir().expect("fixture home");
    let engine = grok_store(home.path());
    let (at, expected, expected_messages, bytes) =
        match std::env::var_os("AAC_GROK_PACKED_REAL_FIXTURE") {
            None => {
                let at = now() + HOUR;
                (
                    at,
                    ROWS as u64,
                    Some(MESSAGES as u64),
                    write_fixture(home.path(), at),
                )
            }
            Some(path) => {
                let path = std::path::PathBuf::from(path);
                let read = |name| fs::read_to_string(path.join(name)).unwrap();
                let at: i64 = read("at-ms").trim().parse().unwrap();
                let expected: u64 = read("expected").trim().parse().unwrap();
                let seed = fs::read(path.join("seed.json")).unwrap();
                assert_eq!(
                    grok_input(&ingest(&engine, home.path(), at - 60_000, seed)),
                    100
                );
                let bytes = fs::read(path.join("packed.json")).unwrap();
                assert!(bytes.len() <= AGENT_REPLY_CAP);
                let outer: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                assert!(
                    outer["grokAtomic"].is_string(),
                    "the production scanner used an atomic unit"
                );
                let compressed = STANDARD_NO_PAD
                    .decode(outer["grokAtomic"].as_str().unwrap())
                    .unwrap();
                let raw = zstd::zstd_safe::get_frame_content_size(&compressed)
                    .unwrap()
                    .unwrap();
                println!("real packed Grok reply: raw={raw} wire={}", bytes.len());
                let expected_messages = match fs::read_to_string(path.join("messages")) {
                    Ok(count) => Some(count.trim().parse().expect("fixture message count")),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                    Err(error) => panic!("read the fixture message count: {error}"),
                };
                (at, expected, expected_messages, bytes)
            }
        };
    crate::allocator::reclaim_after_pass();
    let mut ballast = vec![0u8; STEADY_KIB.saturating_sub(rss("VmRSS:")) * 1024];
    for page in ballast.chunks_mut(4096) {
        page[0] = 1;
    }
    std::hint::black_box(&ballast);
    let before = rss("VmRSS:");
    let activity = ingest(&engine, home.path(), at, bytes);
    crate::allocator::reclaim_after_pass();
    std::hint::black_box(&ballast);
    assert_eq!(
        grok_input(&activity),
        expected,
        "the whole atomic unit must land"
    );
    let peak = rss("VmHWM:") + STEADY_KIB.saturating_sub(before);
    println!("packed Grok process memory: before={before} KiB peak={peak} KiB");
    assert!(
        peak <= LIMIT_KIB,
        "packed Grok ingest exceeded {LIMIT_KIB} KiB: {peak} KiB"
    );
    if let Some(expected_messages) = expected_messages {
        let counts =
            aac_store::activity::counts(&engine).expect("stored packed Grok activity counts");
        assert_eq!(counts["messages"].as_u64(), Some(expected_messages));
    }
}

#[test]
fn packed_grok_ingest_fits_the_dashboard_peak_at_live_steady_memory() {
    if let Some(evidence) = std::env::var_os(CHILD) {
        packed_reply_check();
        fs::write(evidence, b"passed").expect("record completed packed Grok child");
        return;
    }
    struct FixtureChild(Option<Child>);
    impl Drop for FixtureChild {
        fn drop(&mut self) {
            if let Some(mut child) = self.0.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
    let mut guard = FixtureChild(None);
    let scratch = tempfile::tempdir().expect("guarded packed Grok child evidence");
    let evidence = scratch.path().join("passed");
    let test = format!(
        "{}::packed_grok_ingest_fits_the_dashboard_peak_at_live_steady_memory",
        module_path!()
    );
    let test = test.split_once("::").unwrap().1;
    guard.0 = Some(
        Command::new(std::env::current_exe().expect("test binary"))
            .args(["--exact", test, "--nocapture"])
            .env(CHILD, &evidence)
            .spawn()
            .expect("start isolated dashboard memory test"),
    );
    let started = Instant::now();
    loop {
        let child = guard.0.as_mut().unwrap();
        if let Some(status) = child.try_wait().expect("poll isolated dashboard test") {
            guard.0.take();
            assert!(
                status.success(),
                "isolated packed Grok ingest failed: {status}"
            );
            assert_eq!(
                fs::read(&evidence).expect("the isolated test actually ran"),
                b"passed"
            );
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(180),
            "isolated packed Grok ingest did not finish in 180 seconds"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}
