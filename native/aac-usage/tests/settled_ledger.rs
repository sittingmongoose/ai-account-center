use aac_usage::{collector, discover::Env, ledger, protocol};
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeSet,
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
const REQUEST_BYTES: usize = 8 * 1024 * 1024;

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

fn central_hash(key: &str, print: &Value) -> u64 {
    let text = print.to_string();
    let fields: std::collections::HashMap<String, &serde_json::value::RawValue> = serde_json::from_str(&text).unwrap();
    let slot = fields.get("settledCheckedSlot").map(|raw| raw.get());
    ledger::print_hash(key, &text, slot)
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
    messages: bool,
    min_date_ms: i64,
}

impl Central {
    fn new(kind: &'static str, ledger: bool) -> Self {
        Central {
            kind,
            prints: Map::new(),
            ack: None,
            slot: NOW / SLOT_MS,
            ledger,
            messages: false,
            min_date_ms: 0,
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
            let bucket = bucket_of(key, print);
            digests.add(bucket, central_hash(key, print));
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
            let full = match self.held() {
                Some(_) => None,
                None if settled.is_empty() => Some(None),
                None => Some(Some(protocol::pack_settled(&settled).unwrap()))
                    .filter(|packed| packed.as_ref().is_some_and(|packed| packed.len() < REQUEST_BYTES)),
            };
            match full {
                Some(packed) => {
                    if let Some(packed) = packed {
                        store["settledPacked"] = json!({kind: packed});
                    }
                }
                None => {
                    let (acked, held) = self.held().unwrap_or_default();
                    let mut sent = ledger::Buckets::default();
                    let mut packed = Map::new();
                    let mut used = 0usize;
                    for (bucket, prints) in buckets.into_iter().enumerate() {
                        if held.contains(bucket) && acked.get(bucket) == digests.get(bucket) {
                            continue;
                        }
                        let size = Value::Object(prints.clone()).to_string().len();
                        if used > 0 && used + size > ledger::SENT_BUDGET_BYTES {
                            continue;
                        }
                        used += size;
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
        json!({"kinds":[kind],"minDateMs":self.min_date_ms,"fingerprints":{"_store": store, kind: unsettled},"cwd":false,"messages":self.messages})
    }

    fn scan(&mut self, home: &Path) -> (Value, usize, usize) {
        self.scan_capped(home, FRAME)
    }

    fn scan_capped(&mut self, home: &Path, cap: usize) -> (Value, usize, usize) {
        let text = self.request_value().to_string();
        let request = protocol::parse_request(text.as_bytes()).unwrap();
        let bytes = protocol::scan_persistent_bounded_bytes(request, home, &Env::default(), cap);
        assert!(bytes.len() <= cap, "{} > {cap}", bytes.len());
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
        let lookup = aac_usage::util::filekey(self.kind, &aac_usage::util::realpath(path));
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
    let settle = Duration::from_millis(60);
    std::thread::sleep(settle);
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
fn a_removed_settled_file_keeps_its_window_usage_in_a_tombstone() {
    let tool = CODEX;
    let kind = tool.kind;
    let (home, files, mut central) = settled_tool(&tool, FILES);
    central.scan(home.path());
    held_everything(&tool, &mut central, home.path());
    let key = central.key_of(&files[7]);
    fs::remove_file(&files[7]).unwrap();
    let (answer, _, _) = held_everything(&tool, &mut central, home.path());
    assert!(answer["kinds"][kind].get("gone").is_none(), "{answer}");
    assert_eq!(input(&answer), 10, "the tombstone carries the file's rows");
    assert_eq!(central.prints.len(), FILES);
    assert!(
        central.prints[&key]["head"]
            .as_str()
            .is_some_and(|head| head.starts_with("aac-gone-v1:")),
        "{}",
        central.prints[&key]
    );
}

#[test]
fn a_removed_settled_file_whose_records_live_in_other_files_is_named_gone() {
    let tool = OMP;
    let kind = tool.kind;
    let (home, files, mut central) = settled_tool(&tool, FILES);
    assert_eq!(
        fs::read(&files[7]).unwrap(),
        fs::read(&files[8]).unwrap(),
        "every fixture file holds the same turn"
    );
    central.scan(home.path());
    held_everything(&tool, &mut central, home.path());
    let key = central.key_of(&files[7]);
    fs::remove_file(&files[7]).unwrap();
    let (answer, _, _) = held_everything(&tool, &mut central, home.path());
    assert_eq!(answer["kinds"][kind]["gone"], json!([key]), "{answer}");
    assert_eq!(central.prints.len(), FILES - 1);
    assert!(!central.prints.contains_key(&key));
}

fn note_path(home: &Path, kind: &str, key: &str) -> Option<PathBuf> {
    let root = home.join(".ccs/analytics-records-v1");
    fs::read_dir(root)
        .unwrap()
        .flatten()
        .filter(|folder| folder.file_name().to_string_lossy().starts_with(&format!("{kind}.")))
        .flat_map(|folder| fs::read_dir(folder.path()).unwrap().flatten())
        .map(|entry| entry.path())
        .find(|path| path.file_stem().is_some_and(|stem| stem.to_string_lossy() == key))
}

#[test]
fn a_removed_file_whose_one_answer_was_lost_reads_complete_on_the_next_pass() {
    let tool = OMP;
    let kind = tool.kind;
    let (home, files, mut central) = settled_tool(&tool, FILES);
    central.scan(home.path());
    held_everything(&tool, &mut central, home.path());
    let key = central.key_of(&files[7]);
    assert!(note_path(home.path(), kind, &key).is_some());
    fs::remove_file(&files[7]).unwrap();
    let before = (central.prints.clone(), central.ack.clone());
    central.scan(home.path());
    (central.prints, central.ack) = before;
    let marks: Vec<bool> = (0..3)
        .map(|_| {
            let reading = central.scan(home.path()).0["kinds"][kind].clone();
            assert!(reading.get("goneWithoutNote").is_none(), "{reading}");
            reading["partial"] == true
        })
        .collect();
    assert_eq!(marks, [false; 3], "partial marks of the passes after the lost answer");
    assert!(!central.prints.contains_key(&key));
}

#[test]
fn a_moved_file_whose_one_answer_was_lost_reads_complete_on_the_next_pass() {
    let tool = OMP;
    let kind = tool.kind;
    let (home, files, mut central) = settled_tool(&tool, FILES);
    central.scan(home.path());
    held_everything(&tool, &mut central, home.path());
    let key = central.key_of(&files[7]);
    let moved = home.path().join(".omp/agent/sessions/moved/session.jsonl");
    fs::create_dir_all(moved.parent().unwrap()).unwrap();
    fs::rename(&files[7], &moved).unwrap();
    let before = (central.prints.clone(), central.ack.clone());
    central.scan(home.path());
    (central.prints, central.ack) = before;
    let marks: Vec<bool> = (0..3)
        .map(|_| central.scan(home.path()).0["kinds"][kind]["partial"] == true)
        .collect();
    assert_eq!(marks, [false; 3], "partial marks of the passes after the lost answer");
    assert!(!central.prints.contains_key(&key));
    assert_eq!(central.prints.len(), FILES, "the file counts at its new place");
}

#[test]
fn the_note_of_a_removed_file_goes_one_pass_after_the_dashboard_let_go() {
    let tool = OMP;
    let kind = tool.kind;
    let (home, files, mut central) = settled_tool(&tool, FILES);
    central.scan(home.path());
    held_everything(&tool, &mut central, home.path());
    let key = central.key_of(&files[7]);
    fs::remove_file(&files[7]).unwrap();
    central.scan(home.path());
    assert!(!central.prints.contains_key(&key), "the dashboard let go");
    assert!(
        note_path(home.path(), kind, &key).is_some(),
        "the note stays while the answer may still get lost"
    );
    central.scan(home.path());
    assert!(note_path(home.path(), kind, &key).is_none(), "the next pass removes it");
    assert!(note_path(home.path(), kind, &central.key_of(&files[8])).is_some());
}

#[test]
fn a_removed_file_without_a_note_is_named_until_the_dashboard_lets_go() {
    let tool = OMP;
    let kind = tool.kind;
    let (home, files, mut central) = settled_tool(&tool, FILES);
    central.scan(home.path());
    held_everything(&tool, &mut central, home.path());
    let key = central.key_of(&files[7]);
    fs::remove_file(note_path(home.path(), kind, &key).unwrap()).unwrap();
    fs::remove_file(&files[7]).unwrap();
    for scan in 0..2 {
        let reading = central.scan(home.path()).0["kinds"][kind].clone();
        assert_eq!(reading["partial"], true, "scan {scan}: {reading}");
        assert_eq!(reading["goneWithoutNote"], json!([key]), "scan {scan}: {reading}");
    }
    central.prints.remove(&key);
    let reading = central.scan(home.path()).0["kinds"][kind].clone();
    assert!(reading.get("partial").is_none(), "{reading}");
    assert!(reading.get("goneWithoutNote").is_none(), "{reading}");
}

#[test]
fn a_removed_file_whose_note_cannot_be_read_is_not_named_as_having_none() {
    let tool = OMP;
    let kind = tool.kind;
    let (home, files, mut central) = settled_tool(&tool, FILES);
    central.scan(home.path());
    held_everything(&tool, &mut central, home.path());
    let key = central.key_of(&files[7]);
    fs::write(note_path(home.path(), kind, &key).unwrap(), b"damaged").unwrap();
    fs::remove_file(&files[7]).unwrap();
    let reading = central.scan(home.path()).0["kinds"][kind].clone();
    assert_eq!(reading["partial"], true, "{reading}");
    assert!(reading.get("goneWithoutNote").is_none(), "{reading}");
}

fn session(home: &Path, folder: &str) -> PathBuf {
    home.join(".omp/agent/sessions").join(folder).join("session.jsonl")
}

fn turn(at: i64, input: u64) -> String {
    json!({"type":"message","timestamp":at,"message":{"role":"assistant","model":"fixture-model",
        "provider":"fixture-provider","usage":{"input":input,"output":1,"cacheRead":0,"cacheWrite":0}}})
    .to_string()
        + "\n"
}

#[cfg(unix)]
struct Unreadable(PathBuf);

#[cfg(unix)]
impl Unreadable {
    fn new(path: &Path) -> Self {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
        Self(path.to_owned())
    }
}

#[cfg(unix)]
impl Drop for Unreadable {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[cfg(windows)]
struct Unreadable {
    _exclusive: fs::File,
}

#[cfg(windows)]
impl Unreadable {
    fn new(path: &Path) -> Self {
        use std::os::windows::fs::OpenOptionsExt;
        let _exclusive = fs::OpenOptions::new().read(true).share_mode(0).open(path).unwrap();
        Self { _exclusive }
    }
}

struct OwnTurn {
    home: tempfile::TempDir,
    file: PathBuf,
    key: String,
    text: String,
    central: Central,
}

impl OwnTurn {
    fn settled() -> Self {
        let home = tempfile::tempdir().unwrap();
        for index in 0..FILES {
            omp_file(home.path(), index);
        }
        let file = session(home.path(), "own");
        let text = turn(USED - 60_000, 1_000);
        write_old(&file, &text);
        let mut central = Central::new("omp", true);
        assert_eq!(input(&central.scan(home.path()).0), FILES as u64 * 10 + 1_000);
        central.scan(home.path());
        held_everything(&OMP, &mut central, home.path());
        let key = central.key_of(&file);
        Self {
            home,
            file,
            key,
            text,
            central,
        }
    }

    fn write(&self, folder: &str, text: &str) -> PathBuf {
        let path = session(self.home.path(), folder);
        write_old(&path, text);
        path
    }

    fn scan(&mut self, lost: bool) -> Value {
        let before = (self.central.prints.clone(), self.central.ack.clone());
        let answer = self.central.scan(self.home.path()).0;
        if lost {
            (self.central.prints, self.central.ack) = before;
        }
        answer
    }

    fn passes(&mut self, count: usize) -> Vec<(bool, u64)> {
        (0..count)
            .map(|_| {
                let answer = self.scan(false);
                (answer["kinds"]["omp"]["partial"] == true, input(&answer))
            })
            .collect()
    }
}

fn messages_come_back_in_another_file(lost: bool) {
    let mut own = OwnTurn::settled();
    fs::remove_file(&own.file).unwrap();
    own.scan(lost);
    own.write("back", &own.text);
    assert_eq!(own.passes(3), [(false, 1_000), (false, 0), (false, 0)]);
    assert!(!own.central.prints.contains_key(&own.key));
    own.write("later", &turn(USED - 30_000, 5_000));
    assert_eq!(own.passes(2), [(false, 5_000), (false, 0)]);
}

#[test]
fn messages_back_in_another_file_after_a_delivered_answer_let_new_usage_in() {
    messages_come_back_in_another_file(false);
}

#[test]
fn messages_back_in_another_file_after_a_lost_answer_let_new_usage_in() {
    messages_come_back_in_another_file(true);
}

#[test]
fn messages_back_in_another_file_wait_for_a_whole_walk_after_a_lost_answer() {
    let mut own = OwnTurn::settled();
    fs::remove_file(&own.file).unwrap();
    own.scan(true);
    own.write("back", &own.text);
    let blocked = own.write("blocked", &turn(USED - 10_000, 7));
    let block = Unreadable::new(&blocked);
    assert_eq!(own.passes(2), [(true, 0), (true, 0)]);
    assert!(own.central.prints.contains_key(&own.key));
    drop(block);
    assert_eq!(own.passes(2), [(false, 1_007), (false, 0)]);
    assert!(!own.central.prints.contains_key(&own.key));
}

fn claude_session(home: &Path, name: &str, text: &str) -> PathBuf {
    let path = home.join(".claude/projects/fixture").join(format!("{name}.jsonl"));
    write_old(&path, text);
    path
}

fn claude_turn(id: &str, input: u64) -> String {
    json!({"type":"assistant","timestamp":USED_TEXT,"sessionId":"fixture","cwd":"/work","message":{"id":id,
        "role":"assistant","model":"claude-sonnet-5","usage":{"input_tokens":input,"output_tokens":1,
        "cache_read_input_tokens":0,"cache_creation_input_tokens":0}}})
    .to_string()
        + "\n"
}

fn claude_messages_come_back_in_a_rewritten_file(blocked: bool) -> Value {
    let home = tempfile::tempdir().unwrap();
    let moved = claude_turn("moved", 1_000);
    let own = claude_session(home.path(), "own", &moved);
    let other = claude_session(home.path(), "other", &claude_turn("first", 7));
    set_mtime(&other, NOW - 86_400_000);
    let mut central = Central::new("claude", true);
    for _ in 0..3 {
        central.scan(home.path());
    }
    fs::remove_file(&own).unwrap();
    let before = (central.prints.clone(), central.ack.clone());
    central.scan(home.path());
    (central.prints, central.ack) = before;
    fs::write(&other, claude_turn("second", 70_000) + &moved).unwrap();
    set_mtime(&other, NOW - 3_600_000);
    let peer = claude_session(home.path(), "peer", &claude_turn("third", 3));
    let block = blocked.then(|| Unreadable::new(&peer));
    let answer = central.scan(home.path()).0;
    drop(block);
    answer
}

#[test]
fn a_claude_answer_held_back_for_an_absent_file_names_no_replaced_file() {
    let held_back = claude_messages_come_back_in_a_rewritten_file(true);
    let reading = &held_back["kinds"]["claude"];
    assert_eq!(reading["partial"], true, "{held_back}");
    assert_eq!(input(&held_back), 0, "{held_back}");
    assert!(reading.get("replacedFiles").is_none(), "{held_back}");
}

#[test]
fn a_claude_answer_after_a_whole_walk_names_every_file_it_sends() {
    let whole = claude_messages_come_back_in_a_rewritten_file(false);
    let reading = &whole["kinds"]["claude"];
    assert!(reading.get("partial").is_none(), "{whole}");
    assert_eq!(input(&whole), 71_003, "{whole}");
    let named: BTreeSet<String> = serde_json::from_value(reading["replacedFiles"].clone()).unwrap();
    let sent: BTreeSet<String> = whole["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["f"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(sent.len(), 2, "{whole}");
    assert_eq!(named, sent, "{whole}");
}

#[cfg(unix)]
#[test]
fn a_file_with_kept_records_in_an_unreadable_folder_still_holds_the_tool_back() {
    let mut own = OwnTurn::settled();
    let folder = own.file.parent().unwrap().to_owned();
    let aside = own.home.path().join("aside");
    fs::rename(&folder, &aside).unwrap();
    own.scan(true);
    fs::rename(&aside, &folder).unwrap();
    assert_eq!(own.passes(1), [(false, 0)]);
    own.write("back", &own.text);
    let block = Unreadable::new(&folder);
    assert_eq!(own.passes(2), [(true, 0), (true, 0)]);
    drop(block);
    assert_eq!(own.passes(2), [(false, 2_000), (false, 0)]);
    assert!(own.central.prints.contains_key(&own.key));
}

fn a_tombstone_is_covered_in_a_partial_pass(lost: bool) -> (OwnTurn, PathBuf) {
    let mut own = OwnTurn::settled();
    fs::remove_file(&own.file).unwrap();
    own.scan(false);
    assert!(
        own.central.prints[&own.key]["head"]
            .as_str()
            .unwrap()
            .starts_with("aac-gone-v1:")
    );
    let back = own.write("back", &own.text);
    let blocked = own.write("blocked", &turn(USED - 10_000, 7));
    let block = Unreadable::new(&blocked);
    let during = own.scan(lost);
    assert_eq!(during["kinds"]["omp"]["partial"], true, "{during}");
    assert_eq!(input(&during), 1_000, "{during}");
    drop(block);
    fs::remove_file(&blocked).unwrap();
    (own, back)
}

#[test]
fn a_tombstone_covered_in_a_partial_pass_goes_after_a_delivered_answer() {
    let (mut own, _) = a_tombstone_is_covered_in_a_partial_pass(false);
    assert_eq!(own.passes(3), [(false, 0); 3]);
    assert!(!own.central.prints.contains_key(&own.key));
    assert!(note_path(own.home.path(), "omp", &own.key).is_none());
}

#[test]
fn a_tombstone_covered_in_a_partial_pass_goes_after_a_lost_answer() {
    let (mut own, _) = a_tombstone_is_covered_in_a_partial_pass(true);
    assert!(
        note_path(own.home.path(), "omp", &own.key).is_some(),
        "the note stays while the answer may still get lost"
    );
    assert_eq!(own.passes(3), [(false, 1_000), (false, 0), (false, 0)]);
    assert!(!own.central.prints.contains_key(&own.key));
    assert!(note_path(own.home.path(), "omp", &own.key).is_none());
}

#[test]
fn a_covered_tombstone_does_not_swallow_its_messages_when_their_new_file_goes_too() {
    let (mut own, back) = a_tombstone_is_covered_in_a_partial_pass(false);
    let key = own.central.key_of(&back);
    fs::remove_file(&back).unwrap();
    assert_eq!(own.passes(2), [(false, 1_000), (false, 0)]);
    assert!(own.central.prints.contains_key(&key));
    assert!(!own.central.prints.contains_key(&own.key));
}

#[test]
fn a_file_or_tombstone_without_a_note_is_named_only_after_a_whole_walk() {
    for (buried, list) in [(false, "goneWithoutNote"), (true, "tombstonesWithoutNote")] {
        let mut own = OwnTurn::settled();
        if buried {
            fs::remove_file(&own.file).unwrap();
            own.scan(false);
        }
        fs::remove_file(note_path(own.home.path(), "omp", &own.key).unwrap()).unwrap();
        if !buried {
            fs::remove_file(&own.file).unwrap();
        }
        let blocked = own.write("blocked", &turn(USED - 10_000, 7));
        let block = Unreadable::new(&blocked);
        let during = own.scan(false)["kinds"]["omp"].clone();
        assert_eq!(during["partial"], true, "{during}");
        for either in ["goneWithoutNote", "tombstonesWithoutNote"] {
            assert!(during.get(either).is_none(), "{either}: {during}");
        }
        drop(block);
        fs::remove_file(&blocked).unwrap();
        let after = own.scan(false)["kinds"]["omp"].clone();
        assert_eq!(after[list], json!([own.key]), "{after}");
    }
}

#[test]
fn a_tombstone_whose_note_cannot_be_read_is_not_named_as_having_none() {
    let mut own = OwnTurn::settled();
    fs::remove_file(&own.file).unwrap();
    own.scan(false);
    fs::write(note_path(own.home.path(), "omp", &own.key).unwrap(), b"damaged").unwrap();
    let reading = own.scan(false)["kinds"]["omp"].clone();
    assert_eq!(reading["partial"], true, "{reading}");
    assert!(reading.get("tombstonesWithoutNote").is_none(), "{reading}");
}

#[test]
fn an_answer_names_a_thousand_files_without_a_note_and_the_next_one_the_rest() {
    let (home, files, mut central) = settled_tool(&OMP, 1_001);
    central.scan(home.path());
    held_everything(&OMP, &mut central, home.path());
    for file in &files {
        fs::remove_file(note_path(home.path(), "omp", &central.key_of(file)).unwrap()).unwrap();
        fs::remove_file(file).unwrap();
    }
    let named = |central: &mut Central| -> Vec<String> {
        let reading = central.scan(home.path()).0["kinds"]["omp"].clone();
        serde_json::from_value(reading["goneWithoutNote"].clone()).unwrap()
    };
    let first = named(&mut central);
    assert_eq!(first.len(), 1_000);
    for key in &first {
        central.prints.remove(key);
    }
    let rest = named(&mut central);
    assert_eq!(rest.len(), 1);
    assert!(central.prints.contains_key(&rest[0]));
}

#[test]
fn a_tombstone_without_a_note_is_named_apart_from_recorded_files() {
    let mut own = OwnTurn::settled();
    fs::remove_file(&own.file).unwrap();
    own.scan(false);
    fs::remove_file(note_path(own.home.path(), "omp", &own.key).unwrap()).unwrap();
    let reading = own.scan(false)["kinds"]["omp"].clone();
    assert_eq!(reading["partial"], true, "{reading}");
    assert_eq!(reading["tombstonesWithoutNote"], json!([own.key]), "{reading}");
    assert!(reading.get("goneWithoutNote").is_none(), "{reading}");
    own.central.prints.remove(&own.key);
    let reading = own.scan(false)["kinds"]["omp"].clone();
    assert!(reading.get("partial").is_none(), "{reading}");
    assert!(reading.get("tombstonesWithoutNote").is_none(), "{reading}");
}

#[test]
fn a_removed_settled_file_without_the_record_index_is_named_gone() {
    for tool in [CODEX, OMP] {
        let kind = tool.kind;
        let (home, files, mut central) = settled_tool(&tool, FILES);
        central.scan(home.path());
        held_everything(&tool, &mut central, home.path());
        let key = central.key_of(&files[7]);
        fs::remove_dir_all(home.path().join(".ccs/analytics-records-v1")).unwrap();
        fs::remove_file(&files[7]).unwrap();
        for scan in 0..3 {
            let (answer, _, _) = central.scan(home.path());
            let reading = &answer["kinds"][kind];
            assert_eq!(
                reading["partial"], true,
                "{kind}, scan {scan}: the lost index held the removed file, so its removal is withheld: {reading}"
            );
            assert!(reading.get("gone").is_none(), "{kind}, scan {scan}: {reading}");
            assert!(reading.get("confirmedUnlisted").is_none(), "{kind}, scan {scan}");
            assert_eq!(central.prints.len(), FILES, "{kind}, scan {scan}");
            assert!(central.prints.contains_key(&key), "{kind}, scan {scan}");
        }
        central.min_date_ms = USED + 3_600_000;
        let (answer, _, _) = central.scan(home.path());
        assert!(answer["kinds"][kind].get("partial").is_none(), "{kind}: {answer}");
        assert_eq!(answer["kinds"][kind]["gone"], json!([key]), "{kind}: {answer}");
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
fn a_paged_answer_advances_the_checked_slot_only_for_the_changes_it_delivered() {
    const GROWN: usize = 60;
    for tool in [CODEX, OMP] {
        for cap in [12_000, FRAME] {
            let kind = tool.kind;
            let (home, files, mut central) = settled_tool(&tool, FILES);
            central.scan(home.path());
            held_everything(&tool, &mut central, home.path());
            central.slot += 1;
            let grown: Vec<String> = files[..GROWN]
                .iter()
                .map(|path| {
                    (tool.grow)(path);
                    central.key_of(path)
                })
                .collect();
            let (page, _, _) = central.scan_capped(home.path(), cap);
            let listed = page["kinds"][kind]["fingerprints"].as_object().unwrap();
            let withheld: Vec<&String> = grown.iter().filter(|key| !listed.contains_key(*key)).collect();
            if cap == FRAME {
                assert!(withheld.is_empty(), "{kind}: the whole answer fits");
            } else {
                assert!(
                    !withheld.is_empty() && withheld.len() < GROWN,
                    "{kind}: the page withholds some changes: {} of {GROWN}",
                    withheld.len()
                );
            }
            let (next, _, _) = central.scan(home.path());
            let relisted = next["kinds"][kind]["fingerprints"].as_object().unwrap();
            let skipped: Vec<&&String> = withheld.iter().filter(|key| !relisted.contains_key(**key)).collect();
            println!(
                "{kind} cap {cap}: {} of {GROWN} changes withheld by the page, {} of them skipped on the next scan of the same slot",
                withheld.len(),
                skipped.len()
            );
            assert!(
                skipped.is_empty(),
                "{kind} cap {cap}: a withheld change is read again in the same slot, skipped {skipped:?}"
            );
        }
    }
}

fn bucket7_print(key: &str) -> String {
    json!({key: {"size": 10, "mtimeMs": OLD, "head": "a".repeat(64), "tail": "b".repeat(64)}}).to_string()
}

fn zstd_frame_at(bytes: &[u8]) -> usize {
    bytes
        .windows(4)
        .position(|window| window == [0x28, 0xb5, 0x2f, 0xfd])
        .unwrap()
}

fn bucket7(key: &str) -> (String, u64) {
    let text = bucket7_print(key);
    let value: Value = serde_json::from_str(&text).unwrap();
    let digest = central_hash(key, &value[key]);
    (text, digest)
}

fn seal_unchecked(home: &Path, bucket: usize, digest: u64, json: &[u8]) {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(b"AACLDG2\n");
    hash.update(ID.as_bytes());
    hash.update([0]);
    hash.update(b"omp");
    hash.update([0]);
    hash.update((bucket as u64).to_le_bytes());
    hash.update(digest.to_le_bytes());
    hash.update(json);
    let seal: [u8; 32] = hash.finalize().into();
    let mut file = b"AACLDG2\n".to_vec();
    file.extend_from_slice(&digest.to_le_bytes());
    file.extend_from_slice(&seal);
    file.extend_from_slice(&zstd::bulk::compress(json, 3).unwrap());
    let dir = home.join("analytics-settled-ledger-v1").join(ID).join("omp");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(format!("{bucket:02x}")), file).unwrap();
}

fn prepare_omp(
    index: &Path,
    digests: &ledger::Digests,
    sent: Option<&str>,
) -> (ledger::KindLedger, aac_usage::prior::PriorKindMap) {
    let mut ask = json!({"id": ID, "digests": digests.to_wire()});
    if let Some(json) = sent {
        let mut buckets = ledger::Buckets::default();
        buckets.insert(7);
        ask["sent"] = json!(buckets.to_wire());
        let prints: Map<String, Value> = serde_json::from_str(json).unwrap();
        ask["packed"] = json!(protocol::pack_settled(&prints).unwrap());
    }
    let mut prior = aac_usage::prior::PriorState::default();
    prior
        .ledger
        .insert("omp".to_owned(), ledger::LedgerAsk::from_value(&ask).unwrap());
    let mut ledgers = ledger::prepare(Some(index), &mut prior, &["omp".to_owned()]);
    (
        ledgers.remove("omp").unwrap(),
        prior.kinds.remove("omp").unwrap_or_default(),
    )
}

#[test]
fn a_ledger_bucket_is_trusted_only_when_its_content_sums_to_its_digest() {
    let key_a = format!("07{}", "a".repeat(62));
    let key_b = format!("07{}", "b".repeat(62));
    let (json_a, digest_a) = bucket7(&key_a);
    let (json_b, digest_b) = bucket7(&key_b);
    assert_ne!(digest_a, digest_b);
    let mut digests = ledger::Digests::default();
    digests.set(7, digest_a);
    for (case, json, trusted) in [("content A", &json_a, true), ("content B", &json_b, false)] {
        let dir = tempfile::tempdir().unwrap();
        let index = dir.path().join("analytics-scan-index-v1");
        let mut store = ledger::Store::open(&index, ID, "omp").unwrap();
        seal_unchecked(dir.path(), 7, digest_a, json.as_bytes());
        let matches = store.matches(7, digest_a);
        let mut loaded_map = aac_usage::prior::PriorKindMap::default();
        let loaded = store.load_into(7, digest_a, &mut loaded_map);
        let (held, _) = prepare_omp(&index, &digests, None);

        let wire_dir = tempfile::tempdir().unwrap();
        let wire_index = wire_dir.path().join("analytics-scan-index-v1");
        let (wire, wire_prior) = prepare_omp(&wire_index, &digests, Some(json));
        let wire_saved = fs::read_dir(wire_dir.path().join("analytics-settled-ledger-v1").join(ID).join("omp"))
            .unwrap()
            .filter_map(Result::ok)
            .any(|entry| entry.file_name() == "07");
        let observed = (
            matches,
            loaded,
            loaded_map.get_str(&key_b).is_some(),
            held.held.contains(7),
            wire.held.contains(7),
            wire.missing.contains(7),
            wire_prior.get_str(&key_b).is_some(),
            wire_saved,
        );
        let expected = if trusted {
            (true, true, false, true, true, false, false, true)
        } else {
            (false, false, false, false, false, true, false, false)
        };
        assert_eq!(
            observed, expected,
            "{case} under digest A: (matches, loads, loaded B, held on disk, held from wire, missing from wire, wire trusts B, wire sealed)"
        );
        if trusted {
            assert!(
                !store.matches(7, digest_b),
                "content A compared against digest B is a plain miss"
            );
            assert!(store.matches(7, digest_a), "the miss leaves the sealed bucket in place");
            assert!(loaded_map.get_str(&key_a).is_some());
        }
    }
}

#[test]
fn a_ledger_bucket_is_trusted_only_under_its_own_seal() {
    let key_a = format!("07{}", "a".repeat(62));
    let key_b = format!("07{}", "b".repeat(62));
    let foreign = format!("bb{}", "c".repeat(62));
    assert_eq!(ledger::entry_bucket(&key_a, None), 7);
    assert_eq!(ledger::entry_bucket(&key_b, None), 7);
    assert_eq!(ledger::entry_bucket(&foreign, None), 0xbb);
    let (json_a, digest) = bucket7(&key_a);
    let (json_b, digest_b) = bucket7(&key_b);
    let (json_foreign, digest_foreign) = bucket7(&foreign);
    assert!(
        ledger::verify(7, digest, json_b.as_bytes()).is_none(),
        "content B never verifies under digest A"
    );
    assert!(
        ledger::verify(7, digest_foreign, json_foreign.as_bytes()).is_none(),
        "entries of bucket bb never verify for bucket 07"
    );
    let content_a = ledger::verify(7, digest, json_a.as_bytes()).unwrap();
    let content_b = ledger::verify(7, digest_b, json_b.as_bytes()).unwrap();
    for case in ["intact", "header only", "replaced body", "foreign entries"] {
        let dir = tempfile::tempdir().unwrap();
        let index = dir.path().join("analytics-scan-index-v1");
        let mut store = ledger::Store::open(&index, ID, "omp").unwrap();
        let file = dir
            .path()
            .join("analytics-settled-ledger-v1")
            .join(ID)
            .join("omp")
            .join("07");
        match case {
            "intact" => assert!(store.save(&content_a)),
            "header only" => {
                assert!(store.save(&content_a));
                let bytes = fs::read(&file).unwrap();
                fs::write(&file, &bytes[..16]).unwrap();
            }
            "replaced body" => {
                assert!(store.save(&content_b));
                let other = fs::read(&file).unwrap();
                assert!(store.save(&content_a));
                let mut bytes = fs::read(&file).unwrap();
                bytes.truncate(zstd_frame_at(&bytes));
                bytes.extend_from_slice(&other[zstd_frame_at(&other)..]);
                fs::write(&file, bytes).unwrap();
            }
            _ => seal_unchecked(dir.path(), 7, digest, json_foreign.as_bytes()),
        }
        let trusted = case == "intact";
        assert_eq!(store.matches(7, digest), trusted, "{case}: matches");
        let mut target = aac_usage::prior::PriorKindMap::default();
        assert_eq!(store.load_into(7, digest, &mut target), trusted, "{case}: loads");
        assert_eq!(target.get_str(&key_a).is_some(), trusted, "{case}");
        assert!(target.get_str(&key_b).is_none(), "{case}");
        assert!(target.get_str(&foreign).is_none(), "{case}");

        let mut digests = ledger::Digests::default();
        digests.set(7, digest);
        let (ledger, _) = prepare_omp(&index, &digests, None);
        assert_eq!(
            ledger.held.contains(7),
            trusted,
            "{case}: the acknowledgement claims the bucket only under its seal"
        );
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
const CHILD_SCAN_CAP: Duration = Duration::from_secs(120);

#[cfg(target_os = "linux")]
struct ScanGroup {
    leader: i32,
    reaped: bool,
}

#[cfg(target_os = "linux")]
impl Drop for ScanGroup {
    fn drop(&mut self) {
        if !self.reaped {
            unsafe {
                libc::kill(-self.leader, libc::SIGKILL);
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn child_scan(home: &Path, request: &str) -> (Vec<u8>, u64, Duration) {
    use std::io::{Read, Write};
    use std::os::unix::process::CommandExt;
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
        .process_group(0)
        .spawn()
        .unwrap();
    let mut group = ScanGroup {
        leader: i32::try_from(child.id()).unwrap(),
        reaped: false,
    };
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let text = request.to_owned();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(text.as_bytes());
    });
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let read = stdout.read_to_end(&mut out).map(|_| out);
        let _ = done.send((read, child.wait()));
    });
    let (read, status) = finished
        .recv_timeout(CHILD_SCAN_CAP)
        .unwrap_or_else(|_| panic!("the scanner child did not answer within {CHILD_SCAN_CAP:?}"));
    group.reaped = true;
    writer.join().unwrap();
    assert!(status.unwrap().success());
    let stdout = read.unwrap();
    let kib = fs::read_to_string(&metric).unwrap().trim().parse().unwrap();
    (stdout, kib, started.elapsed())
}

#[cfg(target_os = "linux")]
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
fn omp_real_session(index: usize) -> (String, String, u64) {
    let mut state = (index as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let (high, low, spread) = (next(), next(), next());
    let id = format!(
        "01a1{:04x}-{:04x}-7{:03x}-{:04x}-{:012x}",
        index & 0xffff,
        high & 0xffff,
        (high >> 16) & 0xfff,
        0x8000 | ((high >> 28) & 0x3fff),
        low & 0xffff_ffff_ffff
    );
    let name = format!(
        "-home-fixture-projects-session-{:04}/2026-11-14T12-{:02}-{:02}-{:03}Z_{id}.jsonl",
        index / 40,
        index / 60 % 60,
        index % 60,
        index % 1_000
    );
    (name, id, spread)
}

#[cfg(target_os = "linux")]
fn omp_real_size_file(home: &Path, index: usize) -> PathBuf {
    let (name, id, spread) = omp_real_session(index);
    let path = home.join(".omp/agent/sessions").join(name);
    let cwd = format!(
        "/home/fixture/projects/session-{index:06}/{}",
        "w".repeat((spread % 120) as usize)
    );
    let header = json!({"type":"session","id":id,"cwd":cwd}).to_string();
    let used = USED - ((spread >> 8) % (40 * 86_400_000)) as i64;
    let usage = json!({"type":"message","timestamp":used,"message":{"role":"assistant","model":"fixture-model",
        "provider":"fixture-provider","usage":{"input":10,"output":1,"cacheRead":0,"cacheWrite":0}}});
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, format!("{header}\n{usage}\n")).unwrap();
    set_mtime(&path, used + ((spread >> 40) % 86_400_000) as i64);
    path
}

#[cfg(target_os = "linux")]
fn packed_per_print(prints: &Map<String, Value>) -> f64 {
    let sample: Map<String, Value> = prints.iter().take(4_000).map(|(k, v)| (k.clone(), v.clone())).collect();
    protocol::pack_settled(&sample).unwrap().len() as f64 / sample.len() as f64
}

#[cfg(target_os = "linux")]
#[test]
fn linux_usr_bin_time_settled_omp_at_real_sizes_fits_the_caps_and_the_scanner_budget() {
    const BUDGET_KIB: u64 = 56 * 1024;
    const RELEASE_IDLE_KIB: u64 = 4_608;
    let idle = {
        let empty = tempfile::tempdir().unwrap();
        let central = Central::new("omp", true);
        child_scan(empty.path(), &central.request_value().to_string()).1
    };
    for (count, past_the_cap) in [(10_600usize, false), (45_000, true)] {
        let home = tempfile::tempdir().unwrap();
        for index in 0..count {
            omp_real_size_file(home.path(), index);
        }
        let mut central = Central::new("omp", true);
        central.messages = true;
        let mut fill = Vec::new();
        let mut ledger_peak = 0u64;
        let started = std::time::Instant::now();
        while central.ack.is_none()
            || central.request_value()["fingerprints"]["_store"]["settledLedger"]["omp"]
                .get("packed")
                .is_some()
            || central.prints.len() < count
        {
            let request = central.request_value().to_string();
            assert!(request.len() <= REQUEST_BYTES, "{count}: request {} B", request.len());
            let delivered = central.prints.len() == count;
            let (bytes, kib, _) = child_scan(home.path(), &request);
            if delivered {
                ledger_peak = ledger_peak.max(kib);
            }
            fill.push((request.len(), bytes.len(), kib, delivered));
            central.apply(&serde_json::from_slice(&bytes).unwrap());
            assert!(
                fill.len() < 60,
                "{count}: {} prints after {fill:?}",
                central.prints.len()
            );
        }
        let fill_secs = started.elapsed().as_secs_f64();
        let per_print = packed_per_print(&central.prints);
        assert!(
            (180.0..=200.0).contains(&per_print),
            "{count}: prints pack to {per_print:.1} B, not the live Store's ~190 B"
        );
        let mut today = Central::new("omp", false);
        today.prints = central.prints.clone();
        today.messages = true;
        let today_request = today.request_value().to_string();
        let request = central.request_value().to_string();
        let (bytes, kib, took) = child_scan(home.path(), &request);
        let answer: Value = serde_json::from_slice(&bytes).unwrap();
        let reading = &answer["kinds"]["omp"];
        assert_eq!(reading["confirmedUnlisted"], true, "{count}: {reading}");
        assert_eq!(input(&answer), 0, "{count}");
        let ledger_bytes = folder_bytes(&home.path().join(".ccs/analytics-settled-ledger-v1"));
        println!(
            "{count} real-size settled omp files ({per_print:.1} B packed each): first fill {} passes in {fill_secs:.1} s, ledger-pass scanner peak {ledger_peak} KiB over an idle peak of {idle} KiB, (request B, answer B, peak KiB, prints already delivered) {fill:?}; steady request {} B, answer {} B, peak {kib} KiB, {:.2} s; ledger on disk {ledger_bytes} B; today's request {} B",
            fill.len(),
            request.len(),
            bytes.len(),
            took.as_secs_f64(),
            today_request.len()
        );
        assert_eq!(
            today_request.len() > REQUEST_BYTES,
            past_the_cap,
            "{count}: today's request"
        );
        assert!(request.len() < 16 * 1024, "{count}: request {} B", request.len());
        assert!(bytes.len() < 16 * 1024, "{count}: answer {} B", bytes.len());
        for peak in [kib, ledger_peak] {
            assert!(
                peak.saturating_sub(idle) <= BUDGET_KIB - RELEASE_IDLE_KIB,
                "{count}: steady peak {kib} KiB, ledger-pass peak {ledger_peak} KiB, idle {idle} KiB"
            );
        }
        assert!(took < Duration::from_secs(90), "{count}: {took:?}");
    }
}

fn record_entries(home: &Path) -> BTreeSet<String> {
    fs::read_dir(home.join(".ccs/analytics-records-v1"))
        .into_iter()
        .flatten()
        .flatten()
        .flat_map(|kind| fs::read_dir(kind.path()).into_iter().flatten().flatten())
        .filter_map(|entry| Some(entry.path().file_stem()?.to_str()?.to_owned()))
        .collect()
}

#[test]
fn a_cut_pass_keeps_the_record_entries_of_every_file_it_did_not_deliver() {
    for tool in [CODEX, OMP] {
        let (home, _, _) = settled_tool(&tool, FILES);
        let before = record_entries(home.path());
        assert_eq!(before.len(), FILES, "{}: the first pass records every file", tool.kind);
        let body = json!({"kinds":[tool.kind],"minDateMs":0,"fingerprints":{},"cwd":false,"messages":false});
        let mut request = protocol::parse_request(body.to_string().as_bytes()).unwrap();
        request.line_budget = Some(FILES as u64 / 3);
        let bytes = protocol::scan_persistent_bounded_bytes(request, home.path(), &Env::default(), FRAME);
        let answer: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(answer["truncated"], true, "{}: the pass is cut", tool.kind);
        let delivered: BTreeSet<&str> = answer["kinds"][tool.kind]["fingerprints"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert!(
            delivered.len() < FILES / 2,
            "{}: {} delivered",
            tool.kind,
            delivered.len()
        );
        let after = record_entries(home.path());
        let lost: Vec<&String> = before
            .difference(&after)
            .filter(|key| !delivered.contains(key.as_str()))
            .collect();
        assert!(lost.is_empty(), "{}: {lost:?}", tool.kind);
    }
}

#[test]
fn the_acknowledgement_echoes_the_central_resume_bucket() {
    let home = tempfile::tempdir().unwrap();
    omp_file(home.path(), 0);
    for (next, echoed) in [(Some(json!(37)), Some(37)), (None, None), (Some(json!(256)), None)] {
        let mut ask = json!({
            "id": ID,
            "digests": ledger::Digests::default().to_wire(),
            "sent": ledger::Buckets::default().to_wire(),
        });
        if let Some(next) = &next {
            ask["next"] = next.clone();
        }
        let request = json!({
            "kinds": ["omp"],
            "minDateMs": 0,
            "fingerprints": {"_store": {"settledBefore": {"omp": CUTOFF}, "settledSlot": NOW / SLOT_MS, "settledLedger": {"omp": ask}}, "omp": {}},
            "cwd": false,
            "messages": false,
        });
        let request = protocol::parse_request(request.to_string().as_bytes()).unwrap();
        let bytes = protocol::scan_persistent_bounded_bytes(request, home.path(), &Env::default(), FRAME);
        let answer: Value = serde_json::from_slice(&bytes).unwrap();
        let ack = &answer["kinds"]["omp"]["settledLedger"];
        assert!(ack.is_object(), "{next:?}: {answer}");
        assert_eq!(ack["next"].as_u64(), echoed, "{next:?}: {ack}");
    }
}
