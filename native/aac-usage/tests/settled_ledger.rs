use aac_usage::{collector, discover::Env, ledger, protocol};
use serde_json::{Map, Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, UNIX_EPOCH},
};

const SLOT_MS: i64 = 600_000;
const NOW: i64 = 1_795_212_000_000;
const OLD: i64 = NOW - 5 * 86_400_000;
const CUTOFF: i64 = NOW - 3 * 86_400_000;
const USED: i64 = 1_794_657_600_000;
const USED_TEXT: &str = "2026-11-14T12:00:00Z";
const ID: &str = "0123456789abcdef0123456789abcdef";
const FILES: usize = 300;
const FRAME: usize = 8 * 1024 * 1024 + 1024;

fn set_mtime(path: &Path, mtime_ms: i64) {
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_millis(mtime_ms as u64))
        .unwrap();
}

fn write_old(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
    set_mtime(path, OLD);
}

fn codex_usage(total: u64) -> String {
    json!({"timestamp":USED_TEXT,"type":"event_msg","payload":{
        "type":"token_count","info":{"total_token_usage":{"input_tokens":total,"output_tokens":1}}
    }})
    .to_string()
        + "\n"
}

fn codex_file(home: &Path, index: usize) -> PathBuf {
    let session = format!("{index:08x}-1111-4111-8111-000000000084");
    let path = home
        .join(".codex/sessions/2026/11/14")
        .join(format!("rollout-2026-11-14T12-00-00-{session}.jsonl"));
    let head = [
        json!({"type":"session_meta","payload":{"id":session,"model_provider":"openai"}}),
        json!({"type":"turn_context","payload":{"model":"gpt-6.1-sol"}}),
    ];
    let mut text: String = head.iter().map(|line| format!("{line}\n")).collect();
    text.push_str(&codex_usage(10));
    write_old(&path, &text);
    path
}

fn codex_grow(path: &Path) {
    let mut text = fs::read_to_string(path).unwrap();
    text.push_str(&codex_usage(30));
    fs::write(path, text).unwrap();
    set_mtime(path, OLD);
}

fn omp_usage() -> String {
    json!({"type":"message","timestamp":USED,"message":{"role":"assistant","model":"fixture-model",
        "provider":"fixture-provider","usage":{"input":10,"output":1,"cacheRead":0,"cacheWrite":0}}})
    .to_string()
        + "\n"
}

fn omp_file(home: &Path, index: usize) -> PathBuf {
    let path = home
        .join(".omp/agent/sessions")
        .join(format!("2026-11-14T12-00-00_{index:06}.jsonl"));
    write_old(&path, &omp_usage());
    path
}

fn omp_grow(path: &Path) {
    let mut text = fs::read_to_string(path).unwrap();
    text.push_str(&omp_usage());
    fs::write(path, text).unwrap();
    set_mtime(path, OLD);
}

struct Tool {
    kind: &'static str,
    write: fn(&Path, usize) -> PathBuf,
    grow: fn(&Path),
}

const CODEX: Tool = Tool {
    kind: "codex",
    write: codex_file,
    grow: codex_grow,
};
const OMP: Tool = Tool {
    kind: "omp",
    write: omp_file,
    grow: omp_grow,
};

fn input(answer: &Value) -> u64 {
    answer["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["i"].as_u64())
        .sum()
}

fn bucket_of(key: &str, print: &Value) -> usize {
    ledger::entry_bucket(key, print["pathKey"].as_str())
}

struct Central {
    kind: &'static str,
    prints: Map<String, Value>,
    ack: Option<Value>,
    slot: i64,
    ledger: bool,
}

impl Central {
    fn new(kind: &'static str, ledger: bool) -> Self {
        Central {
            kind,
            prints: Map::new(),
            ack: None,
            slot: NOW / SLOT_MS,
            ledger,
        }
    }

    fn split(&self) -> (Map<String, Value>, Map<String, Value>) {
        let mut settled = Map::new();
        let mut unsettled = Map::new();
        for (key, print) in &self.prints {
            if collector::settled_print(print, CUTOFF) {
                settled.insert(key.clone(), print.clone());
            } else {
                unsettled.insert(key.clone(), print.clone());
            }
        }
        (settled, unsettled)
    }

    fn digests(settled: &Map<String, Value>) -> (ledger::Digests, Vec<Map<String, Value>>) {
        let mut digests = ledger::Digests::default();
        let mut buckets = vec![Map::new(); ledger::BUCKETS];
        for (key, print) in settled {
            let mut text = print.clone();
            text.as_object_mut().unwrap().remove("settledCheckedSlot");
            let bucket = bucket_of(key, print);
            digests.add(bucket, ledger::print_hash(key, &text.to_string(), None));
            buckets[bucket].insert(key.clone(), print.clone());
        }
        (digests, buckets)
    }

    fn held(&self) -> Option<(ledger::Digests, ledger::Buckets)> {
        let ack = self.ack.as_ref()?;
        if ack["id"] != ID {
            return None;
        }
        Some((
            ledger::Digests::from_wire(ack["digests"].as_str()?)?,
            ledger::Buckets::from_wire(ack["held"].as_str()?)?,
        ))
    }

    fn request_value(&self) -> Value {
        let kind = self.kind;
        let (settled, unsettled) = self.split();
        let mut store = json!({"settledBefore": {kind: CUTOFF}, "settledSlot": self.slot});
        if !self.ledger {
            if !settled.is_empty() {
                store["settledPacked"] = json!({kind: protocol::pack_settled(&settled).unwrap()});
            }
        } else {
            let (digests, buckets) = Self::digests(&settled);
            let mut ask = json!({"id": ID, "digests": digests.to_wire()});
            match self.held() {
                None => {
                    if !settled.is_empty() {
                        store["settledPacked"] = json!({kind: protocol::pack_settled(&settled).unwrap()});
                    }
                }
                Some((acked, held)) => {
                    let mut sent = ledger::Buckets::default();
                    let mut packed = Map::new();
                    for (bucket, prints) in buckets.into_iter().enumerate() {
                        if held.contains(bucket) && acked.get(bucket) == digests.get(bucket) {
                            continue;
                        }
                        sent.insert(bucket);
                        packed.extend(prints);
                    }
                    ask["sent"] = json!(sent.to_wire());
                    if !packed.is_empty() {
                        ask["packed"] = json!(protocol::pack_settled(&packed).unwrap());
                    }
                }
            }
            store["settledLedger"] = json!({kind: ask});
        }
        json!({"kinds":[kind],"minDateMs":0,"fingerprints":{"_store": store, kind: unsettled},"cwd":false})
    }

    fn scan(&mut self, home: &Path) -> (Value, usize, usize) {
        let text = self.request_value().to_string();
        let request = protocol::parse_request(text.as_bytes()).unwrap();
        let bytes = protocol::scan_persistent_bounded_bytes(request, home, &Env::default(), FRAME);
        let answer: Value = serde_json::from_slice(&bytes).unwrap();
        self.apply(&answer);
        (answer, text.len(), bytes.len())
    }

    fn apply(&mut self, answer: &Value) {
        let reading = &answer["kinds"][self.kind];
        if reading["state"] == "pending" {
            return;
        }
        let complete = answer["truncated"] != true && reading["partial"] != true;
        let listed = reading["fingerprints"].as_object().unwrap();
        for (key, print) in listed {
            if print["settledConfirmed"] == true {
                if let Some(slot) = print.get("settledCheckedSlot")
                    && let Some(old) = self.prints.get_mut(key)
                {
                    old["settledCheckedSlot"] = slot.clone();
                }
            } else {
                self.prints.insert(key.clone(), print.clone());
            }
        }
        if reading["confirmedUnlisted"] == true {
            for key in reading["gone"].as_array().into_iter().flatten() {
                self.prints.remove(key.as_str().unwrap());
            }
        } else if complete {
            self.prints.retain(|key, _| listed.contains_key(key));
        }
        self.ack = reading.get("settledLedger").cloned();
    }

    fn key_of(&self, path: &Path) -> String {
        let lookup = aac_usage::util::filekey(self.kind, path);
        self.prints
            .iter()
            .find(|(_, print)| print["pathKey"] == lookup.as_str())
            .map(|(key, _)| key.clone())
            .unwrap()
    }

    fn bucket_of_path(&self, path: &Path) -> usize {
        let key = self.key_of(path);
        bucket_of(&key, &self.prints[&key])
    }
}

fn ledger_dir(home: &Path, kind: &str) -> PathBuf {
    home.join(".ccs/analytics-settled-ledger-v1").join(ID).join(kind)
}

fn settled_tool(tool: &Tool, count: usize) -> (tempfile::TempDir, Vec<PathBuf>, Central) {
    let home = tempfile::tempdir().unwrap();
    let files = (0..count).map(|index| (tool.write)(home.path(), index)).collect();
    let mut central = Central::new(tool.kind, true);
    let (first, _, _) = central.scan(home.path());
    assert_eq!(
        input(&first),
        count as u64 * 10,
        "{}: the first pass reads every file",
        tool.kind
    );
    (home, files, central)
}

fn held_everything(tool: &Tool, central: &mut Central, home: &Path) -> (Value, usize, usize) {
    let (answer, request, bytes) = central.scan(home);
    let reading = &answer["kinds"][tool.kind];
    assert_eq!(reading["confirmedUnlisted"], true, "{}: {reading}", tool.kind);
    assert!(reading.get("partial").is_none(), "{}: {reading}", tool.kind);
    assert_eq!(
        reading["settledLedger"]["held"],
        ledger::Buckets::all().to_wire(),
        "{}: every bucket is held",
        tool.kind
    );
    (answer, request, bytes)
}

#[test]
fn a_ledger_source_answers_by_exception_once_its_buckets_are_held() {
    for tool in [CODEX, OMP] {
        let (home, _, mut central) = settled_tool(&tool, FILES);
        let kind = tool.kind;
        central.ack = None;

        let (full, full_request, full_bytes) = central.scan(home.path());
        let reading = &full["kinds"][kind];
        assert!(reading.get("confirmedUnlisted").is_none(), "{kind}: {reading}");
        assert_eq!(
            reading["fingerprints"].as_object().unwrap().len(),
            FILES,
            "{kind}: an unacknowledged ledger answers in today's form"
        );
        assert!(reading["settledLedger"]["held"].is_string(), "{kind}: {reading}");

        let (sent, _, _) = held_everything(&tool, &mut central, home.path());
        assert_eq!(input(&sent), 0, "{kind}: settled files are not read again");
        assert!(
            sent["kinds"][kind]["fingerprints"].as_object().unwrap().is_empty(),
            "{kind}: {sent}"
        );
        assert!(sent["kinds"][kind].get("gone").is_none(), "{kind}: {sent}");

        let before = central.prints.clone();
        let (held, request, bytes) = held_everything(&tool, &mut central, home.path());
        assert_eq!(input(&held), 0, "{kind}");
        assert!(
            held["kinds"][kind]["fingerprints"].as_object().unwrap().is_empty(),
            "{kind}: {held}"
        );
        let asked = central.request_value();
        assert!(asked["fingerprints"]["_store"].get("settledPacked").is_none(), "{kind}");
        assert!(
            asked["fingerprints"]["_store"]["settledLedger"][kind]
                .get("packed")
                .is_none(),
            "{kind}"
        );
        assert_eq!(
            central.prints, before,
            "{kind}: the central keeps every print as it was"
        );
        println!("{kind} {FILES} files: request {full_request} -> {request} B, answer {full_bytes} -> {bytes} B");
        assert!(request < 8 * 1024, "{kind}: request {request} B");
        assert!(
            bytes * 10 < full_bytes,
            "{kind}: answer {bytes} B against {full_bytes} B in today's form"
        );
    }
}

#[test]
fn a_removed_settled_file_is_named_gone() {
    for tool in [CODEX, OMP] {
        let kind = tool.kind;
        let (home, files, mut central) = settled_tool(&tool, FILES);
        central.scan(home.path());
        held_everything(&tool, &mut central, home.path());
        let key = central.key_of(&files[7]);
        fs::remove_file(&files[7]).unwrap();
        let (answer, _, _) = held_everything(&tool, &mut central, home.path());
        assert_eq!(answer["kinds"][kind]["gone"], json!([key]), "{kind}");
        assert_eq!(central.prints.len(), FILES - 1, "{kind}");
        assert!(!central.prints.contains_key(&key), "{kind}");
    }
}

#[derive(Clone, Copy, Debug)]
enum Damage {
    Truncated,
    WrongDigest,
    DeletedLedger,
}

fn damage(home: &Path, kind: &str, bucket: usize, how: Damage) {
    let file = ledger_dir(home, kind).join(format!("{bucket:02x}"));
    match how {
        Damage::Truncated => {
            let bytes = fs::read(&file).unwrap();
            fs::write(&file, &bytes[..bytes.len() - 3]).unwrap();
        }
        Damage::WrongDigest => {
            let mut bytes = fs::read(&file).unwrap();
            bytes[8] ^= 0x55;
            fs::write(&file, bytes).unwrap();
        }
        Damage::DeletedLedger => fs::remove_dir_all(home.join(".ccs/analytics-settled-ledger-v1")).unwrap(),
    }
}

#[test]
fn a_damaged_ledger_bucket_defers_its_files_until_the_central_resends_it() {
    for tool in [CODEX, OMP] {
        for how in [Damage::Truncated, Damage::WrongDigest, Damage::DeletedLedger] {
            let kind = tool.kind;
            let (home, files, mut central) = settled_tool(&tool, FILES);
            central.scan(home.path());
            held_everything(&tool, &mut central, home.path());
            let bucket = central.bucket_of_path(&files[3]);
            let in_bucket: Vec<String> = central
                .prints
                .iter()
                .filter(|(key, print)| bucket_of(key, print) == bucket)
                .map(|(key, _)| key.clone())
                .collect();
            damage(home.path(), kind, bucket, how);
            let before = central.prints.clone();

            let (answer, _, _) = central.scan(home.path());
            let reading = &answer["kinds"][kind];
            assert_eq!(reading["partial"], true, "{kind} {how:?}: {reading}");
            assert!(reading.get("confirmedUnlisted").is_none(), "{kind} {how:?}");
            assert!(reading.get("gone").is_none(), "{kind} {how:?}");
            assert_eq!(input(&answer), 0, "{kind} {how:?}: deferred files are not read");
            let prints = reading["fingerprints"].as_object().unwrap();
            assert!(
                in_bucket.iter().all(|key| !prints.contains_key(key)),
                "{kind} {how:?}: {reading}"
            );
            let held = ledger::Buckets::from_wire(reading["settledLedger"]["held"].as_str().unwrap()).unwrap();
            assert!(!held.contains(bucket), "{kind} {how:?}");
            assert_eq!(central.prints, before, "{kind} {how:?}: nothing is dropped");

            let (resent, _, _) = held_everything(&tool, &mut central, home.path());
            assert_eq!(input(&resent), 0, "{kind} {how:?}");
            assert_eq!(central.prints, before, "{kind} {how:?}");
        }
    }
}

#[test]
fn a_walk_cut_short_does_not_advance_the_checked_slot() {
    for tool in [CODEX, OMP] {
        for cut in [false, true] {
            let kind = tool.kind;
            let (home, files, mut central) = settled_tool(&tool, FILES);
            central.scan(home.path());
            held_everything(&tool, &mut central, home.path());
            central.slot += 1;
            let changed = &files[11];
            let other = files
                .iter()
                .find(|path| central.bucket_of_path(path) != central.bucket_of_path(changed))
                .unwrap()
                .clone();
            if cut {
                damage(home.path(), kind, central.bucket_of_path(&other), Damage::Truncated);
                let (partial, _, _) = central.scan(home.path());
                assert_eq!(partial["kinds"][kind]["partial"], true, "{kind}");
            } else {
                held_everything(&tool, &mut central, home.path());
            }
            (tool.grow)(changed);
            let (same_slot, _, _) = held_everything(&tool, &mut central, home.path());
            if cut {
                assert!(
                    input(&same_slot) > 0,
                    "{kind}: the changed file is read again: {same_slot}"
                );
            } else {
                assert_eq!(
                    input(&same_slot),
                    0,
                    "{kind}: a complete walk checked every bucket this slot"
                );
                central.slot += 1;
                let (next_slot, _, _) = held_everything(&tool, &mut central, home.path());
                assert!(input(&next_slot) > 0, "{kind}: the next slot checks the file again");
            }
        }
    }
}

#[test]
fn a_central_without_the_ledger_gets_todays_answer() {
    for tool in [CODEX, OMP] {
        let kind = tool.kind;
        let home = tempfile::tempdir().unwrap();
        for index in 0..20 {
            (tool.write)(home.path(), index);
        }
        let mut central = Central::new(kind, false);
        central.scan(home.path());
        let (answer, _, _) = central.scan(home.path());
        let reading = &answer["kinds"][kind];
        assert!(reading.get("settledLedger").is_none(), "{kind}: {reading}");
        assert!(reading.get("confirmedUnlisted").is_none(), "{kind}");
        assert_eq!(reading["fingerprints"].as_object().unwrap().len(), 20, "{kind}");
        assert!(!home.path().join(".ccs/analytics-settled-ledger-v1").exists(), "{kind}");
    }
}

#[cfg(target_os = "linux")]
fn child_scan(home: &Path, request: &str) -> (Vec<u8>, u64, Duration) {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};
    let probe = tempfile::tempdir().unwrap();
    let metric = probe.path().join("maxrss");
    let started = std::time::Instant::now();
    let mut child = Command::new("/usr/bin/time")
        .args(["-f", "%M", "-o"])
        .arg(&metric)
        .arg("--")
        .arg(env!("CARGO_BIN_EXE_aac-usage-scan"))
        .arg("--max-output-bytes")
        .arg(FRAME.to_string())
        .env_clear()
        .env("HOME", home)
        .env("PATH", "")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let text = request.to_owned();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(text.as_bytes());
    });
    let mut stdout = Vec::new();
    child.stdout.take().unwrap().read_to_end(&mut stdout).unwrap();
    writer.join().unwrap();
    assert!(child.wait().unwrap().success());
    let kib = fs::read_to_string(&metric).unwrap().trim().parse().unwrap();
    (stdout, kib, started.elapsed())
}

fn folder_bytes(path: &Path) -> u64 {
    fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => folder_bytes(&entry.path()),
            _ => entry.metadata().map_or(0, |meta| meta.len()),
        })
        .sum()
}

#[cfg(target_os = "linux")]
#[test]
fn settled_omp_at_real_sizes_fits_the_caps_and_the_scanner_budget() {
    const REQUEST_BYTES: usize = 8 * 1024 * 1024;
    const BUDGET_KIB: u64 = 56 * 1024;
    for count in [10_600usize, 45_000] {
        let home = tempfile::tempdir().unwrap();
        for index in 0..count {
            omp_file(home.path(), index);
        }
        let mut central = Central::new("omp", true);
        let mut passes = 0;
        while central.ack.is_none()
            || central.request_value()["fingerprints"]["_store"]["settledLedger"]["omp"]
                .get("packed")
                .is_some()
            || central.prints.len() < count
        {
            central.scan(home.path());
            passes += 1;
            assert!(
                passes < 30,
                "{count}: {} prints after {passes} passes",
                central.prints.len()
            );
        }
        let mut today = Central::new("omp", false);
        today.prints = central.prints.clone();
        let today_request = today.request_value().to_string();
        let request = central.request_value().to_string();
        let (bytes, kib, took) = child_scan(home.path(), &request);
        let answer: Value = serde_json::from_slice(&bytes).unwrap();
        let reading = &answer["kinds"]["omp"];
        assert_eq!(reading["confirmedUnlisted"], true, "{count}: {reading}");
        assert_eq!(input(&answer), 0, "{count}");
        let today_run = (today_request.len() <= REQUEST_BYTES).then(|| child_scan(home.path(), &today_request));
        let ledger_bytes = folder_bytes(&home.path().join(".ccs/analytics-settled-ledger-v1"));
        println!(
            "{count} settled omp files, {passes} passes to fill: ledger request {} B, answer {} B, peak {} KiB, {:.2} s, ledger on disk {ledger_bytes} B; today request {} B{}",
            request.len(),
            bytes.len(),
            kib,
            took.as_secs_f64(),
            today_request.len(),
            match &today_run {
                Some((bytes, kib, took)) => format!(
                    ", answer {} B, peak {kib} KiB, {:.2} s",
                    bytes.len(),
                    took.as_secs_f64()
                ),
                None => " (over the request cap)".to_owned(),
            }
        );
        assert!(request.len() < 16 * 1024, "{count}: request {} B", request.len());
        assert!(bytes.len() < 16 * 1024, "{count}: answer {} B", bytes.len());
        assert!(kib <= BUDGET_KIB, "{count}: peak {kib} KiB");
        assert!(took < Duration::from_secs(90), "{count}: {took:?}");
    }
}
