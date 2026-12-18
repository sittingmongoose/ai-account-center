#![cfg(test)]
use super::{AGENT_REPLY_CAP, HOUR, grok_input, grok_store, now};
use crate::analytics_writers::{Call, scan_answer::Held, scan_state::Checkpoint};
use base64::{Engine, engine::general_purpose::STANDARD_NO_PAD};
use serde_json::json;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufWriter, Read, Seek, Write};
use std::path::Path;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

#[global_allocator]
static ALLOCATOR: crate::allocator::Selected = crate::allocator::SELECTED;

const ROWS: usize = 90_000;
const MESSAGES: usize = 100_000;
const DENSE_ROWS: usize = 100_000;
const DENSE_MESSAGES: usize = aac_store::contract::MAX_MESSAGES;
const ATOMIC_RAW_BYTES: u64 = 64 << 20;
const STEADY_KIB: usize = 88 << 10;
const LIMIT_KIB: usize = 335 << 10;
const CHILD: &str = "AAC_GROK_PACKED_BUDGET_CHILD";
const CLOCK_TICKS_PER_SECOND: u64 = 100;
const MEASURED_SOLO_CPU_SECONDS: u64 = 124;
const SHARED_SMT_CORE_FACTOR: u64 = 2;
const CHILD_CPU_CAP_TICKS: u64 =
    MEASURED_SOLO_CPU_SECONDS * SHARED_SMT_CORE_FACTOR * CLOCK_TICKS_PER_SECOND;
const CHILD_IDLE_CAP: Duration = Duration::from_secs(180);
const CHILD_WALL_CAP: Duration = Duration::from_secs(1800);

fn stat_cpu_ticks(stat: &str) -> Option<u64> {
    let (_, fields) = stat.rsplit_once(')')?;
    let fields: Vec<&str> = fields.split_whitespace().collect();
    let user = fields.get(11)?.parse::<u64>().ok()?;
    let system = fields.get(12)?.parse::<u64>().ok()?;
    user.checked_add(system)
}

fn cpu_ticks(pid: u32) -> Option<u64> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat_cpu_ticks(&stat)
}

#[test]
fn cpu_ticks_read_the_user_and_system_fields_after_the_process_name() {
    assert_eq!(
        stat_cpu_ticks("123 (a) name) R 1 2 3 4 5 6 7 8 9 10 17 5 19"),
        Some(22)
    );
}

fn rss(field: &str) -> usize {
    let status = fs::read_to_string("/proc/self/status").expect("process status");
    status
        .lines()
        .find_map(|line| line.strip_prefix(field))
        .and_then(|line| line.split_whitespace().next())
        .and_then(|size| size.parse().ok())
        .expect("Linux RSS measurement")
}

fn write_fixture(home: &Path, at: i64, dense: bool) -> Vec<u8> {
    let path = home.join("reply.json");
    let file_key = "a".repeat(64);
    let model = if dense {
        "grok".to_owned()
    } else {
        format!("grok-{}", "model".repeat(30))
    };
    let mut reply = BufWriter::new(File::create(&path).expect("fixture reply"));
    let mut kind = json!({
        "state": "ok",
        "verifiedGrokOwnership": true,
        "fingerprints": {file_key.clone(): {"size": 10, "mtimeMs": at, "head": "head", "tail": "tail", "newestUsageMs": at - HOUR}},
    });
    if dense {
        kind["replacedFiles"] = json!(["b".repeat(64)]);
    }
    write!(
        reply,
        r#"{{"version":2,"reader":{{"name":"aac-usage-scan"}},"kinds":{{"grok":{kind}}},"rows":["#
    )
    .expect("write packed reply header");
    let hours: Vec<_> = (1..=if dense { 66 } else { 150 })
        .map(|index| {
            aac_num::ecma::to_iso_string(at.div_euclid(HOUR) * HOUR - index * HOUR)
                .expect("format hourly fixture timestamp")[..16]
                .replace('T', " ")
        })
        .collect();
    let row_tags = if dense {
        ""
    } else {
        r#", "n":1,"costBasis":"stamped""#
    };
    for index in 0..if dense { DENSE_ROWS } else { ROWS } {
        let comma = if index == 0 { "" } else { "," };
        let session = index / hours.len();
        let hour = &hours[index % hours.len()];
        write!(reply, r#"{comma}{{"k":"grok","f":"{file_key}","m":"{model}","h":"{hour}","s":"{session:016x}","i":1{row_tags}}}"#).expect("write hourly fixture row");
    }
    let time = at - HOUR;
    write!(reply, r#"],"srows":["#).expect("open fixture session rows");
    if dense {
        for index in 0..DENSE_ROWS {
            let comma = if index == 0 { "" } else { "," };
            let session = index / 25;
            let model = index % 25;
            write!(reply, r#"{comma}{{"k":"grok","f":"{file_key}","m":"grok-{model}","s":"{session:016x}","a":{time},"z":{time},"i":1}}"#).expect("write fixture session row");
        }
    }
    write!(reply, r#"],"messages":["#).expect("open fixture messages");
    let message_provider = if dense { "" } else { r#", "p":"grok""# };
    for index in 0..if dense { DENSE_MESSAGES } else { MESSAGES } {
        let comma = if index == 0 { "" } else { "," };
        let session = index % 600;
        write!(reply, r#"{comma}{{"k":"grok","f":"{file_key}","key":"{index:016x}","at":{time},"s":"{session:016x}","m":"{model}","i":1{message_provider}}}"#).expect("write fixture message");
    }
    write!(reply, "]}}").expect("close fixture reply");
    let mut raw_size = reply.stream_position().expect("count fixture reply bytes");
    assert!(
        (48 << 20..=ATOMIC_RAW_BYTES).contains(&raw_size),
        "raw fixture has {raw_size} bytes"
    );
    if dense {
        let mut padding = std::io::repeat(b' ').take(ATOMIC_RAW_BYTES - raw_size);
        raw_size += std::io::copy(&mut padding, &mut reply)
            .expect("pad the reply to the packed size limit");
        assert_eq!(raw_size, ATOMIC_RAW_BYTES);
    }
    drop(reply);
    let mut compressor =
        zstd::stream::write::Encoder::new(Vec::new(), 1).expect("open fixture zstd writer");
    compressor
        .set_pledged_src_size(Some(raw_size))
        .expect("declare the packed reply size");
    std::io::copy(
        &mut File::open(&path).expect("open the raw reply fixture"),
        &mut compressor,
    )
    .expect("stream the raw reply into zstd");
    let zipped = compressor.finish().expect("finish the packed frame");
    let packed = serde_json::to_vec(&json!({
        "version": 2, "reader": {"name": "aac-usage-scan"}, "truncated": true,
        "kinds": {"grok": {"state":"pending", "fingerprints": {}}},
        "rows": [], "srows": [], "grokAtomic": STANDARD_NO_PAD.encode(zipped),
    }))
    .expect("encode the packed reply wrapper");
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

fn dense_seed(at: i64) -> Vec<u8> {
    let hour = aac_num::ecma::to_iso_string(at.div_euclid(HOUR) * HOUR - HOUR)
        .expect("format the dense seed hour")[..16]
        .replace('T', " ");
    let key = "b".repeat(64);
    serde_json::to_vec(&json!({
        "version": 2,
        "reader": {"name": "aac-usage-scan"},
        "kinds": {"grok": {"state": "ok", "fingerprints": {key.clone(): {
            "size": 10, "mtimeMs": at, "head": "head", "tail": "tail", "newestUsageMs": at-HOUR
        }}}},
        "rows": [{"k":"grok","f":key,"h":hour,"m":"grok","i":100}]
    }))
    .expect("encode the dense seed reply")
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
                ledger: HashSet::new(),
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
                let dense = std::env::var_os("AAC_GROK_PACKED_DENSE").is_some();
                if dense {
                    assert_eq!(
                        grok_input(&ingest(&engine, home.path(), at - 60_000, dense_seed(at))),
                        100
                    );
                }
                (
                    at,
                    (if dense { DENSE_ROWS } else { ROWS }) as u64,
                    Some((if dense { DENSE_MESSAGES } else { MESSAGES }) as u64),
                    write_fixture(home.path(), at, dense),
                )
            }
            Some(path) => {
                let path = std::path::PathBuf::from(path);
                let read =
                    |name| fs::read_to_string(path.join(name)).expect("read real fixture metadata");
                let at: i64 = read("at-ms")
                    .trim()
                    .parse()
                    .expect("parse the real fixture clock");
                let expected: u64 = read("expected")
                    .trim()
                    .parse()
                    .expect("parse the expected fixture token count");
                let seed = fs::read(path.join("seed.json")).expect("read verified seed reply");
                assert_eq!(
                    grok_input(&ingest(&engine, home.path(), at - 60_000, seed)),
                    100
                );
                let bytes =
                    fs::read(path.join("packed.json")).expect("read the packed scanner reply");
                assert!(bytes.len() <= AGENT_REPLY_CAP);
                let outer: serde_json::Value = serde_json::from_slice(&bytes)
                    .expect("decode the packed scanner reply wrapper");
                assert!(
                    outer["grokAtomic"].is_string(),
                    "the production scanner used an atomic unit"
                );
                let compressed = STANDARD_NO_PAD
                    .decode(
                        outer["grokAtomic"]
                            .as_str()
                            .expect("encoded atomic Grok frame"),
                    )
                    .expect("decode the compressed frame");
                let raw = zstd::zstd_safe::get_frame_content_size(&compressed)
                    .expect("valid frame content size")
                    .expect("frame declares its uncompressed size");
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
        if let Some(ticks) = cpu_ticks(std::process::id()) {
            println!(
                "packed Grok child CPU: {:.1} seconds",
                ticks as f64 / (CLOCK_TICKS_PER_SECOND as f64)
            );
        }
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
    let test = test
        .split_once("::")
        .expect("test module includes the crate name")
        .1;
    guard.0 = Some(
        Command::new(std::env::current_exe().expect("test binary"))
            .args(["--exact", test, "--nocapture"])
            .env(CHILD, &evidence)
            .spawn()
            .expect("start isolated dashboard memory test"),
    );
    let started = Instant::now();
    let first_cpu = cpu_ticks(guard.0.as_ref().expect("fixture child").id()).unwrap_or(0);
    let mut last_cpu = first_cpu;
    let mut last_progress = Instant::now();
    loop {
        let child = guard
            .0
            .as_mut()
            .expect("guard keeps the running fixture child");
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
        if let Some(ticks) = cpu_ticks(child.id()) {
            if ticks > last_cpu {
                last_cpu = ticks;
                last_progress = Instant::now();
            }
            let used = ticks.saturating_sub(first_cpu);
            assert!(
                used < CHILD_CPU_CAP_TICKS,
                "isolated packed Grok ingest used {:.1} CPU seconds over the {} CPU-second cap",
                used as f64 / (CLOCK_TICKS_PER_SECOND as f64),
                CHILD_CPU_CAP_TICKS / CLOCK_TICKS_PER_SECOND
            );
        }
        assert!(
            last_progress.elapsed() < CHILD_IDLE_CAP,
            "isolated packed Grok ingest made no CPU progress for 180 seconds"
        );
        assert!(
            started.elapsed() < CHILD_WALL_CAP,
            "isolated packed Grok ingest did not finish in 1800 seconds"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}
