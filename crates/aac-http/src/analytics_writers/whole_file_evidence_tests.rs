#![cfg(test)]
use super::*;
use std::io::Write as _;
use std::path::Path;

mod generated_orders;

const HOUR: i64 = 3_600_000;

#[cfg(unix)]
struct Blocked(PathBuf);

#[cfg(unix)]
impl Blocked {
    fn new(dir: &Path) -> Blocked {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o000)).expect("block");
        Blocked(dir.to_path_buf())
    }
}

#[cfg(unix)]
impl Drop for Blocked {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}

#[cfg(unix)]
#[test]
fn a_blocked_folder_is_open_again_after_a_panic_inside_its_guard() {
    let home = tempfile::tempdir().expect("home");
    let dir = home.path().join("blocked");
    std::fs::create_dir(&dir).expect("dir");
    std::fs::write(dir.join("file"), "x").expect("file");
    let unwound = std::panic::catch_unwind(|| {
        let _blocked = Blocked::new(&dir);
        panic!("an assertion failed while the folder was blocked");
    });
    assert!(unwound.is_err());
    assert!(
        std::fs::read_dir(&dir).is_ok(),
        "the guard reopened the folder"
    );
}

struct Lab {
    kind: &'static str,
    _home: tempfile::TempDir,
    root: PathBuf,
    store: Arc<aac_store::engine::Engine>,
    now: i64,
    at: i64,
    window: std::cell::Cell<i64>,
    cap: std::cell::Cell<Option<usize>>,
    sent: std::cell::Cell<usize>,
    messages: std::cell::Cell<bool>,
    states: std::cell::RefCell<Vec<Value>>,
    settled_before: std::cell::Cell<u64>,
}

impl Lab {
    fn new() -> Lab {
        Lab::of("omp")
    }

    fn of(kind: &'static str) -> Lab {
        let home = tempfile::tempdir().expect("home");
        let root = home.path().to_path_buf();
        let store = Arc::new(
            aac_store::ops::open_engine(root.join("store").to_str().expect("utf8"), None, None)
                .expect("store"),
        );
        let now = aac_store::engine::now_ms() as i64;
        let at = (now.div_euclid(HOUR) - 5) * HOUR + 25 * 60_000;
        Lab {
            kind,
            _home: home,
            root,
            store,
            now,
            at,
            window: std::cell::Cell::new(now - 31 * DAY),
            cap: std::cell::Cell::new(None),
            sent: std::cell::Cell::new(0),
            messages: std::cell::Cell::new(true),
            states: std::cell::RefCell::new(Vec::new()),
            settled_before: std::cell::Cell::new(0),
        }
    }

    fn cutoff(&self) -> i64 {
        self.window.get()
    }

    fn iso(&self, hours_later: i64) -> String {
        aac_num::ecma::to_iso_string(self.at + hours_later * HOUR).expect("iso")
    }

    fn dir(&self, relative: &str) -> PathBuf {
        let dir = self.root.join(relative);
        std::fs::create_dir_all(&dir).expect("dir");
        dir
    }

    fn sessions(&self, folder: &str) -> PathBuf {
        let dir = self.root.join(".omp/agent/sessions").join(folder);
        std::fs::create_dir_all(&dir).expect("sessions dir");
        dir
    }

    fn record(&self, input: u64, id: &str, width: usize, hours_later: i64) -> String {
        let at = aac_num::ecma::to_iso_string(self.at + hours_later * HOUR).expect("iso");
        json!({"type": "message", "id": id, "timestamp": at,
            "message": {"role": "assistant", "model": "test-model", "content": "x".repeat(width),
              "usage": {"input": input, "output": 1, "cacheRead": 0, "cacheWrite": 0}}})
        .to_string()
            + "\n"
    }

    fn write(&self, path: &Path, text: &str) {
        std::fs::write(path, text).expect("write");
    }

    fn append(&self, path: &Path, text: &str) {
        std::fs::OpenOptions::new()
            .append(true)
            .open(path)
            .expect("open")
            .write_all(text.as_bytes())
            .expect("append");
    }

    fn scan(&self, indexed: bool) -> Value {
        self.scan_lines(indexed, None)
    }

    fn scan_lines(&self, indexed: bool, lines: Option<u64>) -> Value {
        let kind = self.kind;
        let kinds = [kind.to_owned()];
        let cutoff = self.cutoff();
        let mut checkpoint =
            scan_state::Checkpoint::load(&self.store, "ubuntu").expect("checkpoint");
        let args = scan_request(&kinds, cutoff, json!({}), false, None, self.messages.get());
        let requests = checkpoint
            .requests(
                &self.store,
                "ubuntu",
                args,
                &kinds,
                &match self.settled_before.get() {
                    0 => HashMap::new(),
                    before => HashMap::from([(kind.to_owned(), before)]),
                },
                self.now,
            )
            .expect("requests");
        let env = aac_usage::discover::Env::from([
            ("HOME".into(), self.root.to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ]);
        let mut calls = Vec::new();
        let mut last = Value::Null;
        for batch in &requests.batches {
            let req = checkpoint
                .args(&self.store, "ubuntu", &requests, batch)
                .expect("args")
                .expect("a request");
            let mut request =
                aac_usage::protocol::parse_request(req.text.get().as_bytes()).expect("request");
            request.line_budget = lines;
            let bytes = if let Some(cap) = self.cap.get().filter(|_| indexed) {
                aac_usage::protocol::scan_persistent_bounded_bytes(request, &self.root, &env, cap)
            } else if indexed {
                aac_usage::protocol::scan_persistent_owned_bytes(request, &self.root, &env)
            } else {
                aac_usage::protocol::scan_owned_bytes(request, &self.root, &env)
            };
            self.sent.set(bytes.len());
            last = serde_json::from_slice(&bytes).expect("answer");
            calls.push((
                batch.clone(),
                Call::Answered {
                    packed: req.packed,
                    ledger: req.ledger,
                    answer: Ok(scan_answer::Held::plain(bytes)),
                },
            ));
        }
        let mut states = Vec::new();
        let (applied, saved) = apply_calls(
            &mut checkpoint,
            &self.store,
            "ubuntu",
            (self.now, cutoff),
            calls,
            &|_| (false, false),
            &ResolverPricing::new(&self.root),
            &mut states,
        )
        .expect("apply");
        saved.expect("saved").expect("saved");
        drop(checkpoint);
        let owned = HashSet::from([kind.to_owned()]);
        let none = HashSet::new();
        let frame = ReportFrame {
            window_from_ms: cutoff,
            now: self.now,
            local_complete: &none,
            scanner_owned: &owned,
        };
        let mut shaped = Shaped::default();
        let pricing = ResolverPricing::new(&self.root);
        let claude = shaped.keep_scanned(&frame, &Ingestor::default(), &states, 0, applied);
        shape_claude(
            &self.store,
            claude.into_iter().collect(),
            &mut states,
            &pricing,
            &frame,
            &mut shaped,
            &Ingestor::default(),
        );
        *self.states.borrow_mut() = states.clone();
        let (typed, _) = shaped.finish().expect("shaped");
        assert!(
            ingest_live_reports(&self.store, typed)
                .expect("ingest")
                .refused
                .is_empty()
        );
        last
    }

    fn quiet_length(&self) -> usize {
        let copy = tempfile::tempdir().expect("index copy");
        let mut folders = vec![(self.root.join(".ccs"), copy.path().to_path_buf())];
        while let Some((from, to)) = folders.pop() {
            std::fs::create_dir_all(&to).expect("copy dir");
            for item in std::fs::read_dir(&from).into_iter().flatten().flatten() {
                let target = to.join(item.file_name());
                if item.path().is_dir() {
                    folders.push((item.path(), target));
                } else {
                    std::fs::copy(item.path(), target).expect("copy file");
                }
            }
        }
        let kinds = [self.kind.to_owned()];
        let cutoff = self.cutoff();
        let mut checkpoint =
            scan_state::Checkpoint::load(&self.store, "ubuntu").expect("checkpoint");
        let args = scan_request(&kinds, cutoff, json!({}), false, None, false);
        let requests = checkpoint
            .requests(
                &self.store,
                "ubuntu",
                args,
                &kinds,
                &match self.settled_before.get() {
                    0 => HashMap::new(),
                    before => HashMap::from([(self.kind.to_owned(), before)]),
                },
                self.now,
            )
            .expect("requests");
        assert_eq!(requests.batches.len(), 1, "one request");
        let req = checkpoint
            .args(&self.store, "ubuntu", &requests, &requests.batches[0])
            .expect("args")
            .expect("a request");
        let request =
            aac_usage::protocol::parse_request(req.text.get().as_bytes()).expect("request");
        let env = aac_usage::discover::Env::from([
            ("HOME".into(), self.root.to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
            (
                "CCS_HOME".into(),
                copy.path().to_string_lossy().into_owned(),
            ),
        ]);
        aac_usage::protocol::scan_persistent_owned_bytes(request, &self.root, &env).len()
    }

    fn total(&self) -> u64 {
        let query = json!({"fromMs": self.cutoff(), "toMs": self.now + HOUR}).to_string();
        let answer = aac_store::ops::call(&self.store, "activityRange", &query).expect("range");
        answer["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|row| row[5].as_u64().expect("input"))
            .sum()
    }

    fn graves(&self, answer: &Value) -> usize {
        answer["kinds"][self.kind]["fingerprints"]
            .as_object()
            .map(|prints| {
                prints
                    .values()
                    .filter(|print| {
                        print["head"]
                            .as_str()
                            .is_some_and(|head| head.starts_with("aac-gone-v1:"))
                    })
                    .count()
            })
            .unwrap_or(0)
    }

    fn records_dir(&self) -> PathBuf {
        self.root.join(".ccs/analytics-records-v1")
    }

    fn entries(&self) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let mut folders = vec![self.records_dir().join(aac_usage::kind_folder(self.kind))];
        while let Some(folder) = folders.pop() {
            for item in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
                let path = item.path();
                if path.is_dir() {
                    folders.push(path);
                } else {
                    found.push(path);
                }
            }
        }
        found.sort();
        found
    }

    fn partial(&self, answer: &Value) -> bool {
        answer["kinds"][self.kind]["partial"] == true
    }

    fn unfinished(&self, answer: &Value) -> bool {
        self.partial(answer) || answer["kinds"][self.kind]["state"] == "pending"
    }

    fn claude(&self, session: &str, id: &str, input: u64, hours_later: i64) -> String {
        json!({"type": "assistant", "timestamp": self.iso(hours_later), "sessionId": session,
            "cwd": "/home/u/proj", "requestId": format!("r-{id}"),
            "message": {"id": id, "model": "claude-opus-5-5",
              "usage": {"input_tokens": input, "output_tokens": 1}}})
        .to_string()
            + "\n"
    }

    fn codex_path(&self, session: &str) -> PathBuf {
        let iso = self.iso(0);
        let folder = format!(
            ".codex/sessions/{}/{}/{}",
            &iso[0..4],
            &iso[5..7],
            &iso[8..10]
        );
        let stamp = iso[0..19].replace(':', "-");
        self.dir(&folder)
            .join(format!("rollout-{stamp}-{session}.jsonl"))
    }

    fn codex(&self, session: &str, turns: &[(i64, u64)]) -> String {
        let mut lines = vec![
            json!({"timestamp": self.iso(0), "type": "session_meta",
                "payload": {"id": session, "model_provider": "openai", "cwd": "/home/u/p"}}),
            json!({"timestamp": self.iso(0), "type": "turn_context", "payload": {"model": "gpt-6.1-sol"}}),
        ];
        let mut total = 0;
        for (hours_later, input) in turns {
            total += input;
            lines.push(json!({"timestamp": self.iso(*hours_later), "type": "event_msg",
                "payload": {"type": "token_count", "info": {
                  "total_token_usage": {"input_tokens": total, "cached_input_tokens": 0, "output_tokens": 1},
                  "last_token_usage": {"input_tokens": input, "cached_input_tokens": 0, "output_tokens": 1}}}}));
        }
        lines.iter().map(|line| line.to_string() + "\n").collect()
    }

    fn muse(&self, input: u64, hours_later: i64) -> String {
        json!({"recorded_at": self.at + hours_later * HOUR, "payload": {"event": {
            "kind": "model_completed", "model": "fixture-model",
            "usage": {"input_tokens": input, "output_tokens": 1,
              "cache_read_tokens": 0, "cache_write_tokens": 0}}}})
        .to_string()
            + "\n"
    }

    fn vibe_session(&self, id: &str) -> PathBuf {
        let folder = self.dir(&format!(".vibe/logs/session/unified/{id}"));
        self.write(
            &folder.join("meta.json"),
            &json!({"session_id": id, "start_time": self.iso(0),
                "environment": {"working_directory": "/home/u/work"},
                "config": {"active_model": "devstral-3", "model_name": "devstral-3"}})
            .to_string(),
        );
        self.dir(&format!(".vibe/logs/session/unified/{id}/journal"))
            .join("0000000000000001.jsonl")
    }

    fn vibe(&self, action: &str, input: u64, hours_later: i64) -> String {
        json!({"type": "core_input", "sequence": 1, "payload": {"input": {
            "command": {"action_id": action, "type": "generate", "result": {"usage": {
                "input_tokens": input, "output_tokens": 1, "cached_input_tokens": 0,
                "cache_write_tokens": 0, "reasoning_tokens": 0, "total_tokens": input + 1}}},
            "determinism": {"random_seed": 0, "time_unix_ms": self.at + hours_later * HOUR},
            "input_id": "in-1", "protocol_version": 1}}})
        .to_string()
            + "\n"
    }

    fn grok_session(&self, id: &str, parent: Option<&str>, turns: &[(&str, u64, i64)]) -> PathBuf {
        let folder = self.dir(&format!(".grok/agent-host/sessions/{id}"));
        let turns: Vec<Value> = turns
            .iter()
            .map(|(turn, input, hours_later)| {
                let usage = json!({"inputTokens": input, "outputTokens": 1, "cachedReadTokens": 0,
                    "cacheCreationTokens": 0, "reasoningTokens": 0, "totalTokens": input + 1,
                    "modelCalls": 1});
                let mut row = usage.clone();
                row["turnId"] = json!(turn);
                row["turnNumber"] = json!(1);
                row["endedAt"] = json!(self.iso(*hours_later));
                row["primaryModelId"] = json!("grok-4.6");
                row["modelUsage"] = json!({"grok-4.6": usage});
                row
            })
            .collect();
        self.write(
            &folder.join("usage.json"),
            &json!({"sessionId": id, "turns": turns}).to_string(),
        );
        if let Some(parent) = parent {
            self.write(&folder.join("grok-fork"), parent);
        }
        folder
    }
}

#[test]
fn a_deleted_session_file_keeps_its_hours_while_they_are_in_the_window() {
    let lab = Lab::new();
    let file = lab
        .sessions("project")
        .join("2026-12-17T10-00-00_gone.jsonl");
    lab.write(&file, &lab.record(37, "turn-1", 0, 0));
    lab.scan(true);
    assert_eq!(lab.total(), 37);
    std::fs::remove_file(&file).expect("delete");
    let gone = lab.scan(true);
    assert_eq!(lab.total(), 37, "the deleted file's hours stay");
    assert_eq!(lab.graves(&gone), 1, "{gone}");
    let again = lab.scan(true);
    assert_eq!(lab.total(), 37, "the unchanged tombstone keeps them");
    assert_eq!(lab.graves(&again), 1);
}

fn victim_lab(loss: &str) -> (Lab, PathBuf) {
    let lab = Lab::new();
    let kept = lab
        .sessions("project")
        .join("2026-12-17T11-00-00_kept.jsonl");
    let victim = lab
        .sessions("project")
        .join("2026-12-17T10-00-00_victim.jsonl");
    lab.write(&kept, &lab.record(5, "kept-turn", 0, 2));
    lab.scan(true);
    let kept_entries = lab.entries();
    lab.write(&victim, &lab.record(37, "victim-turn", 0, 0));
    lab.scan(true);
    assert_eq!(lab.total(), 42);
    let entry = lab
        .entries()
        .into_iter()
        .find(|entry| !kept_entries.contains(entry))
        .expect("the victim's entry");
    match loss {
        "intact" => {}
        "missing" => std::fs::remove_file(&entry).expect("lose the entry"),
        "truncated" => {
            let bytes = std::fs::read(&entry).expect("entry");
            std::fs::write(&entry, &bytes[..bytes.len() / 2]).expect("truncate");
        }
        "flipped" => {
            let mut bytes = std::fs::read(&entry).expect("entry");
            let middle = bytes.len() / 2;
            bytes[middle] ^= 0x55;
            std::fs::write(&entry, bytes).expect("flip");
        }
        "folder" => std::fs::remove_dir_all(lab.records_dir()).expect("lose the index"),
        other => panic!("no loss named {other}"),
    }
    (lab, victim)
}

#[test]
fn a_deleted_file_whose_entry_the_index_held_is_withheld_until_its_hours_leave_the_window() {
    for loss in ["missing", "truncated", "flipped", "folder"] {
        let (lab, victim) = victim_lab(loss);
        std::fs::remove_file(&victim).expect("delete");
        let first = lab.scan(true);
        assert!(lab.partial(&first), "{loss}: {first}");
        assert_eq!(lab.graves(&first), 0, "{loss}: {first}");
        assert_eq!(lab.total(), 42, "{loss}: the deletion is withheld");
        let second = lab.scan(true);
        assert!(lab.partial(&second), "{loss}: {second}");
        assert_eq!(lab.total(), 42, "{loss}: and stays withheld");
        lab.window.set(lab.at + HOUR);
        let aged = lab.scan(true);
        assert!(!lab.partial(&aged), "{loss}: {aged}");
        assert_eq!(lab.graves(&aged), 0, "{loss}: {aged}");
        assert_eq!(lab.total(), 5, "{loss}: released once its hours left");
        lab.scan(true);
        assert_eq!(lab.entries().len(), 1, "{loss}: {:?}", lab.entries());
    }
}

#[test]
fn a_deleted_file_whose_entry_is_intact_keeps_its_hours_with_state_ok() {
    let (lab, victim) = victim_lab("intact");
    std::fs::remove_file(&victim).expect("delete");
    let gone = lab.scan(true);
    assert!(!lab.partial(&gone), "{gone}");
    assert_eq!(lab.graves(&gone), 1, "{gone}");
    assert_eq!(lab.total(), 42);
}

#[test]
fn a_tombstone_whose_entry_stops_loading_is_withheld_until_its_hours_leave_the_window() {
    for loss in ["missing", "truncated"] {
        let (lab, victim) = victim_lab("intact");
        std::fs::remove_file(&victim).expect("delete");
        let buried = lab.scan(true);
        assert_eq!(lab.graves(&buried), 1, "{loss}: {buried}");
        let entries = lab.entries();
        let grave = entries
            .iter()
            .find(|entry| entry.extension().is_some_and(|ext| ext == "kep"))
            .expect("the tombstone's entry");
        if loss == "missing" {
            std::fs::remove_file(grave).expect("lose the entry");
        } else {
            let bytes = std::fs::read(grave).expect("entry");
            std::fs::write(grave, &bytes[..bytes.len() / 2]).expect("truncate");
        }
        let lost = lab.scan(true);
        assert!(lab.partial(&lost), "{loss}: {lost}");
        assert_eq!(lab.total(), 42, "{loss}: the tombstone stays");
        lab.window.set(lab.at + HOUR);
        let aged = lab.scan(true);
        assert!(!lab.partial(&aged), "{loss}: {aged}");
        assert_eq!(lab.graves(&aged), 0, "{loss}: {aged}");
    }
}

#[test]
fn a_file_deleted_before_a_fresh_upgrade_indexed_it_is_dropped_as_today() {
    let lab = Lab::new();
    let kept = lab
        .sessions("project")
        .join("2026-12-17T11-00-00_kept.jsonl");
    let file = lab
        .sessions("project")
        .join("2026-12-17T10-00-00_gone.jsonl");
    lab.write(&kept, &lab.record(5, "kept-turn", 0, 2));
    lab.write(&file, &lab.record(37, "turn-1", 0, 0));
    lab.scan(false);
    assert_eq!(lab.total(), 42);
    std::fs::remove_file(&file).expect("delete");
    let upgraded = lab.scan(true);
    assert!(!lab.partial(&upgraded), "{upgraded}");
    assert_eq!(lab.graves(&upgraded), 0, "{upgraded}");
    assert_eq!(lab.total(), 5, "no file the index held: today's drop");
    let next = lab.scan(true);
    assert!(!lab.partial(&next), "{next}");
    assert_eq!(lab.total(), 5);
}

fn move_and_append(width: usize) -> u64 {
    let lab = Lab::new();
    let old = lab
        .sessions("before")
        .join("2026-12-17T10-00-00_move.jsonl");
    let new = lab.sessions("after").join("2026-12-17T10-00-00_move.jsonl");
    lab.write(&old, &lab.record(37, "original", width, 0));
    lab.scan(true);
    assert_eq!(lab.total(), 37);
    std::fs::rename(&old, &new).expect("rename");
    lab.append(&new, &lab.record(21, "append", 0, 1));
    let after = lab.scan(true);
    assert_eq!(lab.graves(&after), 0, "{after}");
    lab.total()
}

#[test]
fn a_renamed_and_appended_session_counts_once_whatever_its_length() {
    assert_eq!(move_and_append(400), 58, "a long file");
    assert_eq!(move_and_append(0), 58, "a short file whose head changes");
}

fn total_after(
    kind: &'static str,
    path: impl Fn(&Lab) -> PathBuf,
    texts: impl Fn(&Lab) -> Vec<String>,
) -> Vec<u64> {
    let lab = Lab::of(kind);
    let path = path(&lab);
    let mut totals = Vec::new();
    for text in texts(&lab) {
        lab.write(&path, &text);
        let answer = lab.scan(true);
        assert!(!lab.partial(&answer), "{answer}");
        totals.push(lab.total());
    }
    lab.scan(true);
    totals.push(lab.total());
    totals
}

fn sent_messages(answer: &Value) -> usize {
    answer["messages"].as_array().map_or(0, Vec::len)
}

fn omp_file(lab: &Lab) -> PathBuf {
    lab.sessions("project")
        .join("2026-12-17T10-00-00_live.jsonl")
}

fn discarded_turn(lab: &Lab, input: u64, hours_later: i64) -> String {
    json!({"type": "model_usage", "id": "usage-1", "timestamp": lab.iso(hours_later),
        "purpose": "discarded-turn", "model": "test-model",
        "usage": {"input": input, "output": 1, "cacheRead": 0, "cacheWrite": 0}})
    .to_string()
        + "\n"
}

#[derive(Clone)]
struct OmpTurn {
    input: u64,
    started: i64,
    content: Value,
}

impl OmpTurn {
    fn new(lab: &Lab, input: u64, started_hours_later: i64) -> OmpTurn {
        OmpTurn {
            input,
            started: lab.at + started_hours_later * HOUR - 4_321,
            content: json!([
                {"type": "thinking", "thinking": "plan", "thinkingSignature": "signed"},
                {"type": "toolCall", "id": "call-read", "name": "read", "arguments": {"path": "a"}},
                {"type": "toolCall", "id": "call-rewind", "name": "rewind", "arguments": {"report": "r"}},
            ]),
        }
    }

    fn entry(&self, id: &str, minutes_later: i64) -> String {
        json!({"type": "message", "id": id, "parentId": "p",
            "timestamp": aac_num::ecma::to_iso_string(self.started + 4_321 + minutes_later * 60_000)
                .expect("iso"),
            "message": {"role": "assistant", "content": self.content, "api": "openai-responses",
                "provider": "openai", "model": "test-model", "stopReason": "toolUse",
                "timestamp": self.started,
                "usage": {"input": self.input, "output": 1, "cacheRead": 0, "cacheWrite": 0,
                    "totalTokens": self.input + 1,
                    "cost": {"input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0}}}})
        .to_string()
            + "\n"
    }

    fn with_only_the_side_calls(&self) -> OmpTurn {
        OmpTurn {
            content: json!([self.content[1]]),
            ..*self
        }
    }
}

fn omp_tool_result(lab: &Lab, id: &str, call: &str, hours_later: i64) -> String {
    json!({"type": "message", "id": id, "parentId": "p", "timestamp": lab.iso(hours_later),
        "message": {"role": "toolResult", "toolCallId": call, "toolName": "read",
            "content": [{"type": "text", "text": "done"}], "isError": false,
            "timestamp": lab.at + hours_later * HOUR}})
    .to_string()
        + "\n"
}

fn omp_branch_summary(lab: &Lab, hours_later: i64) -> String {
    json!({"type": "branch_summary", "id": "branch", "parentId": "p", "fromId": "p",
        "timestamp": lab.iso(hours_later), "summary": "report"})
    .to_string()
        + "\n"
}

#[test]
fn an_omp_turn_put_back_after_a_failed_recovery_counts_once() {
    for messages in [true, false] {
        let lab = Lab::new();
        lab.messages.set(messages);
        let path = omp_file(&lab);
        let (one, two, three) = (
            OmpTurn::new(&lab, 30, 0),
            OmpTurn::new(&lab, 12, 1),
            OmpTurn::new(&lab, 7, 2),
        );
        lab.write(&path, &(one.entry("turn-1", 0) + &two.entry("turn-2", 0)));
        let first = lab.scan(true);
        assert_eq!(lab.total(), 42);
        let mut sent = vec![sent_messages(&first)];
        for (added, total) in [
            (two.entry("turn-2-copy", 3), 42),
            (two.entry("turn-2-copy-again", 5), 42),
            (three.entry("turn-3", 0), 49),
        ] {
            lab.append(&path, &added);
            let answer = lab.scan(true);
            assert!(!lab.partial(&answer), "{answer}");
            assert_eq!(lab.total(), total, "messages {messages}: {added}");
            sent.push(sent_messages(&answer));
        }
        assert_eq!(sent, if messages { [2, 0, 0, 1] } else { [0; 4] });
        std::fs::remove_file(&path).expect("delete");
        lab.scan(true);
        assert_eq!(lab.total(), 49, "messages {messages}: the file is deleted");
    }
}

#[test]
fn an_omp_turn_whose_side_calls_a_rewind_copies_counts_once() {
    let totals = total_after("omp", omp_file, |lab| {
        let turn = OmpTurn::new(lab, 30, 0);
        let before = turn.entry("turn-1", 0)
            + &omp_tool_result(lab, "result-1", "call-read", 0)
            + &omp_tool_result(lab, "result-2", "call-rewind", 0);
        let after = before.clone()
            + &omp_branch_summary(lab, 0)
            + &turn.with_only_the_side_calls().entry("turn-1-side", 1)
            + &omp_tool_result(lab, "result-3", "call-read", 0);
        vec![
            before,
            after.clone(),
            after + &OmpTurn::new(lab, 12, 1).entry("turn-2", 0),
        ]
    });
    assert_eq!(totals, [30, 30, 42, 42]);
}

#[test]
fn a_second_omp_turn_with_equal_usage_and_text_counts() {
    let totals = total_after("omp", omp_file, |lab| {
        let one = OmpTurn::new(lab, 12, 0);
        let a_moment_later = OmpTurn {
            started: one.started + 1,
            ..one.clone()
        };
        vec![one.entry("turn-1", 0) + &a_moment_later.entry("turn-2", 0)]
    });
    assert_eq!(totals, [24, 24]);
}

#[test]
fn an_omp_copy_counted_before_leaves_when_its_file_is_read_again() {
    let totals = total_after("omp", omp_file, |lab| {
        let turn = OmpTurn::new(lab, 12, 0);
        let copy = turn.entry("turn-1-copy", 3);
        let unmarked = copy.replacen(&format!(",\"timestamp\":{}", turn.started), "", 1);
        assert_ne!(copy, unmarked);
        let one = turn.entry("turn-1", 0);
        vec![one.clone() + &unmarked, one + &copy]
    });
    assert_eq!(totals, [24, 12, 12]);
}

#[test]
fn an_omp_turn_discarded_inside_its_file_keeps_its_usage() {
    let totals = total_after("omp", omp_file, |lab| {
        let (one, two, three) = (
            lab.record(30, "turn-1", 0, 0),
            lab.record(12, "turn-2", 0, 1),
            lab.record(7, "turn-3", 0, 2),
        );
        let gone = discarded_turn(lab, 12, 1);
        vec![
            one.clone() + &two,
            one.clone() + &gone,
            one.clone() + &gone + &three,
            three.clone(),
            one + &two + &three,
        ]
    });
    assert_eq!(totals, [42, 42, 49, 49, 49, 49]);
}

#[test]
fn an_omp_turn_rewritten_in_place_counts_once() {
    let totals = total_after("omp", omp_file, |lab| {
        let one = lab.record(30, "turn-1", 0, 0);
        vec![
            one.clone() + &lab.record(12, "turn-2", 0, 1),
            one.clone() + &lab.record(12, "turn-2-again", 0, 1),
            one.clone() + &lab.record(15, "turn-2-again", 0, 1),
            one + &lab.record(9, "turn-2-last", 0, 1),
        ]
    });
    assert_eq!(totals[..2], [42, 42], "a new id at the same instant");
    assert_eq!(
        totals[3..],
        [39, 39],
        "new tokens under another id at the same instant"
    );
}

#[test]
fn a_claude_message_removed_inside_its_file_keeps_its_usage() {
    let totals = total_after(
        "claude",
        |lab| {
            lab.dir(".claude/projects/-home-u-proj")
                .join("aaaaaaaa-0000-0000-0000-000000000001.jsonl")
        },
        |lab| {
            let line = |id: &str, input, later| {
                lab.claude("aaaaaaaa-0000-0000-0000-000000000001", id, input, later)
            };
            let (one, two, three) = (
                line("msg-1", 30, 0),
                line("msg-2", 12, 1),
                line("msg-3", 7, 2),
            );
            vec![
                one.clone() + &two,
                one.clone(),
                one.clone() + &three,
                one + &two + &three,
            ]
        },
    );
    assert_eq!(totals, [42, 42, 49, 49, 49]);
}

#[test]
fn a_claude_message_written_again_with_a_new_time_or_id_counts_once() {
    let session = "aaaaaaaa-0000-0000-0000-000000000001";
    for (name, id, later) in [
        ("a new time", "msg-2", 3),
        ("a new id", "msg-2-again", 1),
        ("a new id and time", "msg-2-again", 3),
    ] {
        let totals = total_after(
            "claude",
            |lab| {
                lab.dir(".claude/projects/-home-u-proj")
                    .join(format!("{session}.jsonl"))
            },
            |lab| {
                let one = lab.claude(session, "msg-1", 30, 0);
                let again = one.clone() + &lab.claude(session, id, 12, later);
                vec![
                    one + &lab.claude(session, "msg-2", 12, 1),
                    again.clone(),
                    again + &lab.claude(session, "msg-3", 12, 4),
                ]
            },
        );
        assert_eq!(totals, [42, 42, 54, 54], "{name}");
    }
}

#[test]
fn an_omp_turn_that_fails_twice_with_equal_usage_counts_both() {
    let totals = total_after("omp", omp_file, |lab| {
        let one = lab.record(30, "turn-1", 0, 0);
        vec![
            one.clone() + &lab.record(12, "turn-2", 0, 1),
            one + &discarded_turn(lab, 12, 1) + &lab.record(12, "turn-3", 0, 2),
        ]
    });
    assert_eq!(totals, [42, 54, 54]);
}

const CODEX_SESSION: &str = "cccccccc-0000-0000-0000-000000000004";

fn codex_token_line(lab: &Lab, hours_later: i64, total: u64, last: Option<u64>) -> String {
    let usage = |input: u64| {
        json!({"input_tokens": input, "cached_input_tokens": 0, "cache_write_input_tokens": 0,
            "output_tokens": 0, "reasoning_output_tokens": 0, "total_tokens": input.max(4_000)})
    };
    let mut info = json!({"total_token_usage": usage(total)});
    if let Some(last) = last {
        info["last_token_usage"] = usage(last);
    }
    json!({"timestamp": lab.iso(hours_later), "type": "event_msg",
        "payload": {"type": "token_count", "info": info}})
    .to_string()
        + "\n"
}

fn codex_totals(lasts: bool, files: &[&[(i64, u64, u64)]]) -> Vec<u64> {
    total_after(
        "codex",
        |lab| lab.codex_path(CODEX_SESSION),
        |lab| {
            files
                .iter()
                .map(|turns| {
                    let head = lab.codex(CODEX_SESSION, &[]);
                    turns.iter().fold(head, |text, (later, total, last)| {
                        text + &codex_token_line(lab, *later, *total, lasts.then_some(*last))
                    })
                })
                .collect()
        },
    )
}

#[test]
fn codex_turns_rolled_back_at_the_end_or_the_start_of_a_rollout_keep_their_usage() {
    assert_eq!(
        codex_totals(
            true,
            &[
                &[(0, 300, 300), (1, 323, 23), (2, 330, 7)],
                &[(0, 300, 300)],
                &[(0, 300, 300), (3, 311, 11)],
            ]
        ),
        [330, 330, 341, 341],
        "the last turns, then a new one that goes on from the total that was left"
    );
    assert_eq!(
        codex_totals(
            true,
            &[
                &[(0, 300, 300), (1, 323, 23), (2, 330, 7)],
                &[(1, 323, 23), (2, 330, 7)],
            ]
        ),
        [330, 330, 330],
        "the first turn"
    );
}

#[test]
fn a_rolled_back_codex_turn_that_a_later_total_still_holds_counts_once() {
    for lasts in [true, false] {
        assert_eq!(
            codex_totals(
                lasts,
                &[
                    &[(0, 300, 300), (1, 323, 23), (2, 330, 7), (3, 341, 11)],
                    &[(0, 300, 300), (2, 330, 7), (3, 341, 11)],
                    &[(0, 300, 300), (3, 341, 11)],
                ]
            ),
            [341, 341, 341, 341],
            "a later turn read before, per-turn usage {lasts}"
        );
        assert_eq!(
            codex_totals(
                lasts,
                &[
                    &[(0, 300, 300), (1, 323, 23)],
                    &[(0, 300, 300), (2, 330, 7)],
                ]
            ),
            [323, 330, 330],
            "a later turn first read together with the removal, per-turn usage {lasts}"
        );
    }
}

fn codex_meta(lab: &Lab, session: &str, folder: &str, history: &str) -> String {
    json!({"timestamp": lab.iso(0), "type": "session_meta", "payload": {"id": session,
        "model_provider": "openai", "cwd": folder, "history_mode": history}})
    .to_string()
        + "\n"
}

fn codex_context(lab: &Lab, hours_later: i64) -> String {
    json!({"timestamp": lab.iso(hours_later), "type": "turn_context",
        "payload": {"model": "gpt-6.1-sol"}})
    .to_string()
        + "\n"
}

fn codex_compacted(lab: &Lab, hours_later: i64) -> String {
    json!({"timestamp": lab.iso(hours_later), "type": "compacted",
        "payload": {"message": "", "replacement_history": [], "window_number": 1}})
    .to_string()
        + "\n"
}

fn codex_rollout(lab: &Lab, history: &str, turns: &[(i64, u64, u64)]) -> String {
    turns.iter().fold(
        codex_meta(lab, CODEX_SESSION, "/home/u/p", history),
        |text, (later, total, last)| {
            text + &codex_context(lab, *later) + &codex_token_line(lab, *later, *total, Some(*last))
        },
    )
}

const SESSION_START: i64 = 0;

#[test]
fn the_first_turn_appended_to_a_file_without_usage_stays_when_it_is_removed() {
    let lab = Lab::new();
    lab.messages.set(false);
    let path = omp_file(&lab);
    let header = "{\"type\":\"session\",\"id\":\"s-1\"}\n";
    lab.write(&path, header);
    lab.scan(true);
    lab.append(&path, &lab.record(12, "turn-1", 0, 0));
    lab.scan(true);
    assert_eq!(lab.total(), 12);
    lab.write(&path, header);
    let removed = lab.scan(true);
    assert!(!lab.partial(&removed), "{removed}");
    assert_eq!(lab.total(), 12);
}

#[test]
fn a_codex_rollout_cut_at_a_line_end_and_put_back_counts_each_turn_once() {
    let whole = [(0, 30, 30), (1, 42, 12), (2, 49, 7)];
    let longer = [&whole[..], &[(3, 149, 100)]].concat();
    for left in [1, 2] {
        assert_eq!(
            codex_totals(true, &[&whole, &whole[..left], &whole, &longer]),
            [49, 49, 49, 149, 149],
            "{left} turns left"
        );
    }
}

#[test]
fn a_running_total_covers_the_turn_before_it_and_not_one_removed_long_ago() {
    let start = [(0, 12, 12), (1, 42, 30)];
    let with = |later: &[(i64, u64, u64)]| [&start[..], later].concat();
    assert_eq!(
        codex_totals(
            true,
            &[
                &with(&[(2, 54, 12)]),
                &start,
                &with(&[(3, 49, 7)]),
                &with(&[(4, 79, 30)]),
            ]
        ),
        [54, 54, 61, 91, 91]
    );
}

#[test]
fn a_turn_with_the_counts_of_one_removed_before_an_earlier_reading_counts() {
    let session = "aaaaaaaa-0000-0000-0000-000000000001";
    let claude = |counts: u64| {
        total_after(
            "claude",
            |lab| {
                lab.dir(".claude/projects/-home-u-proj")
                    .join(format!("{session}.jsonl"))
            },
            |lab| {
                let one = lab.claude(session, "msg-1", 30, 0);
                vec![
                    one.clone() + &lab.claude(session, "msg-2", 12, 1),
                    one.clone(),
                    one + &lab.claude(session, "msg-3", counts, 2),
                ]
            },
        )
    };
    assert_eq!(claude(12), [42, 42, 54, 54]);
    assert_eq!(claude(13), [42, 42, 55, 55], "other counts");
    let codex = |counts: u64| {
        codex_totals(
            true,
            &[
                &[(0, 30, 30), (1, 42, 12), (2, 49, 7)],
                &[(0, 30, 30), (1, 42, 12)],
                &[(0, 30, 30)],
                &[(0, 30, 30), (3, 30 + counts, counts)],
            ],
        )
    };
    assert_eq!(codex(12), [49, 49, 49, 61, 61]);
    assert_eq!(codex(13), [49, 49, 49, 62, 62], "other counts");
}

#[test]
fn a_codex_migration_read_in_parts_counts_equal_turns_once_each() {
    for (inputs, whole) in [([23, 23, 7, 10, 23], 86), ([23, 24, 7, 10, 25], 89)] {
        let mut total = 0;
        let turns: Vec<(i64, u64, u64)> = (1..)
            .zip(inputs)
            .map(|(later, input)| {
                total += input;
                (later - 6, total, input)
            })
            .collect();
        let restamped: Vec<_> = turns
            .iter()
            .map(|(_, total, input)| (-6, *total, *input))
            .collect();
        for lines in [3, 5, 100] {
            let lab = Lab::of("codex");
            let path = lab.codex_path(CODEX_SESSION);
            lab.write(&path, &codex_rollout(&lab, "legacy", &turns));
            lab.scan(true);
            assert_eq!(lab.total(), whole);
            lab.write(&path, &codex_rollout(&lab, "paginated", &restamped));
            let parts = (0..12)
                .take_while(|_| lab.unfinished(&lab.scan_lines(true, Some(lines))))
                .count();
            assert!(parts < 12, "{lines} lines per part");
            assert_eq!(lab.total(), whole, "{inputs:?}, {lines} lines per part");
        }
    }
}

fn migrated_totals(before: &[(i64, u64, u64)], after: &[(i64, u64, u64)]) -> Vec<u64> {
    total_after(
        "codex",
        |lab| lab.codex_path(CODEX_SESSION),
        |lab| {
            let migrated = codex_rollout(lab, "paginated", after);
            vec![
                codex_rollout(lab, "legacy", before),
                migrated.clone(),
                migrated.replacen("/home/u/p", "/home/u/moved", 1),
            ]
        },
    )
}

#[test]
fn a_codex_migration_that_gives_kept_turns_the_time_of_the_session_counts_them_once() {
    let before = [(1, 300, 300), (2, 323, 23), (3, 330, 7)];
    let start = SESSION_START;
    for (name, after) in [
        ("times kept", before.to_vec()),
        (
            "every turn has the new time",
            vec![(start, 300, 300), (start, 323, 23), (start, 330, 7)],
        ),
        (
            "the first turn is left out",
            vec![(start, 323, 23), (start, 330, 7)],
        ),
        (
            "the last turn is left out",
            vec![(start, 300, 300), (start, 323, 23)],
        ),
    ] {
        assert_eq!(migrated_totals(&before, &after), [330; 4], "{name}");
    }
    assert_eq!(
        migrated_totals(&before, &[(start, 323, 23), (start, 330, 7), (4, 341, 11)]),
        [330, 341, 341, 341],
        "a new turn in the same reading"
    );
}

#[test]
fn a_codex_migration_that_keeps_one_of_two_equal_turns_counts_both() {
    let before = [(1, 23, 23), (2, 46, 23), (3, 53, 7)];
    let start = SESSION_START;
    assert_eq!(
        migrated_totals(&before, &[(start, 46, 23), (start, 53, 7)]),
        [53; 4],
        "the first of them is left out"
    );
    assert_eq!(
        migrated_totals(&before, &[(start, 23, 23), (start, 46, 23), (start, 53, 7)]),
        [53; 4],
        "both are written again"
    );
}

#[test]
fn a_codex_migration_that_starts_at_the_total_after_a_compaction_counts_once() {
    let totals = total_after(
        "codex",
        |lab| lab.codex_path(CODEX_SESSION),
        |lab| {
            let tail = |compacted, last| {
                codex_compacted(lab, compacted)
                    + &codex_token_line(lab, compacted, 323, Some(0))
                    + &codex_context(lab, last)
                    + &codex_token_line(lab, last, 330, Some(7))
            };
            let head = codex_meta(lab, CODEX_SESSION, "/home/u/p", "paginated");
            vec![
                codex_rollout(lab, "legacy", &[(1, 300, 300), (2, 323, 23)]) + &tail(3, 4),
                head.clone() + &tail(SESSION_START, SESSION_START),
                head + &tail(SESSION_START, SESSION_START)
                    + &codex_context(lab, 4)
                    + &codex_token_line(lab, 4, 341, Some(11)),
            ]
        },
    );
    assert_eq!(totals, [330, 330, 341, 341]);
}

#[test]
fn a_codex_migration_that_drops_the_header_copied_from_the_parent_counts_once() {
    let totals = total_after(
        "codex",
        |lab| lab.codex_path(CODEX_SESSION),
        |lab| {
            let own = codex_rollout(lab, "legacy", &[(1, 300, 300), (2, 323, 23)]);
            let (meta, turns) = own.split_once('\n').expect("a header");
            let parent = codex_meta(
                lab,
                "cccccccc-0000-0000-0000-000000000005",
                "/home/u/p",
                "legacy",
            );
            vec![
                format!("{meta}\n{parent}{turns}"),
                codex_rollout(lab, "paginated", &[(1, 300, 300), (2, 323, 23)]),
            ]
        },
    );
    assert_eq!(totals, [323; 3]);
}

#[test]
fn a_codex_migration_read_in_parts_counts_each_turn_once() {
    let mut whole = 0;
    let turns: Vec<(i64, u64, u64)> = (1..=12)
        .map(|turn| {
            let own = 100 + turn;
            whole += own;
            (turn as i64 - 13, whole, own)
        })
        .collect();
    let restamped: Vec<_> = turns
        .iter()
        .map(|(_, total, own)| (-13, *total, *own))
        .collect();
    for (name, after) in [
        ("times kept", turns.clone()),
        ("new times", restamped.clone()),
        ("new times without the first", restamped[1..].to_vec()),
        ("without the third", [&turns[..2], &turns[3..]].concat()),
        ("without the last", turns[..11].to_vec()),
    ] {
        for (lines, parts) in [(6, 1), (6, 2), (6, 12), (15, 1), (15, 2), (15, 12)] {
            let lab = Lab::of("codex");
            let path = lab.codex_path(CODEX_SESSION);
            lab.write(&path, &codex_rollout(&lab, "legacy", &turns));
            lab.scan(true);
            assert_eq!(lab.total(), whole, "{name}");
            lab.write(&path, &codex_rollout(&lab, "paginated", &after));
            let mut seen = Vec::new();
            for _ in 0..parts {
                let answer = lab.scan_lines(true, Some(lines));
                seen.push((lab.total(), lab.unfinished(&answer)));
            }
            assert!(
                seen[0].1,
                "{name}, {lines} lines: the first part ends early"
            );
            if parts == 12 {
                assert_eq!(
                    seen.last(),
                    Some(&(whole, false)),
                    "{name}, {lines} lines, read to the end: {seen:?}"
                );
            }
            std::fs::remove_file(&path).expect("delete");
            lab.scan(true);
            assert_eq!(
                lab.total(),
                whole,
                "{name}, {lines} lines, deleted after {parts} parts: {seen:?}"
            );
        }
    }
}

#[test]
fn a_turn_moved_into_another_session_file_counts_once() {
    for indexed in [true, false] {
        let lab = Lab::new();
        let (one, two, three) = (
            lab.record(30, "turn-1", 0, 0),
            lab.record(12, "turn-2", 0, 1),
            lab.record(5, "turn-3", 0, 2),
        );
        let from = omp_file(&lab);
        let to = lab
            .sessions("project")
            .join("2026-12-17T11-00-00_other.jsonl");
        lab.write(&from, &(one.clone() + &two));
        lab.write(&to, &three);
        lab.scan(true);
        assert_eq!(lab.total(), 47);
        lab.write(&from, &one);
        lab.write(&to, &(three.clone() + &two));
        lab.scan(indexed);
        assert_eq!(lab.total(), 47, "indexed: {indexed}");
        for _ in 0..2 {
            lab.scan(true);
            assert_eq!(lab.total(), 47, "indexed: {indexed}");
        }
    }
}

#[test]
fn a_turn_removed_beside_a_damaged_entry_returns_once_that_file_is_read_again() {
    let lab = Lab::new();
    let other = lab
        .sessions("project")
        .join("2026-12-17T09-00-00_other.jsonl");
    lab.write(&other, &lab.record(5, "other-turn", 0, -1));
    lab.scan(true);
    let entry = lab.entries().pop().expect("an entry");
    let one = lab.record(30, "turn-1", 0, 0);
    let path = omp_file(&lab);
    lab.write(&path, &(one.clone() + &lab.record(12, "turn-2", 0, 1)));
    lab.scan(true);
    assert_eq!(lab.total(), 47);
    let bytes = std::fs::read(&entry).expect("entry");
    std::fs::write(&entry, &bytes[..bytes.len() / 2]).expect("damage");
    lab.write(&path, &one);
    let unsure = lab.scan(true);
    assert!(lab.partial(&unsure), "{unsure}");
    let read = lab.scan(true);
    assert!(!lab.partial(&read), "{read}");
    assert_eq!(lab.total(), 47);
}

#[test]
fn a_removed_turn_stays_when_its_file_goes_and_leaves_with_the_window() {
    let lab = Lab::new();
    let path = omp_file(&lab);
    lab.write(&path, &lab.record(12, "turn-1", 0, 0));
    lab.scan(true);
    lab.write(&path, "{\"type\":\"session\",\"id\":\"s-1\"}\n");
    lab.scan(true);
    assert_eq!(lab.total(), 12, "the only turn of a file that stays");
    std::fs::remove_file(&path).expect("delete");
    let gone = lab.scan(true);
    assert_eq!(lab.graves(&gone), 1, "{gone}");
    assert_eq!(lab.total(), 12, "the file is deleted later");
    lab.window.set(lab.at + HOUR);
    let aged = lab.scan(true);
    assert_eq!(lab.graves(&aged), 0, "{aged}");
    assert!(lab.entries().is_empty(), "{:?}", lab.entries());
}

#[test]
fn a_replacement_with_the_same_head_and_usage_keeps_both_turns() {
    let lab = Lab::new();
    let old = lab.sessions("before").join("2026-12-17T10-00-00_a.jsonl");
    let new = lab.sessions("after").join("2026-12-17T10-00-00_b.jsonl");
    let prefix = " ".repeat(275) + "\n";
    lab.write(&old, &(prefix.clone() + &lab.record(64, "old-turn", 0, 0)));
    lab.scan(true);
    std::fs::rename(&old, &new).expect("rename");
    lab.scan(true);
    assert_eq!(lab.total(), 64, "a true rename counts once");
    lab.write(&old, &(prefix + &lab.record(64, "new-turn", 0, 0)));
    std::fs::remove_file(&new).expect("delete");
    lab.scan(true);
    assert_eq!(
        lab.total(),
        128,
        "an independent turn is not the deleted one"
    );
}

#[test]
fn a_different_session_at_a_reused_path_keeps_the_old_one() {
    for (replacement, expected) in [(false, 79), (true, 158)] {
        let lab = Lab::new();
        let path = lab
            .sessions("project")
            .join("2026-12-17T10-00-00_reuse.jsonl");
        let original = lab.record(79, "first-turn", 0, 0);
        lab.write(&path, &original);
        lab.scan(true);
        std::fs::remove_file(&path).expect("delete");
        lab.scan(true);
        assert_eq!(lab.total(), 79);
        let returned = if replacement {
            lab.record(79, "other-turn", 0, 1)
        } else {
            original
        };
        lab.write(&path, &returned);
        lab.scan(true);
        assert_eq!(lab.total(), expected, "replacement: {replacement}");
    }
}

#[cfg(unix)]
#[test]
fn a_move_read_before_its_absence_is_confirmed_counts_once() {
    let lab = Lab::new();
    let source = lab
        .sessions("source")
        .join("2026-12-17T10-00-00_moved.jsonl");
    let text = lab.record(57, "moved-turn", 0, 0);
    lab.write(&source, &text);
    let blocked = lab.sessions("blocked");
    lab.write(
        &blocked.join("2026-12-17T09-00-00_other.jsonl"),
        &lab.record(5, "other-turn", 0, -1),
    );
    lab.scan(true);
    assert_eq!(lab.total(), 62);
    let block = Blocked::new(&blocked);
    let destination = lab
        .sessions("destination")
        .join("2026-12-17T10-00-00_moved.jsonl");
    std::fs::rename(&source, &destination).expect("move");
    let partial = lab.scan(true);
    assert_eq!(partial["kinds"]["omp"]["partial"], true, "{partial}");
    drop(block);
    let complete = lab.scan(true);
    assert_ne!(complete["kinds"]["omp"]["partial"], true, "{complete}");
    assert_eq!(lab.graves(&complete), 0, "{complete}");
    assert_eq!(lab.total(), 62, "the moved turn counts once");
}

#[test]
fn a_kept_turn_that_shows_up_in_another_file_leaves_the_tombstone_in_the_same_answer() {
    let lab = Lab::new();
    let file = lab
        .sessions("project")
        .join("2026-12-17T10-00-00_back.jsonl");
    let text = lab.record(37, "turn-1", 0, 0);
    lab.write(&file, &text);
    lab.scan(true);
    std::fs::remove_file(&file).expect("delete");
    lab.scan(true);
    assert_eq!(lab.total(), 37);
    let restored = lab
        .sessions("restored")
        .join("2026-12-17T10-00-00_back.jsonl");
    lab.write(&restored, &text);
    let back = lab.scan(true);
    assert_eq!(lab.graves(&back), 0, "{back}");
    assert_eq!(lab.total(), 37, "counted once, in its new file");
}

#[cfg(unix)]
#[test]
fn a_file_deleted_during_an_incomplete_scan_keeps_its_rows_until_a_complete_one() {
    let lab = Lab::new();
    let file = lab
        .sessions("project")
        .join("2026-12-17T10-00-00_gone.jsonl");
    lab.write(&file, &lab.record(37, "turn-1", 0, 0));
    let blocked = lab.sessions("blocked");
    lab.write(
        &blocked.join("2026-12-17T09-00-00_other.jsonl"),
        &lab.record(5, "other-turn", 0, -1),
    );
    lab.scan(true);
    let block = Blocked::new(&blocked);
    std::fs::remove_file(&file).expect("delete");
    let partial = lab.scan(true);
    assert_eq!(lab.graves(&partial), 0, "{partial}");
    assert_eq!(lab.total(), 42);
    drop(block);
    let complete = lab.scan(true);
    assert_eq!(lab.graves(&complete), 1, "{complete}");
    assert_eq!(lab.total(), 42);
}

#[test]
fn an_upgraded_index_reads_unchanged_files_again_before_it_keeps_deletions() {
    let lab = Lab::new();
    let file = lab
        .sessions("project")
        .join("2026-12-17T10-00-00_old.jsonl");
    lab.write(&file, &lab.record(37, "turn-1", 0, 0));
    lab.scan(false);
    assert_eq!(lab.total(), 37);
    let first = lab.scan(true);
    assert_ne!(first["kinds"]["omp"]["partial"], true, "{first}");
    assert_eq!(
        lab.total(),
        37,
        "re-reading an unchanged file counts it once"
    );
    std::fs::remove_file(&file).expect("delete");
    let gone = lab.scan(true);
    assert_eq!(lab.graves(&gone), 1, "{gone}");
    assert_eq!(lab.total(), 37);
}

#[test]
fn a_deleted_claude_session_keeps_its_hours_and_a_surviving_copy_counts_once() {
    let lab = Lab::of("claude");
    let session = "11111111-0000-0000-0000-000000000001";
    let text = lab.claude(session, "msg-1", 41, 0);
    let first = lab
        .dir(".claude/projects/-home-u-one")
        .join(format!("{session}.jsonl"));
    let copy = lab
        .dir(".claude/projects/-home-u-two")
        .join(format!("{session}.jsonl"));
    lab.write(&first, &text);
    lab.write(&copy, &text);
    let both = lab.scan(true);
    assert_eq!(lab.total(), 41, "copies of one session count once: {both}");
    std::fs::remove_file(&first).expect("delete one copy");
    let one = lab.scan(true);
    assert_eq!(lab.graves(&one), 0, "{one}");
    assert_eq!(lab.total(), 41);
    std::fs::remove_file(&copy).expect("delete the other copy");
    let gone = lab.scan(true);
    assert_eq!(lab.graves(&gone), 1, "{gone}");
    assert!(!lab.partial(&gone), "{gone}");
    assert_eq!(lab.total(), 41, "the deleted session's hours stay");
}

#[test]
fn a_renamed_claude_project_folder_counts_once_and_a_deleted_one_keeps_its_rows() {
    let lab = Lab::of("claude");
    let moved = "11111111-0000-0000-0000-000000000001";
    let kept = "22222222-0000-0000-0000-000000000002";
    let projects = lab.dir(".claude/projects");
    lab.write(
        &lab.dir(".claude/projects/-work-old")
            .join(format!("{moved}.jsonl")),
        &lab.claude(moved, "msg-1", 70, 0),
    );
    lab.write(
        &lab.dir(".claude/projects/-work-kept")
            .join(format!("{kept}.jsonl")),
        &lab.claude(kept, "msg-2", 30, 1),
    );
    lab.scan(true);
    assert_eq!(lab.total(), 100);
    std::fs::rename(projects.join("-work-old"), projects.join("-work-new")).expect("rename");
    let renamed = lab.scan(true);
    assert_eq!(lab.graves(&renamed), 0, "{renamed}");
    assert_eq!(lab.total(), 100, "a renamed folder counted twice or lost");
    std::fs::remove_dir_all(projects.join("-work-kept")).expect("delete");
    let deleted = lab.scan(true);
    assert_eq!(lab.graves(&deleted), 1, "{deleted}");
    assert!(!lab.partial(&deleted), "{deleted}");
    assert_eq!(lab.total(), 100, "a deleted folder lost its rows");
}

#[test]
fn a_deleted_codex_conversation_keeps_its_hours() {
    let lab = Lab::of("codex");
    let session = "cccccccc-0000-0000-0000-000000000001";
    let path = lab.codex_path(session);
    lab.write(&path, &lab.codex(session, &[(0, 300), (1, 45)]));
    lab.scan(true);
    assert_eq!(lab.total(), 345);
    std::fs::remove_file(&path).expect("delete");
    let gone = lab.scan(true);
    assert_eq!(lab.graves(&gone), 1, "{gone}");
    assert!(!lab.partial(&gone), "{gone}");
    assert_eq!(lab.total(), 345);
}

#[test]
fn a_codex_conversation_deleted_after_an_interrupted_reread_keeps_what_was_read() {
    for rewritten in [true, false] {
        let lab = Lab::of("codex");
        let session = "cccccccc-0000-0000-0000-000000000002";
        let path = lab.codex_path(session);
        lab.write(&path, &lab.codex(session, &[(0, 300)]));
        lab.scan(true);
        assert_eq!(lab.total(), 300);
        let turns = [
            (0, 300),
            (1, 45),
            (1, 7),
            (2, 11),
            (2, 13),
            (3, 17),
            (3, 19),
            (4, 23),
            (4, 29),
        ];
        let mut text = lab.codex(session, &turns);
        if rewritten {
            text = text.replacen("/home/u/p", "/home/u/q", 1);
        }
        lab.write(&path, &text);
        let cut = lab.scan_lines(true, Some(7));
        assert!(
            lab.partial(&cut),
            "rewritten {rewritten}: an interrupted read: {cut}"
        );
        let read = lab.total();
        let whole: u64 = turns.iter().map(|(_, input)| input).sum();
        let delivered = if rewritten { read > 300 } else { read == 300 };
        assert!(delivered && read < whole, "rewritten {rewritten}: {read}");
        std::fs::remove_file(&path).expect("delete");
        let gone = lab.scan(true);
        assert_eq!(lab.graves(&gone), 1, "rewritten {rewritten}: {gone}");
        assert_eq!(
            lab.total(),
            read,
            "rewritten {rewritten}: nothing read before the interruption is lost"
        );
    }
}

#[test]
fn a_deleted_muse_session_keeps_its_hours() {
    let lab = Lab::of("muse");
    let folder = lab.dir(".local/share/muse/sessions/session-gone");
    lab.write(
        &folder.join("session.jsonl"),
        &(lab.muse(23, 0) + &lab.muse(4, 1)),
    );
    lab.scan(true);
    assert_eq!(lab.total(), 27);
    std::fs::remove_dir_all(&folder).expect("delete");
    let gone = lab.scan(true);
    assert_eq!(lab.graves(&gone), 1, "{gone}");
    assert!(!lab.partial(&gone), "{gone}");
    assert_eq!(lab.total(), 27);
}

#[test]
fn a_deleted_vibe_session_keeps_its_hours() {
    let lab = Lab::of("vibe");
    let id = "vvvvvvvv-0000-0000-0000-000000000001";
    let journal = lab.vibe_session(id);
    lab.write(
        &journal,
        &(lab.vibe("a-1", 600, 0) + &lab.vibe("a-2", 50, 1)),
    );
    lab.scan(true);
    assert_eq!(lab.total(), 650);
    std::fs::remove_dir_all(lab.root.join(".vibe/logs/session/unified").join(id)).expect("delete");
    let gone = lab.scan(true);
    assert_eq!(lab.graves(&gone), 1, "{gone}");
    assert!(!lab.partial(&gone), "{gone}");
    assert_eq!(lab.total(), 650);
}

#[test]
fn a_tombstone_leaves_with_the_window_and_takes_its_entry() {
    let lab = Lab::new();
    let file = lab
        .sessions("project")
        .join("2026-12-17T10-00-00_gone.jsonl");
    lab.write(&file, &lab.record(37, "turn-1", 0, 0));
    lab.scan(true);
    std::fs::remove_file(&file).expect("delete");
    let gone = lab.scan(true);
    assert_eq!(lab.graves(&gone), 1, "{gone}");
    assert_eq!(lab.entries().len(), 1);
    lab.window.set(lab.at + HOUR);
    let aged = lab.scan(true);
    assert_eq!(lab.graves(&aged), 0, "{aged}");
    assert!(!lab.partial(&aged), "{aged}");
    assert!(lab.entries().is_empty(), "{:?}", lab.entries());
}

#[test]
fn a_damaged_entry_of_a_deleted_file_sends_no_evidence() {
    for damage in ["truncated", "flipped"] {
        let (lab, victim) = victim_lab(damage);
        std::fs::remove_file(&victim).expect("delete");
        let gone = lab.scan(true);
        assert_eq!(lab.graves(&gone), 0, "{damage}: {gone}");
        assert!(
            gone["rows"].as_array().is_none_or(|rows| rows.is_empty()),
            "{damage}: no row comes from a bad entry: {gone}"
        );
        assert_eq!(lab.total(), 42, "{damage}: the central keeps what it had");
    }
}

#[test]
fn a_damaged_entry_of_another_file_withholds_a_deletion_until_it_is_read_again() {
    let lab = Lab::new();
    let kept = lab
        .sessions("project")
        .join("2026-12-17T09-00-00_kept.jsonl");
    lab.write(&kept, &lab.record(5, "kept-turn", 0, -1));
    lab.scan(true);
    let kept_entry = lab.entries().pop().expect("an entry");
    let file = lab
        .sessions("project")
        .join("2026-12-17T10-00-00_gone.jsonl");
    lab.write(&file, &lab.record(37, "turn-1", 0, 0));
    lab.scan(true);
    assert_eq!(lab.total(), 42);
    let bytes = std::fs::read(&kept_entry).expect("entry");
    std::fs::write(&kept_entry, &bytes[..bytes.len() / 2]).expect("damage");
    std::fs::remove_file(&file).expect("delete");
    let withheld = lab.scan(true);
    assert!(lab.partial(&withheld), "{withheld}");
    assert_eq!(lab.total(), 42, "a partial answer keeps the rows");
    let read = lab.scan(true);
    assert_eq!(lab.graves(&read), 1, "{read}");
    assert!(!lab.partial(&read), "{read}");
    assert_eq!(lab.total(), 42);
}

fn grave_key(answer: &Value) -> Option<String> {
    answer["kinds"]["omp"]["fingerprints"]
        .as_object()?
        .iter()
        .find(|(_, print)| {
            print["head"]
                .as_str()
                .is_some_and(|head| head.starts_with("aac-gone-v1:"))
        })
        .map(|(key, _)| key.clone())
}

fn moved_record_lab(name: &str, messages: bool, same_mtime: bool) -> Lab {
    let lab = Lab::new();
    lab.messages.set(messages);
    let old = lab
        .sessions("project")
        .join("2026-12-17T10-00-00_old.jsonl");
    lab.write(
        &old,
        &(lab.record(37, "moved-turn", 0, 0) + &lab.record(5, "left-turn", 0, 1)),
    );
    lab.scan(true);
    assert_eq!(lab.total(), 42);
    let old_mtime = std::fs::metadata(&old)
        .and_then(|meta| meta.modified())
        .expect("mtime");
    std::fs::remove_file(&old).expect("delete");
    let new = lab
        .sessions(name)
        .join(format!("2026-12-17T10-00-00_{name}.jsonl"));
    lab.write(
        &new,
        &(lab.record(37, "moved-turn", 0, 0) + &lab.record(11, "new-turn", 0, 2)),
    );
    if same_mtime {
        std::fs::File::options()
            .write(true)
            .open(&new)
            .expect("open")
            .set_modified(old_mtime)
            .expect("mtime");
    }
    lab
}

fn moved_record_pages(
    name: &str,
    cap: impl Fn(usize) -> Option<usize>,
    messages: bool,
) -> (Vec<u64>, Value) {
    let lab = moved_record_lab(name, messages, false);
    let measured = lab.quiet_length();
    let cap = cap(measured);
    lab.cap.set(cap);
    let first = lab.scan(true);
    if cap.is_none() && !messages {
        assert_eq!(
            lab.sent.get(),
            measured,
            "{name}: the dry run measures this lab's answer"
        );
    }
    let mut totals = vec![lab.total()];
    for _ in 0..10 {
        let page = lab.scan(true);
        totals.push(lab.total());
        if !lab.unfinished(&page) && page["messagesCut"] != true {
            break;
        }
    }
    (totals, first)
}

#[test]
fn a_tombstone_is_paged_ahead_of_the_file_that_holds_its_moved_records() {
    let mut orders = HashSet::new();
    for n in 0..64 {
        if n >= 12 && orders.len() == 2 {
            break;
        }
        let name = format!("dest{n}");
        let (whole, answer) = moved_record_pages(&name, |_| None, false);
        assert_eq!(whole, vec![53, 53], "{name}: one answer");
        let grave = grave_key(&answer).expect("a tombstone");
        let destination = answer["kinds"]["omp"]["fingerprints"]
            .as_object()
            .expect("prints")
            .keys()
            .find(|key| **key != grave)
            .expect("the destination")
            .clone();
        orders.insert(destination < grave);
        let (paged, first) = moved_record_pages(&name, |length| Some(length - 1), false);
        assert_eq!(first["kinds"]["omp"]["partial"], true, "{name}: {first}");
        assert!(
            grave_key(&first).is_some(),
            "{name}: the tombstone comes first: {first}"
        );
        assert_eq!(
            first["kinds"]["omp"]["fingerprints"]
                .as_object()
                .map(|prints| prints.len()),
            Some(1),
            "{name}: {first}"
        );
        assert!(
            paged.iter().all(|total| *total <= 53),
            "{name}: never counted twice: {paged:?}"
        );
        assert_eq!(paged.last(), Some(&53), "{name}: {paged:?}");
        for less in [1, 300, 600, 900] {
            let (pages, _) = moved_record_pages(&name, |length| Some(length - less), true);
            assert!(
                pages.iter().all(|total| *total <= 53),
                "{name} with messages, cap less {less}: never counted twice: {pages:?}"
            );
            assert_eq!(pages.last(), Some(&53), "{name} less {less}: {pages:?}");
        }
    }
    assert_eq!(orders.len(), 2, "both key orders were covered");
}

fn moved_record_after_a_cut(
    short_of_whole: Option<usize>,
    messages: bool,
    same_mtime: bool,
    lines: u64,
) -> Vec<u64> {
    let lab = moved_record_lab("dest", messages, same_mtime);
    lab.cap
        .set(short_of_whole.map(|less| lab.quiet_length() - less));
    lab.scan_lines(true, Some(lines));
    let mut totals = vec![lab.total()];
    for _ in 0..10 {
        let page = lab.scan(true);
        totals.push(lab.total());
        if !lab.unfinished(&page) && page["truncated"] != true && page["messagesCut"] != true {
            break;
        }
    }
    totals
}

#[test]
fn a_moved_record_counts_once_whichever_line_a_cut_stops_at() {
    for same_mtime in [false, true] {
        for messages in [false, true] {
            for short in [None, Some(1), Some(300)] {
                for lines in 1..=3 {
                    let totals = moved_record_after_a_cut(short, messages, same_mtime, lines);
                    let case = format!(
                        "same mtime {same_mtime}, messages {messages}, cap short of whole by {short:?}, cut after line {lines}"
                    );
                    assert!(
                        totals.iter().all(|total| *total <= 53),
                        "{case}: never counted twice: {totals:?}"
                    );
                    assert_eq!(totals.last(), Some(&53), "{case}: {totals:?}");
                }
            }
        }
    }
}

fn hold_record_index(lab: &Lab) -> std::fs::File {
    std::fs::create_dir_all(lab.records_dir()).expect("records dir");
    let lock = std::fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lab.records_dir().join("lock"))
        .expect("lock file");
    lock.try_lock().expect("the record index is free");
    lock
}

#[test]
fn a_scan_that_finds_the_record_index_busy_leaves_a_deleted_file_for_the_next_scan() {
    let lab = Lab::new();
    let file = lab
        .sessions("project")
        .join("2026-12-17T10-00-00_gone.jsonl");
    lab.write(
        &file,
        &(lab.record(37, "first-turn", 0, 0) + &lab.record(5, "second-turn", 0, 1)),
    );
    lab.scan(true);
    assert_eq!(lab.total(), 42);
    std::fs::remove_file(&file).expect("delete");
    let busy = {
        let _held = hold_record_index(&lab);
        lab.scan(true)
    };
    assert_eq!(busy["kinds"]["omp"]["state"], "pending", "{busy}");
    assert_eq!(lab.total(), 42, "a busy index drops nothing: {busy}");
    let free = lab.scan(true);
    assert_eq!(lab.graves(&free), 1, "{free}");
    assert!(!lab.partial(&free), "{free}");
    assert_eq!(lab.total(), 42, "the deleted file keeps its hours");
}

#[test]
fn a_busy_record_index_between_the_pages_of_a_tombstone_loses_none_of_its_rows() {
    let lab = moved_record_lab("dest", false, false);
    lab.cap.set(Some(lab.quiet_length() - 1));
    let first = lab.scan(true);
    assert!(
        grave_key(&first).is_some(),
        "the tombstone comes first: {first}"
    );
    assert!(lab.partial(&first), "{first}");
    let mut totals = vec![lab.total()];
    {
        let _held = hold_record_index(&lab);
        lab.scan(true);
        totals.push(lab.total());
    }
    for _ in 0..10 {
        let page = lab.scan(true);
        totals.push(lab.total());
        if !lab.unfinished(&page) && page["truncated"] != true {
            break;
        }
    }
    assert!(
        totals.iter().all(|total| *total <= 53),
        "never counted twice: {totals:?}"
    );
    assert_eq!(totals.last(), Some(&53), "{totals:?}");
}

#[test]
fn a_tombstone_whose_rows_span_pages_delivers_them_once() {
    let lab = Lab::new();
    let file = lab
        .sessions("project")
        .join("2026-12-17T10-00-00_long.jsonl");
    let text: String = (0..60)
        .map(|n| lab.record(n + 1, &format!("turn-{n}"), 0, -5 * n as i64))
        .collect();
    lab.write(&file, &text);
    lab.scan(true);
    let whole = lab.total();
    assert_eq!(whole, (1..=60).sum::<u64>());
    std::fs::remove_file(&file).expect("delete");
    lab.cap.set(Some(6_000));
    let mut pages = 0;
    loop {
        let page = lab.scan(true);
        pages += 1;
        assert!(lab.total() <= whole, "page {pages}: {}", lab.total());
        if !lab.unfinished(&page) {
            break;
        }
        assert!(pages < 40, "{page}");
    }
    assert!(pages > 1, "the tombstone needed more than one page");
    assert_eq!(lab.total(), whole);
    lab.cap.set(None);
    let again = lab.scan(true);
    assert_eq!(lab.graves(&again), 1, "{again}");
    assert_eq!(
        lab.total(),
        whole,
        "an unchanged tombstone keeps every page"
    );
}

fn views_after_a_deletion(indexed: bool) -> (Value, Value, u64) {
    let lab = Lab::new();
    let kept = lab
        .sessions("project")
        .join("2026-12-17T09-00-00_kept.jsonl");
    lab.write(&kept, &lab.record(5, "kept-turn", 0, -1));
    let file = lab
        .sessions("project")
        .join("2026-12-17T10-00-00_gone.jsonl");
    lab.write(&file, &lab.record(37, "turn-1", 0, 0));
    lab.scan(indexed);
    std::fs::remove_file(&file).expect("delete");
    let gone = lab.scan(indexed);
    assert_eq!(lab.graves(&gone), usize::from(indexed), "{gone}");
    let query = json!({"fromMs": lab.cutoff(), "toMs": lab.now + HOUR}).to_string();
    let mut sources = aac_store::ops::call(&lab.store, "activitySources", &query).expect("sources")
        ["sources"]
        .clone();
    for source in sources.as_array_mut().expect("sources") {
        let source = source.as_object_mut().expect("a source");
        for timing in [
            "oldestMs",
            "newestMs",
            "lastReadMs",
            "lastCompleteMs",
            "usageEvents",
            "covered",
        ] {
            source.remove(timing);
        }
    }
    let mut states = json!(*lab.states.borrow());
    for state in states.as_array_mut().expect("states") {
        state.as_object_mut().expect("a state").remove("lastScanAt");
    }
    (sources, states, lab.total())
}

#[test]
fn a_tombstone_changes_no_file_count_status_or_source_row() {
    let (sources, states, kept) = views_after_a_deletion(true);
    let (today_sources, today_states, today) = views_after_a_deletion(false);
    assert_eq!(sources, today_sources, "the Analytics source list");
    assert_eq!(states, today_states, "Status and diagnostics");
    assert_eq!((kept, today), (42, 5), "only the kept usage differs");
}

#[test]
fn a_rewritten_codex_conversation_deleted_mid_reread_keeps_the_old_turns_and_the_new_prefix() {
    let lab = Lab::of("codex");
    let session = "cccccccc-0000-0000-0000-000000000003";
    let path = lab.codex_path(session);
    lab.write(&path, &lab.codex(session, &[(0, 300)]));
    lab.scan(true);
    assert_eq!(lab.total(), 300);
    let turns = [
        (1, 23),
        (1, 5),
        (2, 7),
        (2, 11),
        (3, 13),
        (3, 17),
        (4, 19),
        (4, 29),
    ];
    let text = lab
        .codex(session, &turns)
        .replacen("/home/u/p", "/home/u/q", 1);
    lab.write(&path, &text);
    let cut = lab.scan_lines(true, Some(4));
    assert!(lab.partial(&cut), "an interrupted read: {cut}");
    let prefix: u64 = cut["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["i"].as_u64().expect("input"))
        .sum();
    let whole: u64 = turns.iter().map(|(_, input)| input).sum();
    assert!(prefix > 0 && prefix < whole, "{cut}");
    std::fs::remove_file(&path).expect("delete");
    let gone = lab.scan(true);
    assert_eq!(lab.graves(&gone), 1, "{gone}");
    assert_eq!(
        lab.total(),
        300 + prefix,
        "the turns from before the rewrite and the new prefix both stay"
    );
}

#[cfg(unix)]
#[test]
fn a_tombstone_is_never_settled_and_keeps_its_rows() {
    for incomplete in [false, true] {
        let lab = Lab::new();
        lab.settled_before.set((lab.now + DAY) as u64);
        let kept = lab
            .sessions("project")
            .join("2026-12-17T09-00-00_kept.jsonl");
        lab.write(&kept, &lab.record(5, "kept-turn", 0, -1));
        let file = lab
            .sessions("project")
            .join("2026-12-17T10-00-00_gone.jsonl");
        lab.write(&file, &lab.record(37, "turn-1", 0, 0));
        lab.scan(true);
        lab.scan(true);
        assert_eq!(lab.total(), 42);
        std::fs::remove_file(&file).expect("delete");
        let gone = lab.scan(true);
        assert_eq!(lab.graves(&gone), 1, "{gone}");
        let blocked = lab.sessions("blocked");
        let block = incomplete.then(|| {
            lab.write(
                &blocked.join("2026-12-17T08-00-00_other.jsonl"),
                &lab.record(3, "blocked-turn", 0, -2),
            );
            lab.scan(true);
            Blocked::new(&blocked)
        });
        for round in 0..3 {
            let answer = lab.scan(true);
            let grave = answer["kinds"]["omp"]["fingerprints"]
                .as_object()
                .and_then(|prints| {
                    prints.values().find(|print| {
                        print["head"]
                            .as_str()
                            .is_some_and(|head| head.starts_with("aac-gone-v1:"))
                    })
                })
                .cloned()
                .unwrap_or_default();
            assert!(grave.get("pathKey").is_none(), "{grave}");
            assert!(grave.get("settledConfirmed").is_none(), "{answer}");
            assert_eq!(
                lab.total(),
                42 + 3 * u64::from(incomplete),
                "incomplete {incomplete}, round {round}"
            );
        }
        drop(block);
    }
}

#[test]
fn a_deleted_grok_session_keeps_its_hours() {
    let lab = Lab::of("grok");
    let gone = lab.grok_session("g-gone", None, &[("t-1", 30, 0), ("t-2", 12, 1)]);
    lab.grok_session("g-kept", None, &[("t-3", 5, 0)]);
    lab.scan(true);
    assert_eq!(lab.total(), 47);
    std::fs::remove_dir_all(&gone).expect("delete");
    let deleted = lab.scan(true);
    assert_eq!(lab.graves(&deleted), 1, "{deleted}");
    assert!(!lab.partial(&deleted), "{deleted}");
    assert_eq!(lab.total(), 47, "the deleted session's hours stay");
    let again = lab.scan(true);
    assert_eq!(lab.graves(&again), 1, "{again}");
    assert_eq!(lab.total(), 47);
}

#[test]
fn a_deleted_grok_session_without_the_record_index_is_dropped_as_today() {
    let lab = Lab::of("grok");
    let gone = lab.grok_session("g-gone", None, &[("t-1", 30, 0)]);
    lab.grok_session("g-kept", None, &[("t-3", 5, 0)]);
    lab.scan(false);
    std::fs::remove_dir_all(&gone).expect("delete");
    let deleted = lab.scan(false);
    assert_eq!(lab.graves(&deleted), 0, "{deleted}");
    assert_eq!(lab.total(), 5);
}

#[test]
fn a_deleted_grok_fork_parent_counts_each_copied_turn_once() {
    let lab = Lab::of("grok");
    let parent = lab.grok_session("g-parent", None, &[("t-1", 30, 0), ("t-2", 12, 1)]);
    lab.grok_session(
        "g-fork",
        Some("g-parent"),
        &[("t-1", 30, 0), ("t-2", 12, 1), ("t-3", 7, 2)],
    );
    lab.scan(true);
    assert_eq!(lab.total(), 49);
    std::fs::remove_dir_all(&parent).expect("delete the parent");
    let deleted = lab.scan(true);
    assert_eq!(
        lab.graves(&deleted),
        0,
        "every parent turn lives on in the fork: {deleted}"
    );
    assert!(!lab.partial(&deleted), "{deleted}");
    assert_eq!(lab.total(), 49, "the copied turns count once");
}

#[test]
fn a_deleted_grok_fork_keeps_its_own_turns_in_its_parents_group() {
    let lab = Lab::of("grok");
    lab.grok_session("g-parent", None, &[("t-1", 30, 0)]);
    let fork = lab.grok_session("g-fork", Some("g-parent"), &[("t-1", 30, 0), ("t-3", 7, 2)]);
    lab.scan(true);
    assert_eq!(lab.total(), 37);
    std::fs::remove_dir_all(&fork).expect("delete the fork");
    let deleted = lab.scan(true);
    assert!(!lab.partial(&deleted), "{deleted}");
    assert_eq!(lab.total(), 37, "the fork's own turn stays once");
    lab.scan(true);
    assert_eq!(lab.total(), 37);
}

#[test]
fn a_renamed_grok_session_counts_once() {
    let lab = Lab::of("grok");
    let old = lab.grok_session("g-old", None, &[("t-1", 30, 0), ("t-2", 12, 1)]);
    lab.scan(true);
    assert_eq!(lab.total(), 42);
    std::fs::remove_dir_all(&old).expect("delete");
    lab.grok_session("g-new", None, &[("t-1", 30, 0), ("t-2", 12, 1)]);
    let moved = lab.scan(true);
    assert_eq!(lab.graves(&moved), 0, "{moved}");
    assert_eq!(lab.total(), 42, "a moved session counts once");
}

#[test]
fn a_grok_turn_removed_inside_a_present_session_is_dropped_as_today() {
    let lab = Lab::of("grok");
    lab.grok_session("g-one", None, &[("t-1", 30, 0), ("t-2", 12, 1)]);
    lab.scan(true);
    assert_eq!(lab.total(), 42);
    lab.grok_session("g-one", None, &[("t-1", 30, 0)]);
    let rewritten = lab.scan(true);
    assert_eq!(lab.graves(&rewritten), 0, "{rewritten}");
    assert_eq!(lab.total(), 30);
}

#[test]
fn an_upgraded_grok_index_reads_unchanged_groups_again_before_it_keeps_deletions() {
    let lab = Lab::of("grok");
    let gone = lab.grok_session("g-gone", None, &[("t-1", 30, 0)]);
    lab.grok_session("g-kept", None, &[("t-3", 5, 0)]);
    lab.scan(false);
    let upgraded = lab.scan(true);
    assert!(!lab.partial(&upgraded), "{upgraded}");
    assert_eq!(lab.total(), 35);
    assert_eq!(
        lab.entries().len(),
        2,
        "both groups were read again for the index"
    );
    std::fs::remove_dir_all(&gone).expect("delete");
    let deleted = lab.scan(true);
    assert_eq!(lab.graves(&deleted), 1, "{deleted}");
    assert_eq!(lab.total(), 35);
}

#[test]
fn an_old_agent_scan_keeps_a_tombstone_until_a_new_agent_releases_it_with_the_window() {
    let lab = Lab::new();
    let file = lab
        .sessions("project")
        .join("2026-12-17T10-00-00_gone.jsonl");
    let other = lab
        .sessions("project")
        .join("2026-12-17T09-00-00_other.jsonl");
    let live = lab
        .sessions("project")
        .join("2026-12-17T11-00-00_live.jsonl");
    lab.write(&file, &lab.record(37, "turn-1", 0, 0));
    lab.write(&other, &lab.record(5, "other-turn", 0, -1));
    lab.write(&live, &lab.record(100, "live-turn", 0, 2));
    lab.scan(true);
    std::fs::remove_file(&file).expect("delete");
    let gone = lab.scan(true);
    assert_eq!(gone["reader"]["tombstones"], true, "{}", gone["reader"]);
    assert_eq!(lab.graves(&gone), 1, "{gone}");
    assert_eq!(lab.total(), 142);
    std::fs::remove_file(&other).expect("delete the other");
    let old = lab.scan(false);
    assert_eq!(
        old["reader"]["tombstones"],
        Value::Null,
        "{}",
        old["reader"]
    );
    assert!(!lab.partial(&old), "{old}");
    assert_eq!(
        lab.total(),
        137,
        "the tombstone stays; a file deleted under the old agent drops as before"
    );
    lab.scan(false);
    assert_eq!(lab.total(), 137, "a second old-agent scan keeps it too");
    let back = lab.scan(true);
    assert_eq!(lab.graves(&back), 1, "{back}");
    assert_eq!(lab.total(), 137, "the upgraded agent buries it again");
    lab.window.set(lab.at + HOUR);
    let aged = lab.scan(true);
    assert_eq!(lab.graves(&aged), 0, "{aged}");
    assert_eq!(
        lab.entries().len(),
        1,
        "only the live file's entry: {:?}",
        lab.entries()
    );
}

#[test]
fn a_tombstoned_file_restored_under_an_old_agent_counts_once() {
    let lab = Lab::new();
    let file = lab
        .sessions("project")
        .join("2026-12-17T10-00-00_back.jsonl");
    let text = lab.record(37, "turn-1", 0, 0);
    lab.write(&file, &text);
    lab.scan(true);
    std::fs::remove_file(&file).expect("delete");
    lab.scan(true);
    lab.write(&file, &text);
    let old = lab.scan(false);
    assert_eq!(lab.graves(&old), 0, "{old}");
    assert_eq!(lab.total(), 37, "the restored file replaces its tombstone");
    let new = lab.scan(true);
    assert_eq!(lab.graves(&new), 0, "{new}");
    assert_eq!(lab.total(), 37);
}

#[test]
fn a_tombstoned_turn_found_in_another_file_by_an_old_agent_counts_once_after_the_next_new_scan() {
    let lab = Lab::new();
    let file = lab
        .sessions("project")
        .join("2026-12-17T10-00-00_back.jsonl");
    let text = lab.record(37, "turn-1", 0, 0);
    lab.write(&file, &text);
    lab.scan(true);
    std::fs::remove_file(&file).expect("delete");
    lab.scan(true);
    let moved = lab
        .sessions("restored")
        .join("2026-12-17T10-00-00_back.jsonl");
    lab.write(&moved, &text);
    lab.scan(false);
    assert_eq!(
        lab.total(),
        74,
        "the bound: an old agent cannot tell the turn is the tombstone's"
    );
    let new = lab.scan(true);
    assert_eq!(lab.graves(&new), 0, "{new}");
    assert_eq!(lab.total(), 37, "the next new-agent scan counts it once");
}

fn source_view(lab: &Lab) -> (Value, Value, Value, u64) {
    let query = json!({"fromMs": lab.cutoff(), "toMs": lab.now + HOUR}).to_string();
    let answer = aac_store::ops::call(&lab.store, "activitySources", &query).expect("sources");
    let source = answer["sources"]
        .as_array()
        .expect("sources")
        .iter()
        .find(|source| source["tool"] == lab.kind)
        .cloned()
        .unwrap_or(Value::Null);
    (
        source["complete"].clone(),
        source["state"].clone(),
        source["cause"].clone(),
        lab.total(),
    )
}

fn deleted_session_view(
    bystander: Option<u64>,
    indexed: bool,
    left: Option<String>,
) -> (Value, Value, Value, u64) {
    let lab = Lab::new();
    if let Some(input) = bystander {
        let kept = lab
            .sessions("project")
            .join("2026-12-17T09-00-00_kept.jsonl");
        lab.write(&kept, &lab.record(input, "kept-turn", 0, -1));
    }
    let file = lab
        .sessions("project")
        .join("2026-12-17T10-00-00_gone.jsonl");
    lab.write(&file, &lab.record(42, "turn-1", 0, 0));
    lab.scan(indexed);
    std::fs::remove_file(&file).expect("delete");
    if let Some(text) = left {
        let other = lab
            .sessions("project")
            .join("2026-12-17T11-00-00_quiet.jsonl");
        lab.write(&other, &text);
    }
    lab.scan(indexed);
    lab.scan(indexed);
    source_view(&lab)
}

#[test]
fn deleting_the_only_session_file_keeps_its_hours_with_the_source_complete() {
    assert_eq!(
        deleted_session_view(None, true, None),
        (json!(true), json!("ok"), Value::Null, 42)
    );
}

#[test]
fn deleting_one_of_two_session_files_keeps_the_source_complete() {
    assert_eq!(
        deleted_session_view(Some(10), true, None),
        (json!(true), json!("ok"), Value::Null, 52)
    );
}

#[test]
fn deleting_the_only_session_file_without_the_record_index_leaves_no_usage() {
    assert_eq!(
        deleted_session_view(None, false, None),
        (json!(true), json!("no_usage"), Value::Null, 0)
    );
}

#[test]
fn a_kept_deletion_beside_a_file_without_usage_stays_unverified() {
    let lab = Lab::new();
    let quiet = json!({"type": "message", "id": "ask-1", "timestamp": lab.iso(1),
        "message": {"role": "user", "content": "hello"}})
    .to_string()
        + "\n";
    assert_eq!(
        deleted_session_view(None, true, Some(quiet)),
        (
            json!(false),
            json!("partial"),
            json!("freshness_unverified"),
            42
        )
    );
}

#[test]
fn deleting_the_sessions_folder_keeps_its_hours_with_the_source_complete() {
    let lab = Lab::new();
    let file = lab
        .sessions("project")
        .join("2026-12-17T10-00-00_gone.jsonl");
    lab.write(&file, &lab.record(42, "turn-1", 0, 0));
    lab.scan(true);
    std::fs::remove_dir_all(lab.root.join(".omp/agent/sessions")).expect("remove sessions folder");
    lab.scan(true);
    lab.scan(true);
    assert_eq!(
        source_view(&lab),
        (json!(true), json!("ok"), Value::Null, 42)
    );
    lab.window.set((lab.at.div_euclid(HOUR) + 1) * HOUR);
    let aged = lab.scan(true);
    assert_eq!(lab.graves(&aged), 0, "{aged}");
    let held = scan_state::Cache::load(&lab.store, "ubuntu")
        .expect("cache")
        .fingerprints
        .get("omp")
        .map_or(0, |prints| prints.len());
    assert_eq!(held, 0, "aged-out tombstone print must leave scan_state");
    assert_eq!(
        source_view(&lab),
        (json!(false), json!("not_installed"), Value::Null, 0)
    );
}

#[test]
fn a_partially_restored_file_delivered_before_a_cut_keeps_its_missing_turns() {
    for cut_scan in [true, false] {
        let lab = Lab::new();
        lab.messages.set(false);
        let dir = lab.sessions("project");
        let a = dir.join("2026-12-17T10-00-00_a.jsonl");
        let b = dir.join("2026-12-17T11-00-00_b.jsonl");
        lab.write(
            &a,
            &format!(
                "{}{}",
                lab.record(40, "t1", 0, 0),
                lab.record(60, "t2", 0, 1)
            ),
        );
        lab.write(&b, &lab.record(10, "tb0", 0, 0));
        lab.scan(true);
        assert_eq!(lab.total(), 110);

        std::fs::remove_file(&a).expect("delete a");
        let buried = lab.scan(true);
        assert_eq!(lab.graves(&buried), 1, "{buried}");
        assert_eq!(lab.total(), 110);

        lab.write(&a, &lab.record(60, "t2", 0, 1));
        let mut b_text = String::new();
        for i in 0..20 {
            b_text.push_str(&lab.record(10, &format!("tb{i}"), 0, 0));
        }
        lab.write(&b, &b_text);
        let a_time = std::time::SystemTime::now() - std::time::Duration::from_secs(10);
        let b_time = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        std::fs::File::options()
            .write(true)
            .open(&a)
            .expect("open a")
            .set_modified(a_time)
            .expect("mtime a");
        std::fs::File::options()
            .write(true)
            .open(&b)
            .expect("open b")
            .set_modified(b_time)
            .expect("mtime b");

        let a_key = aac_usage::util::filekey("omp", &aac_usage::util::realpath(&a));
        let scan3 = lab.scan_lines(true, cut_scan.then_some(3));
        let a_delivered = scan3["kinds"]["omp"]["fingerprints"]
            .as_object()
            .is_some_and(|map| {
                map.get(&a_key)
                    .is_some_and(|p| p["size"].as_u64().unwrap_or(0) > 0)
            });
        assert!(
            a_delivered,
            "cut={cut_scan}: a must be delivered in scan 3: {scan3}"
        );
        if cut_scan {
            assert!(lab.partial(&scan3), "cut scan must report partial: {scan3}");
            let (complete, state, _, mid_total) = source_view(&lab);
            assert_eq!(
                complete,
                json!(false),
                "never complete while held for reread"
            );
            assert_ne!(state, json!("ok"), "never ok while held for reread");
            assert_eq!(mid_total, 110, "missing turn stays counted during cut scan");
        } else {
            assert_eq!(
                source_view(&lab),
                (json!(true), json!("ok"), Value::Null, 300)
            );
        }

        let scan4 = lab.scan(true);
        assert_eq!(lab.graves(&scan4), 0, "cut={cut_scan}: {scan4}");
        assert_eq!(
            source_view(&lab),
            (json!(true), json!("ok"), Value::Null, 300),
            "cut={cut_scan}: missing turn must survive uncut scan"
        );
        lab.scan(true);
        assert_eq!(
            source_view(&lab),
            (json!(true), json!("ok"), Value::Null, 300),
            "cut={cut_scan}: unchanged follow-up stays at 300"
        );
    }
}

#[test]
fn a_record_carried_in_a_cut_scan_and_moved_elsewhere_counts_once_after_reread() {
    let lab = Lab::new();
    lab.messages.set(false);
    let dir = lab.sessions("project");
    let a = dir.join("2026-12-17T10-00-00_a.jsonl");
    let b = dir.join("2026-12-17T11-00-00_b.jsonl");
    let c = dir.join("2026-12-17T12-00-00_c.jsonl");
    lab.write(
        &a,
        &format!(
            "{}{}",
            lab.record(40, "t1", 0, 0),
            lab.record(60, "t2", 0, 1)
        ),
    );
    lab.write(&b, &lab.record(10, "tb0", 0, 0));
    lab.scan(true);
    assert_eq!(lab.total(), 110);

    std::fs::remove_file(&a).expect("delete a");
    let buried = lab.scan(true);
    assert_eq!(lab.graves(&buried), 1, "{buried}");
    assert_eq!(lab.total(), 110);

    lab.write(&a, &lab.record(60, "t2", 0, 1));
    let mut b_text = String::new();
    for i in 0..20 {
        b_text.push_str(&lab.record(10, &format!("tb{i}"), 0, 0));
    }
    lab.write(&b, &b_text);
    lab.write(&c, &lab.record(40, "t1", 0, 0));
    let now = std::time::SystemTime::now();
    for (path, age) in [(&a, 10u64), (&b, 30u64), (&c, 60u64)] {
        std::fs::File::options()
            .write(true)
            .open(path)
            .expect("open")
            .set_modified(now - std::time::Duration::from_secs(age))
            .expect("mtime");
    }

    let a_key = aac_usage::util::filekey("omp", &aac_usage::util::realpath(&a));
    let cut = lab.scan_lines(true, Some(3));
    assert!(lab.partial(&cut), "cut scan must be partial: {cut}");
    let a_cut_rows: u64 = cut["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .filter(|row| row["k"] == "omp" && row["f"] == a_key)
        .map(|row| row["i"].as_u64().expect("input"))
        .sum();
    assert_eq!(
        a_cut_rows, 100,
        "cut scan must carry missing turn t1 on a before c is read: {cut}"
    );
    let (complete, state, _, mid_total) = source_view(&lab);
    assert_eq!(complete, json!(false));
    assert_ne!(state, json!("ok"));
    assert_eq!(mid_total, 110, "carried turn counts once during cut");

    let reread = lab.scan(true);
    assert_eq!(lab.graves(&reread), 0, "{reread}");
    assert_eq!(
        source_view(&lab),
        (json!(true), json!("ok"), Value::Null, 300),
        "carried then moved turn must count once after reread"
    );
    lab.scan(true);
    assert_eq!(
        source_view(&lab),
        (json!(true), json!("ok"), Value::Null, 300)
    );
}

#[test]
fn many_absent_unrecorded_unstored_prints_are_forgotten_alongside_real_tombstones() {
    let lab = Lab::new();
    lab.messages.set(false);
    let dir = lab.sessions("project");
    let kept = dir.join("2026-12-17T10-00-00_kept.jsonl");
    let deleted = dir.join("2026-12-17T11-00-00_deleted.jsonl");
    lab.write(&kept, &lab.record(100, "kept-1", 0, 0));
    lab.write(&deleted, &lab.record(250, "gone-1", 0, 1));
    lab.scan(true);
    assert_eq!(lab.total(), 350);

    let mut cache = scan_state::Cache::load(&lab.store, "ubuntu").expect("load cache");
    let prints = cache.fingerprints.get_mut("omp").expect("omp prints");
    for i in 0..500u64 {
        let key: std::sync::Arc<str> = format!("{i:064x}").into();
        let value = json!({
            "newestUsageMs": lab.at,
            "size": 4096 + i,
            "mtimeMs": lab.at,
            "head": format!("{:064x}", i + 10_000),
            "tail": format!("{:064x}", i + 20_000),
        });
        prints.insert(key, scan_print::Print::from_value(&value));
    }
    cache
        .save(&lab.store, "ubuntu")
        .expect("save absent prints");
    assert_eq!(
        scan_state::Cache::load(&lab.store, "ubuntu")
            .expect("check saved")
            .fingerprints["omp"]
            .len(),
        502
    );

    std::fs::remove_file(&deleted).expect("remove deleted omp file");
    let answer = lab.scan(true);
    assert_eq!(lab.graves(&answer), 1, "{answer}");
    assert_eq!(
        source_view(&lab),
        (json!(true), json!("ok"), Value::Null, 350)
    );
    let held = scan_state::Cache::load(&lab.store, "ubuntu")
        .expect("reload cache")
        .fingerprints["omp"]
        .len();
    assert_eq!(
        held, 2,
        "absent unrecorded unstored prints must be forgotten while kept file and real tombstone remain"
    );
}

#[test]
fn an_output_cap_stop_after_whole_delivery_keeps_missing_records_and_unvisited_files() {
    for moved_to_unvisited in [false, true] {
        let lab = Lab::new();
        lab.messages.set(false);
        let dir = lab.sessions("project");
        let a = (0..64usize)
            .map(|k| dir.join(format!("2026-12-17T10-00-{k:02}_a{k:02}.jsonl")))
            .min_by_key(|p| aac_usage::util::filekey("omp", &aac_usage::util::realpath(p)))
            .expect("min a");
        lab.write(
            &a,
            &format!(
                "{}{}",
                lab.record(40, "t1", 0, 0),
                lab.record(60, "t2", 0, 1)
            ),
        );
        let mut rest = Vec::new();
        for i in 0..16usize {
            let path = dir.join(format!("2026-12-17T11-{i:02}-00_c{i:02}.jsonl"));
            lab.write(&path, &lab.record(10, &format!("c{i}-0"), 0, 0));
            rest.push(path);
        }
        lab.scan(true);
        assert_eq!(lab.total(), 260);

        std::fs::remove_file(&a).expect("delete a");
        let buried = lab.scan(true);
        assert_eq!(lab.graves(&buried), 1, "{buried}");
        assert_eq!(lab.total(), 260);

        lab.write(&a, &lab.record(60, "t2", 0, 1));
        let mut extras = Vec::new();
        for i in 0..16usize {
            let path = dir.join(format!("2026-12-17T12-{i:02}-00_n{i:02}.jsonl"));
            let mut body = String::new();
            for h in 0..6i64 {
                body.push_str(&lab.record(5, &format!("n{i}-{h}"), 0, h));
            }
            lab.write(&path, &body);
            extras.push(path);
        }
        if moved_to_unvisited {
            let last = rest.last().expect("last");
            lab.write(
                last,
                &format!(
                    "{}{}",
                    lab.record(10, "c15-0", 0, 0),
                    lab.record(40, "t1", 0, 0)
                ),
            );
        }
        let now = std::time::SystemTime::now();
        std::fs::File::options()
            .write(true)
            .open(&a)
            .expect("open a")
            .set_modified(now - std::time::Duration::from_secs(5))
            .expect("mtime a");
        for (i, path) in extras.iter().enumerate() {
            std::fs::File::options()
                .write(true)
                .open(path)
                .expect("open n")
                .set_modified(now - std::time::Duration::from_secs(10 + i as u64 * 5))
                .expect("mtime n");
        }
        for (i, path) in rest.iter().enumerate() {
            std::fs::File::options()
                .write(true)
                .open(path)
                .expect("open c")
                .set_modified(now - std::time::Duration::from_secs(200 + i as u64 * 5))
                .expect("mtime c");
        }

        let a_key = aac_usage::util::filekey("omp", &aac_usage::util::realpath(&a));
        let last_key = aac_usage::util::filekey(
            "omp",
            &aac_usage::util::realpath(rest.last().expect("last")),
        );
        let last_rec = lab
            .records_dir()
            .join(aac_usage::kind_folder("omp"))
            .join(format!("{last_key}.rec"));
        assert!(
            last_rec.exists(),
            "last file must have a stored record file"
        );

        lab.cap.set(Some(12_000));
        let cut = lab.scan(true);
        assert_eq!(cut["truncated"], true, "moved={moved_to_unvisited}: {cut}");
        assert!(lab.partial(&cut), "moved={moved_to_unvisited}: {cut}");
        assert!(
            cut["kinds"]["omp"]["fingerprints"].get(&a_key).is_some(),
            "moved={moved_to_unvisited}: a must be delivered in the cut pass: {cut}"
        );
        assert!(
            cut["kinds"]["omp"]["fingerprints"].get(&last_key).is_none(),
            "moved={moved_to_unvisited}: oldest file must be unvisited in the cut pass: {cut}"
        );
        assert_eq!(
            lab.graves(&cut),
            0,
            "unvisited files must not become tombstones: {cut}"
        );
        assert!(
            last_rec.exists(),
            "unvisited file's record file must stay on disk"
        );
        let held_mid = scan_state::Cache::load(&lab.store, "ubuntu")
            .expect("mid cache")
            .fingerprints["omp"]
            .len();
        assert!(
            held_mid >= 17,
            "unvisited files must not be forgotten: {held_mid}"
        );
        let (complete, state, _, _) = source_view(&lab);
        assert_eq!(complete, json!(false));
        assert_ne!(state, json!("ok"));

        let mut finished = false;
        for _ in 0..40 {
            let page = lab.scan(true);
            let (done, st, _, _) = source_view(&lab);
            if done == json!(true) && st == json!("ok") && !lab.partial(&page) {
                finished = true;
                break;
            }
        }
        assert!(
            finished,
            "moved={moved_to_unvisited}: capped resume did not finish"
        );
        let expected = 100 + 16 * 10 + 16 * 30;
        assert_eq!(
            source_view(&lab),
            (json!(true), json!("ok"), Value::Null, expected),
            "moved={moved_to_unvisited}: every file read and missing record counted once"
        );
        let held_end = scan_state::Cache::load(&lab.store, "ubuntu")
            .expect("end cache")
            .fingerprints["omp"]
            .len();
        assert_eq!(held_end, 33);
    }
}

fn store_columns(lab: &Lab) -> (u64, u64, u64, u64, u64) {
    let query = json!({"fromMs": lab.cutoff(), "toMs": lab.now + HOUR}).to_string();
    let answer = aac_store::ops::call(&lab.store, "activityRange", &query).expect("range");
    answer["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .fold((0, 0, 0, 0, 0), |acc, row| {
            (
                acc.0 + row[5].as_u64().unwrap_or(0),
                acc.1 + row[6].as_u64().unwrap_or(0),
                acc.2 + row[7].as_u64().unwrap_or(0),
                acc.3 + row[8].as_u64().unwrap_or(0),
                acc.4 + row[12].as_u64().unwrap_or(0),
            )
        })
}

fn agy_varint(mut value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    while value >= 128 {
        out.push((value as u8 & 127) | 128);
        value >>= 7;
    }
    out.push(value as u8);
    out
}

fn agy_number(field: u64, value: u64) -> Vec<u8> {
    [agy_varint(field * 8), agy_varint(value)].concat()
}

fn agy_bytes(field: u64, value: &[u8]) -> Vec<u8> {
    [
        agy_varint(field * 8 + 2),
        agy_varint(value.len() as u64),
        value.to_vec(),
    ]
    .concat()
}

fn agy_step_blob(id: &str, at: i64, input: u64, output: u64) -> Vec<u8> {
    let model = [agy_bytes(12, b"claude-opus-4-6"), agy_number(1, 1026)].concat();
    let usage = [
        agy_number(1, 0),
        agy_number(2, input),
        agy_number(3, output),
        agy_bytes(11, id.as_bytes()),
    ]
    .concat();
    let stamp = [
        agy_number(1, (at / 1000) as u64),
        agy_number(2, (at % 1000) as u64 * 1_000_000),
    ]
    .concat();
    [
        agy_bytes(24, &model),
        agy_bytes(9, &usage),
        agy_bytes(8, &stamp),
    ]
    .concat()
}

fn setup_devin_db(lab: &Lab) -> PathBuf {
    let db = lab.root.join(".local/share/devin/cli/sessions.db");
    std::fs::create_dir_all(db.parent().expect("parent")).expect("dir");
    rusqlite::Connection::open(&db)
        .expect("devin db")
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS sessions (id TEXT PRIMARY KEY, working_directory TEXT, model TEXT);
             CREATE TABLE IF NOT EXISTS message_nodes (row_id INTEGER PRIMARY KEY, session_id TEXT,
               chat_message TEXT, created_at INTEGER);
             INSERT OR IGNORE INTO sessions VALUES ('s-devin', '/home/u/proj', 'swe-2-max');",
        )
        .expect("schema");
    db
}

fn put_devin_reply(db: &Path, row_id: i64, id: &str, at: i64, input: u64, output: u64) {
    let message = json!({
        "message_id": id,
        "role": "assistant",
        "metadata": {
            "created_at": aac_usage::util::iso_from_ms(at),
            "generation_model": "swe-2-max",
            "request_id": format!("req-{id}"),
            "metrics": {
                "input_tokens": input,
                "output_tokens": output,
                "cache_read_tokens": 0,
                "cache_creation_tokens": 0
            }
        }
    });
    rusqlite::Connection::open(db)
        .expect("open")
        .execute(
            "INSERT INTO message_nodes (row_id, session_id, chat_message, created_at) VALUES (?1, 's-devin', ?2, ?3)",
            rusqlite::params![row_id, message.to_string(), at / 1000],
        )
        .expect("insert");
}

fn setup_cursor_db(lab: &Lab, project: &str) -> PathBuf {
    let db = lab.root.join(format!(
        ".cursor/projects/{project}/sdk-agent-store/store/index.db"
    ));
    std::fs::create_dir_all(db.parent().expect("parent")).expect("dir");
    rusqlite::Connection::open(&db)
        .expect("cursor db")
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS runs (run_id TEXT, agent_id TEXT, model TEXT, started_at TEXT,
              finished_at TEXT, usage_json TEXT);",
        )
        .expect("schema");
    db
}

fn put_cursor_run(db: &Path, id: &str, at: i64, input: u64, output: u64) {
    let usage = json!({
        "inputTokens": input,
        "outputTokens": output,
        "cacheReadTokens": 0,
        "cacheWriteTokens": 0,
        "totalTokens": input + output
    });
    rusqlite::Connection::open(db)
        .expect("open")
        .execute(
            "INSERT INTO runs VALUES (?1, 'agent-one', 'fixture-model', ?2, ?2, ?3)",
            rusqlite::params![id, aac_usage::util::iso_from_ms(at), usage.to_string()],
        )
        .expect("insert");
}

fn setup_agy_db(lab: &Lab, name: &str) -> PathBuf {
    let db = lab
        .root
        .join(format!(".gemini/antigravity/conversations/{name}.db"));
    std::fs::create_dir_all(db.parent().expect("parent")).expect("dir");
    rusqlite::Connection::open(&db)
        .expect("agy db")
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS steps (idx INTEGER, metadata BLOB);
             CREATE TABLE IF NOT EXISTS trajectory_metadata_blob (data BLOB);",
        )
        .expect("schema");
    db
}

fn put_agy_step(db: &Path, idx: i64, id: &str, at: i64, input: u64, output: u64) {
    rusqlite::Connection::open(db)
        .expect("open")
        .execute(
            "INSERT INTO steps VALUES (?1, ?2)",
            rusqlite::params![idx, agy_step_blob(id, at, input, output)],
        )
        .expect("insert");
}

fn assert_no_read_failures(answer: &Value, kind: &str, label: &str) {
    assert!(
        answer["kinds"][kind].get("readFailures").is_none(),
        "{kind} {label} had readFailures: {answer}"
    );
}

#[test]
fn upgrade_from_462_state_preserves_every_tool_through_central_and_store() {
    let older_h = -5 * 24;
    for messages in [false, true] {
        for kind in [
            "claude",
            "codex",
            "omp",
            "muse",
            "vibe",
            "grok",
            "devin",
            "cursor",
            "antigravity",
        ] {
            let lab = Lab::of(kind);
            lab.messages.set(messages);
            let (primary, older, mut exp_in, mut exp_out, mut exp_ev) = match kind {
                "claude" => {
                    let dir = lab.dir(".claude/projects/-work");
                    let primary = dir.join("recent.jsonl");
                    let older = dir.join("older.jsonl");
                    let extra = dir.join("empty-candidate.jsonl");
                    lab.write(
                        &primary,
                        &(lab.claude("s-rec", "m-r1", 120, 0)
                            + &lab.claude("s-rec", "m-r2", 80, 1)),
                    );
                    lab.write(&older, &lab.claude("s-old", "m-o1", 60, older_h));
                    lab.write(&extra, &lab.claude("s-emp", "m-e1", 40, 0));
                    (primary, older, 300u64, 4u64, 4u64)
                }
                "codex" => {
                    let primary = lab.codex_path("11111111-1111-1111-1111-111111111111");
                    let older = lab.codex_path("22222222-2222-2222-2222-222222222222");
                    let extra = lab.codex_path("33333333-3333-3333-3333-333333333333");
                    lab.write(
                        &primary,
                        &lab.codex("11111111-1111-1111-1111-111111111111", &[(0, 120), (1, 80)]),
                    );
                    lab.write(
                        &older,
                        &lab.codex("22222222-2222-2222-2222-222222222222", &[(older_h, 60)]),
                    );
                    lab.write(
                        &extra,
                        &lab.codex("33333333-3333-3333-3333-333333333333", &[(0, 40)]),
                    );
                    (primary, older, 300, 3, 4)
                }
                "omp" => {
                    let dir = lab.sessions("proj");
                    let primary = dir.join("2026-12-20T10-00-00_recent.jsonl");
                    let older = dir.join("2026-12-15T10-00-00_older.jsonl");
                    let extra = dir.join("2026-12-20T11-00-00_extra.jsonl");
                    lab.write(
                        &primary,
                        &(lab.record(120, "o-r1", 0, 0) + &lab.record(80, "o-r2", 0, 1)),
                    );
                    lab.write(&older, &lab.record(60, "o-o1", 0, older_h));
                    lab.write(&extra, &lab.record(40, "o-e1", 0, 0));
                    (primary, older, 300, 4, 4)
                }
                "muse" => {
                    let primary = lab
                        .dir(".local/share/muse/sessions/recent")
                        .join("session.jsonl");
                    let older = lab
                        .dir(".local/share/muse/sessions/older")
                        .join("session.jsonl");
                    let extra = lab
                        .dir(".local/share/muse/sessions/extra")
                        .join("session.jsonl");
                    lab.write(&primary, &(lab.muse(120, 0) + &lab.muse(80, 1)));
                    lab.write(&older, &lab.muse(60, older_h));
                    lab.write(&extra, &lab.muse(40, 0));
                    (primary, older, 300, 4, 4)
                }
                "vibe" => {
                    let primary = lab.vibe_session("v-recent");
                    let older = lab.vibe_session("v-older");
                    let extra = lab.vibe_session("v-extra");
                    lab.write(
                        &primary,
                        &(lab.vibe("va-1", 120, 0) + &lab.vibe("va-2", 80, 1)),
                    );
                    lab.write(&older, &lab.vibe("vo-1", 60, older_h));
                    lab.write(&extra, &lab.vibe("ve-1", 40, 0));
                    (primary, older, 300, 4, 4)
                }
                "grok" => {
                    let primary =
                        lab.grok_session("g-recent", None, &[("gt-1", 120, 0), ("gt-2", 80, 1)]);
                    let older = lab.grok_session("g-older", None, &[("go-1", 60, older_h)]);
                    let _extra = lab.grok_session("g-extra", None, &[("ge-1", 40, 0)]);
                    (primary, older, 300, 4, 4)
                }
                "devin" => {
                    let primary = setup_devin_db(&lab);
                    put_devin_reply(&primary, 1, "dv-1", lab.at, 120, 10);
                    put_devin_reply(&primary, 2, "dv-2", lab.at + HOUR, 80, 10);
                    put_devin_reply(&primary, 3, "dv-3", lab.at + older_h * HOUR, 60, 10);
                    (primary, PathBuf::new(), 260, 30, 3)
                }
                "cursor" => {
                    let primary = setup_cursor_db(&lab, "p-recent");
                    let older = setup_cursor_db(&lab, "p-older");
                    put_cursor_run(&primary, "cr-1", lab.at, 120, 20);
                    put_cursor_run(&primary, "cr-2", lab.at + HOUR, 80, 20);
                    put_cursor_run(&older, "co-1", lab.at + older_h * HOUR, 60, 20);
                    (primary, older, 260, 60, 3)
                }
                "antigravity" => {
                    let primary = setup_agy_db(&lab, "ag-recent");
                    let older = setup_agy_db(&lab, "ag-older");
                    put_agy_step(&primary, 1, "ag-1", lab.at, 120, 7);
                    put_agy_step(&primary, 2, "ag-2", lab.at + HOUR, 80, 7);
                    put_agy_step(&older, 1, "ag-o1", lab.at + older_h * HOUR, 60, 7);
                    (primary, older, 260, 21, 3)
                }
                _ => unreachable!(),
            };

            let base_462 = lab.scan(false);
            assert_no_read_failures(&base_462, kind, "462-seed");
            assert_eq!(
                store_columns(&lab),
                (exp_in, exp_out, 0, 0, exp_ev),
                "{kind} messages={messages} 462 seed"
            );
            assert!(
                !lab.records_dir().exists(),
                "{kind}: 462 state has no evidence"
            );

            let upgrade = lab.scan(true);
            assert_no_read_failures(&upgrade, kind, "upgrade-pass1");
            assert_eq!(
                store_columns(&lab),
                (exp_in, exp_out, 0, 0, exp_ev),
                "{kind} messages={messages} first pass after 462 upgrade"
            );
            let steady = lab.scan(true);
            assert_no_read_failures(&steady, kind, "upgrade-steady");
            assert_eq!(
                store_columns(&lab),
                (exp_in, exp_out, 0, 0, exp_ev),
                "{kind} messages={messages} steady pass after upgrade"
            );

            match kind {
                "claude" => {
                    lab.append(&primary, &lab.claude("s-rec", "m-r3", 55, 2));
                    exp_in += 55;
                    exp_out += 1;
                    exp_ev += 1;
                }
                "codex" => {
                    lab.write(
                        &primary,
                        &lab.codex(
                            "11111111-1111-1111-1111-111111111111",
                            &[(0, 120), (1, 80), (2, 55)],
                        ),
                    );
                    exp_in += 55;
                    exp_ev += 1;
                }
                "omp" => {
                    lab.append(&primary, &lab.record(55, "o-r3", 0, 2));
                    exp_in += 55;
                    exp_out += 1;
                    exp_ev += 1;
                }
                "muse" => {
                    lab.append(&primary, &lab.muse(55, 2));
                    exp_in += 55;
                    exp_out += 1;
                    exp_ev += 1;
                }
                "vibe" => {
                    lab.append(&primary, &lab.vibe("va-3", 55, 2));
                    exp_in += 55;
                    exp_out += 1;
                    exp_ev += 1;
                }
                "grok" => {
                    lab.grok_session(
                        "g-recent",
                        None,
                        &[("gt-1", 120, 0), ("gt-2", 80, 1), ("gt-3", 55, 2)],
                    );
                    exp_in += 55;
                    exp_out += 1;
                    exp_ev += 1;
                }
                "devin" => {
                    put_devin_reply(&primary, 4, "dv-4", lab.at + 2 * HOUR, 55, 10);
                    exp_in += 55;
                    exp_out += 10;
                    exp_ev += 1;
                }
                "cursor" => {
                    put_cursor_run(&primary, "cr-3", lab.at + 2 * HOUR, 55, 20);
                    exp_in += 55;
                    exp_out += 20;
                    exp_ev += 1;
                }
                "antigravity" => {
                    put_agy_step(&primary, 3, "ag-3", lab.at + 2 * HOUR, 55, 7);
                    exp_in += 55;
                    exp_out += 7;
                    exp_ev += 1;
                }
                _ => unreachable!(),
            }
            let appended = lab.scan(true);
            assert_no_read_failures(&appended, kind, "appended");
            assert_eq!(
                store_columns(&lab),
                (exp_in, exp_out, 0, 0, exp_ev),
                "{kind} messages={messages} appended"
            );

            match kind {
                "claude" => {
                    lab.write(&primary, &lab.claude("s-rec", "m-r1", 120, 0));
                }
                "codex" => {
                    lab.write(
                        &primary,
                        &lab.codex("11111111-1111-1111-1111-111111111111", &[(0, 120)]),
                    );
                }
                "omp" => {
                    lab.write(&primary, &lab.record(120, "o-r1", 0, 0));
                }
                "muse" => {
                    lab.write(&primary, &lab.muse(120, 0));
                    exp_in -= 135;
                    exp_out -= 2;
                    exp_ev -= 2;
                }
                "vibe" => {
                    lab.write(&primary, &lab.vibe("va-1", 120, 0));
                    exp_in -= 135;
                    exp_out -= 2;
                    exp_ev -= 2;
                }
                "grok" => {
                    lab.grok_session("g-recent", None, &[("gt-1", 120, 0)]);
                    exp_in -= 135;
                    exp_out -= 2;
                    exp_ev -= 2;
                }
                "devin" => {
                    rusqlite::Connection::open(&primary)
                        .expect("open")
                        .execute("DELETE FROM message_nodes WHERE row_id = 2", [])
                        .expect("del");
                }
                "cursor" => {
                    rusqlite::Connection::open(&primary)
                        .expect("open")
                        .execute("DELETE FROM runs WHERE run_id = 'cr-2'", [])
                        .expect("del");
                    if !messages {
                        exp_in -= 80;
                        exp_out -= 20;
                        exp_ev -= 1;
                    }
                }
                "antigravity" => {
                    rusqlite::Connection::open(&primary)
                        .expect("open")
                        .execute("DELETE FROM steps WHERE idx = 2", [])
                        .expect("del");
                }
                _ => unreachable!(),
            }
            let shrunk = lab.scan(true);
            assert_no_read_failures(&shrunk, kind, "shrunk");
            assert_eq!(
                store_columns(&lab),
                (exp_in, exp_out, 0, 0, exp_ev),
                "{kind} messages={messages} shrunk"
            );

            match kind {
                "claude" | "codex" | "omp" | "muse" | "vibe" => {
                    std::fs::remove_file(&older).expect("delete older");
                }
                "grok" => {
                    std::fs::remove_dir_all(&older).expect("delete grok older");
                }
                "devin" => {
                    rusqlite::Connection::open(&primary)
                        .expect("open")
                        .execute("DELETE FROM message_nodes WHERE row_id = 3", [])
                        .expect("del");
                }
                "cursor" | "antigravity" => {
                    std::fs::remove_file(&older).expect("delete db");
                }
                _ => unreachable!(),
            }
            let deleted = lab.scan(true);
            assert_no_read_failures(&deleted, kind, "deleted");
            assert_eq!(
                store_columns(&lab),
                (exp_in, exp_out, 0, 0, exp_ev),
                "{kind} messages={messages} deleted keeps evidence"
            );

            if matches!(kind, "claude" | "codex" | "omp" | "muse" | "vibe") {
                let lab_cut = Lab::of(kind);
                lab_cut.messages.set(messages);
                let file = match kind {
                    "claude" => {
                        let p = lab_cut.dir(".claude/projects/-cut").join("cut.jsonl");
                        lab_cut.write(
                            &p,
                            &(lab_cut.claude("sc", "c1", 50, 0)
                                + &lab_cut.claude("sc", "c2", 60, 0)
                                + &lab_cut.claude("sc", "c3", 70, 0)
                                + &lab_cut.claude("sc", "c4", 80, 0)),
                        );
                        p
                    }
                    "codex" => {
                        let p = lab_cut.codex_path("44444444-4444-4444-4444-444444444444");
                        lab_cut.write(
                            &p,
                            &lab_cut.codex(
                                "44444444-4444-4444-4444-444444444444",
                                &[(0, 50), (0, 60), (0, 70), (0, 80)],
                            ),
                        );
                        p
                    }
                    "omp" => {
                        let p = lab_cut
                            .sessions("cut")
                            .join("2026-12-20T10-00-00_cut.jsonl");
                        lab_cut.write(
                            &p,
                            &(lab_cut.record(50, "oc1", 0, 0)
                                + &lab_cut.record(60, "oc2", 0, 0)
                                + &lab_cut.record(70, "oc3", 0, 0)
                                + &lab_cut.record(80, "oc4", 0, 0)),
                        );
                        p
                    }
                    "muse" => {
                        let p = lab_cut
                            .dir(".local/share/muse/sessions/cut")
                            .join("session.jsonl");
                        lab_cut.write(
                            &p,
                            &(lab_cut.muse(50, 0)
                                + &lab_cut.muse(60, 0)
                                + &lab_cut.muse(70, 0)
                                + &lab_cut.muse(80, 0)),
                        );
                        p
                    }
                    "vibe" => {
                        let p = lab_cut.vibe_session("v-cut");
                        lab_cut.write(
                            &p,
                            &(lab_cut.vibe("vc1", 50, 0)
                                + &lab_cut.vibe("vc2", 60, 0)
                                + &lab_cut.vibe("vc3", 70, 0)
                                + &lab_cut.vibe("vc4", 80, 0)),
                        );
                        p
                    }
                    _ => unreachable!(),
                };
                lab_cut.scan(false);
                assert_eq!(store_columns(&lab_cut).0, 260, "{kind} cut-base");
                let cut_pass = lab_cut.scan_lines(true, Some(3));
                assert_no_read_failures(&cut_pass, kind, "upgrade-cut");
                assert_eq!(
                    store_columns(&lab_cut).0,
                    260,
                    "{kind} messages={messages} cut during upgrade must not drop usage"
                );
                match kind {
                    "claude" => lab_cut.append(&file, &lab_cut.claude("sc", "c5", 90, 1)),
                    "codex" => lab_cut.write(
                        &file,
                        &lab_cut.codex(
                            "44444444-4444-4444-4444-444444444444",
                            &[(0, 50), (0, 60), (0, 70), (0, 80), (1, 90)],
                        ),
                    ),
                    "omp" => lab_cut.append(&file, &lab_cut.record(90, "oc5", 0, 1)),
                    "muse" => lab_cut.append(&file, &lab_cut.muse(90, 1)),
                    "vibe" => lab_cut.append(&file, &lab_cut.vibe("vc5", 90, 1)),
                    _ => unreachable!(),
                }
                let resumed = lab_cut.scan(true);
                assert_no_read_failures(&resumed, kind, "cut-then-appended-resumed");
                let expected_out = if kind == "codex" { 1 } else { 5 };
                assert_eq!(
                    store_columns(&lab_cut),
                    (350, expected_out, 0, 0, 5),
                    "{kind} messages={messages} cut+append+resume"
                );
            }

            if matches!(kind, "claude" | "codex" | "omp" | "muse" | "vibe" | "grok") {
                let lab_empty = Lab::of(kind);
                lab_empty.messages.set(messages);
                let f = match kind {
                    "claude" => {
                        let p = lab_empty.dir(".claude/projects/-empty").join("emp.jsonl");
                        lab_empty.write(&p, &lab_empty.claude("s-e", "me-1", 95, 0));
                        p
                    }
                    "codex" => {
                        let p = lab_empty.codex_path("55555555-5555-5555-5555-555555555555");
                        lab_empty.write(
                            &p,
                            &lab_empty.codex("55555555-5555-5555-5555-555555555555", &[(0, 95)]),
                        );
                        p
                    }
                    "omp" => {
                        let p = lab_empty
                            .sessions("empty")
                            .join("2026-12-20T10-00-00_empty.jsonl");
                        lab_empty.write(&p, &lab_empty.record(95, "oe-1", 0, 0));
                        p
                    }
                    "muse" => {
                        let p = lab_empty
                            .dir(".local/share/muse/sessions/empty")
                            .join("session.jsonl");
                        lab_empty.write(&p, &lab_empty.muse(95, 0));
                        p
                    }
                    "vibe" => {
                        let p = lab_empty.vibe_session("v-empty");
                        lab_empty.write(&p, &lab_empty.vibe("ve-1", 95, 0));
                        p
                    }
                    "grok" => lab_empty.grok_session("g-empty", None, &[("ge-1", 95, 0)]),
                    _ => unreachable!(),
                };
                lab_empty.scan(false);
                assert_eq!(store_columns(&lab_empty).0, 95);
                lab_empty.scan(true);
                assert_eq!(store_columns(&lab_empty).0, 95);
                match kind {
                    "claude" => lab_empty.write(
                        &f,
                        "{\"type\":\"user\",\"sessionId\":\"s-e\",\"message\":\"hi\"}\n",
                    ),
                    "codex" => lab_empty.write(
                        &f,
                        &lab_empty.codex("55555555-5555-5555-5555-555555555555", &[]),
                    ),
                    "omp" => lab_empty.write(
                        &f,
                        &(json!({"type": "message", "id": "u1", "timestamp": lab_empty.iso(0),
                            "message": {"role": "user", "content": "hi"}})
                        .to_string()
                            + "\n"),
                    ),
                    "muse" => lab_empty.write(
                        &f,
                        &(json!({"recorded_at": lab_empty.at, "payload": {"event": {"kind": "session_started"}}})
                            .to_string()
                            + "\n"),
                    ),
                    "vibe" => lab_empty.write(
                        &f,
                        &(json!({"role": "user", "content": "hi"}).to_string() + "\n"),
                    ),
                    "grok" => {
                        lab_empty.grok_session("g-empty", None, &[]);
                    }
                    _ => unreachable!(),
                }
                let cleared = lab_empty.scan(true);
                assert_no_read_failures(&cleared, kind, "became-empty");
                let removed_turn_stays = matches!(kind, "claude" | "codex" | "omp");
                assert_eq!(
                    store_columns(&lab_empty).0,
                    if removed_turn_stays { 95 } else { 0 },
                    "{kind} messages={messages} a file whose only turn was removed inside it"
                );
            }
        }
    }
}

#[test]
fn ownership_move_a_to_b_keeps_exact_store_totals_for_claude_codex_and_grok() {
    let claude = Lab::of("claude");
    let claude_session = "99999999-0000-0000-0000-000000000001";
    let dir_one = claude.dir(".claude/projects/-home-u-one");
    let dir_two = claude.dir(".claude/projects/-home-u-two");
    let file_a = dir_one.join(format!("{claude_session}.jsonl"));
    let file_b = dir_two.join(format!("{claude_session}.jsonl"));
    let shared =
        claude.claude(claude_session, "m-1", 100, 0) + &claude.claude(claude_session, "m-2", 50, 1);
    claude.write(&file_a, &shared);
    claude.scan(true);
    assert_eq!(claude.total(), 150);
    let key_a = aac_usage::util::filekey("claude", &aac_usage::util::realpath(&file_a));
    let key_b = aac_usage::util::filekey("claude", &aac_usage::util::realpath(&file_b));
    claude.write(
        &file_b,
        &(shared + &claude.claude(claude_session, "m-3", 70, 2)),
    );
    let moved_claude = claude.scan(true);
    assert_no_read_failures(&moved_claude, "claude", "copy-move");
    let replaced = moved_claude["kinds"]["claude"]["replacedFiles"]
        .as_array()
        .expect("claude replacedFiles");
    assert!(
        replaced.iter().any(|v| v == &json!(key_a)),
        "file A must be listed as replaced when rows move to B: {moved_claude}"
    );
    let rows_a = moved_claude["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .filter(|r| r["f"] == key_a)
        .count();
    let rows_b = moved_claude["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .filter(|r| r["f"] == key_b)
        .count();
    assert_eq!(rows_a, 0, "file A sends no rows after ownership moves to B");
    assert!(rows_b > 0, "file B carries the moved rows");
    assert_eq!(
        claude.total(),
        220,
        "Claude A->B move must not double count or drop"
    );

    let codex = Lab::of("codex");
    let codex_a = codex.codex_path("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa");
    let codex_b = codex.codex_path("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb");
    let pad = "x".repeat(260);
    let head_line = json!({"timestamp": codex.iso(0), "type": "session_meta",
        "payload": {"id": "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa", "model_provider": "openai", "cwd": "/home/u/p", "extra": pad}})
        .to_string()
        + "\n";
    let mid_usage = json!({"timestamp": codex.iso(0), "type": "event_msg",
        "payload": {"type": "token_count", "info": {
            "total_token_usage": {"input_tokens": 130, "cached_input_tokens": 0, "output_tokens": 1},
            "last_token_usage": {"input_tokens": 130, "cached_input_tokens": 0, "output_tokens": 1}}}})
        .to_string()
        + "\n";
    let tail_line = json!({"timestamp": codex.iso(0), "type": "turn_context",
        "payload": {"model": "gpt-6.1-sol", "extra": pad}})
    .to_string()
        + "\n";
    let turn_ctx = json!({"timestamp": codex.iso(0), "type": "turn_context",
        "payload": {"model": "gpt-6.1-sol"}})
    .to_string()
        + "\n";
    codex.write(
        &codex_a,
        &format!("{head_line}{turn_ctx}{mid_usage}{tail_line}"),
    );
    let orig_mtime = std::fs::metadata(&codex_a)
        .expect("meta")
        .modified()
        .expect("mtime");
    std::thread::sleep(std::time::Duration::from_millis(75));
    let seeded_codex = codex.scan(false);
    assert_eq!(codex.total(), 130);
    let codex_key_a = seeded_codex["kinds"]["codex"]["fingerprints"]
        .as_object()
        .expect("codex prints")
        .keys()
        .next()
        .expect("key a")
        .clone();
    let mid_noop_prefix = "{\"type\":\"note\",\"text\":\"";
    let mid_noop_suffix = "\"}\n";
    let filler_len = mid_usage.len() - mid_noop_prefix.len() - mid_noop_suffix.len();
    let mid_noop = format!(
        "{mid_noop_prefix}{}{mid_noop_suffix}",
        "n".repeat(filler_len)
    );
    assert_eq!(mid_noop.len(), mid_usage.len());
    {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(&codex_a)
            .expect("reopen");
        f.write_all(format!("{head_line}{turn_ctx}{mid_noop}{tail_line}").as_bytes())
            .expect("rewrite");
        f.set_modified(orig_mtime).expect("restore mtime");
    }
    codex.write(
        &codex_b,
        &codex.codex("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb", &[(0, 130)]),
    );
    std::thread::sleep(std::time::Duration::from_millis(75));
    let moved_codex = codex.scan(false);
    assert_no_read_failures(&moved_codex, "codex", "move");
    let codex_replaced = moved_codex["kinds"]["codex"]["replacedFiles"]
        .as_array()
        .expect("codex replacedFiles");
    assert!(
        codex_replaced.iter().any(|v| v == &json!(codex_key_a)),
        "Codex file A must be listed as replaced with no rows: {moved_codex}"
    );
    let codex_key_b = moved_codex["kinds"]["codex"]["fingerprints"]
        .as_object()
        .expect("codex prints")
        .keys()
        .find(|key| **key != codex_key_a)
        .expect("key b")
        .clone();
    let rows_codex_a = moved_codex["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .filter(|r| r["f"] == codex_key_a)
        .count();
    let rows_codex_b = moved_codex["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .filter(|r| r["f"] == codex_key_b)
        .count();
    assert_eq!(rows_codex_a, 0);
    assert!(rows_codex_b > 0);
    assert_eq!(codex.total(), 130, "Codex A->B move keeps exact total");

    let grok = Lab::of("grok");
    let child_dir = grok.grok_session("child", None, &[("t1", 100, 0), ("t2", 50, 1)]);
    let first_grok = grok.scan(true);
    assert_eq!(grok.total(), 150);
    let child_key = first_grok["kinds"]["grok"]["fingerprints"]
        .as_object()
        .expect("grok first prints")
        .keys()
        .next()
        .expect("grok child key")
        .clone();
    grok.grok_session("parent", None, &[("t1", 100, 0), ("t3", 30, 2)]);
    grok.write(&child_dir.join("grok-fork"), "parent");
    let moved_grok = grok.scan(true);
    assert_no_read_failures(&moved_grok, "grok", "ownership-move");
    let grok_replaced = moved_grok["kinds"]["grok"]["replacedFiles"]
        .as_array()
        .expect("grok replacedFiles");
    assert!(
        grok_replaced.iter().any(|v| v == &json!(child_key)),
        "Grok child A must be listed as replaced with no rows: {moved_grok}"
    );
    let parent_key = moved_grok["kinds"]["grok"]["fingerprints"]
        .as_object()
        .expect("grok moved prints")
        .keys()
        .find(|key| **key != child_key)
        .expect("grok parent key")
        .clone();
    let rows_child = moved_grok["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .filter(|r| r["f"] == child_key)
        .count();
    let rows_parent = moved_grok["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .filter(|r| r["f"] == parent_key)
        .count();
    assert_eq!(rows_child, 0);
    assert!(rows_parent > 0);
    assert_eq!(
        grok.total(),
        180,
        "Grok A->B ownership move keeps exact total"
    );
}

#[cfg(unix)]
#[test]
fn grown_file_under_blocked_records_folder_recovers_in_store_before_deletion() {
    use std::os::unix::fs::PermissionsExt as _;

    struct ReadOnly(PathBuf);
    impl Drop for ReadOnly {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o700));
        }
    }

    let lab = Lab::of("omp");
    let dir = lab.sessions("blocked-grow");
    let grown = dir.join("2026-12-20T10-00-00_grown.jsonl");
    let steady = dir.join("2026-12-20T11-00-00_steady.jsonl");
    lab.write(&grown, &lab.record(100, "g-1", 0, 0));
    lab.write(&steady, &lab.record(50, "s-1", 0, 0));
    let pass1 = lab.scan(true);
    assert_eq!(store_columns(&lab), (150, 2, 0, 0, 2));
    let grown_key = aac_usage::util::filekey("omp", &aac_usage::util::realpath(&grown));
    assert_eq!(
        pass1["kinds"]["omp"]["fingerprints"][&grown_key]["recorded"],
        true
    );

    let kind_dir = lab.records_dir().join(aac_usage::kind_folder("omp"));
    let _guard = ReadOnly(kind_dir.clone());
    std::fs::set_permissions(&kind_dir, std::fs::Permissions::from_mode(0o500)).expect("ro");
    lab.append(&grown, &lab.record(250, "g-2", 0, 1));
    let pass2 = lab.scan(true);
    assert_ne!(pass2["kinds"]["omp"]["partial"], true, "{pass2}");
    assert!(
        pass2["kinds"]["omp"]["fingerprints"][&grown_key]
            .get("recorded")
            .is_none(),
        "blocked write must not claim recorded: {pass2}"
    );
    assert_eq!(store_columns(&lab), (400, 3, 0, 0, 3));
    drop(_guard);

    let pass3 = lab.scan(true);
    assert_ne!(pass3["kinds"]["omp"]["partial"], true, "{pass3}");
    assert_eq!(
        pass3["kinds"]["omp"]["fingerprints"][&grown_key]["recorded"], true,
        "healthy pass rewrites stale .rec without file changing again: {pass3}"
    );
    assert_eq!(store_columns(&lab), (400, 3, 0, 0, 3));

    std::fs::remove_file(&grown).expect("delete grown");
    let pass4 = lab.scan(true);
    assert_ne!(pass4["kinds"]["omp"]["partial"], true, "{pass4}");
    assert_eq!(
        store_columns(&lab),
        (400, 3, 0, 0, 3),
        "deleted grown file keeps all usage gained during the blocked pass"
    );
}

#[test]
fn upgrade_from_sealed_462_folders_backfills_every_record_and_stays_ok_after_deletion() {
    let older_h = -5 * 24;
    for kind in ["claude", "codex", "omp", "muse"] {
        let lab = Lab::of(kind);
        let cutoff = (lab.now - 3 * DAY) as u64;
        lab.settled_before.set(cutoff);
        let old_ms = (lab.at + older_h * HOUR) as u64;
        let age = |path: &Path| {
            std::fs::OpenOptions::new()
                .write(true)
                .open(path)
                .expect("open old")
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_millis(old_ms))
                .expect("mtime");
        };
        let (recent, exp_in, exp_out, exp_ev) = match kind {
            "claude" => {
                let old_dir = lab.dir(".claude/projects/-work-old");
                let new_dir = lab.dir(".claude/projects/-work-recent");
                let old1 = old_dir.join("old-1.jsonl");
                let old2 = old_dir.join("old-2.jsonl");
                let recent = new_dir.join("recent.jsonl");
                lab.write(&old1, &lab.claude("s-o1", "m-o1", 60, older_h));
                lab.write(&old2, &lab.claude("s-o2", "m-o2", 70, older_h));
                age(&old1);
                age(&old2);
                lab.write(&recent, &lab.claude("s-rec", "m-r1", 120, 0));
                (recent, 250u64, 3u64, 3u64)
            }
            "codex" => {
                let old_iso = lab.iso(older_h);
                let old_folder = format!(
                    ".codex/sessions/{}/{}/{}",
                    &old_iso[0..4],
                    &old_iso[5..7],
                    &old_iso[8..10]
                );
                let old_stamp = old_iso[0..19].replace(':', "-");
                let old_dir = lab.dir(&old_folder);
                let old1 = old_dir.join(format!(
                    "rollout-{old_stamp}-11111111-1111-1111-1111-111111111111.jsonl"
                ));
                let old2 = old_dir.join(format!(
                    "rollout-{old_stamp}-22222222-2222-2222-2222-222222222222.jsonl"
                ));
                let recent = lab.codex_path("33333333-3333-3333-3333-333333333333");
                lab.write(
                    &old1,
                    &lab.codex("11111111-1111-1111-1111-111111111111", &[(older_h, 60)]),
                );
                lab.write(
                    &old2,
                    &lab.codex("22222222-2222-2222-2222-222222222222", &[(older_h, 70)]),
                );
                age(&old1);
                age(&old2);
                lab.write(
                    &recent,
                    &lab.codex("33333333-3333-3333-3333-333333333333", &[(0, 120)]),
                );
                (recent, 250, 3, 3)
            }
            "omp" => {
                let old_dir = lab.sessions("old-proj");
                let new_dir = lab.sessions("recent-proj");
                let old1 = old_dir.join("2026-12-15T10-00-00_o1.jsonl");
                let old2 = old_dir.join("2026-12-15T11-00-00_o2.jsonl");
                let recent = new_dir.join("2026-12-20T10-00-00_r1.jsonl");
                lab.write(&old1, &lab.record(60, "o-1", 0, older_h));
                lab.write(&old2, &lab.record(70, "o-2", 0, older_h));
                age(&old1);
                age(&old2);
                lab.write(&recent, &lab.record(120, "r-1", 0, 0));
                (recent, 250, 3, 3)
            }
            "muse" => {
                let old1 = lab
                    .dir(".local/share/muse/sessions/old-1")
                    .join("session.jsonl");
                let old2 = lab
                    .dir(".local/share/muse/sessions/old-2")
                    .join("session.jsonl");
                let recent = lab
                    .dir(".local/share/muse/sessions/recent")
                    .join("session.jsonl");
                lab.write(&old1, &lab.muse(60, older_h));
                lab.write(&old2, &lab.muse(70, older_h));
                age(&old1);
                age(&old2);
                lab.write(&recent, &lab.muse(120, 0));
                (recent, 250, 3, 3)
            }
            _ => unreachable!(),
        };

        let seed = lab.scan(false);
        assert_no_read_failures(&seed, kind, "462-seed");
        assert_eq!(store_columns(&lab), (exp_in, exp_out, 0, 0, exp_ev));
        assert!(!lab.records_dir().exists());

        let seal_ccs = tempfile::tempdir().expect("seal ccs");
        let slot = lab.now as u64 / aac_usage::collector::SETTLED_CHECK_MS;
        let seal_env = aac_usage::discover::Env::from([
            ("HOME".into(), lab.root.to_string_lossy().into_owned()),
            (
                "CCS_HOME".into(),
                seal_ccs.path().to_string_lossy().into_owned(),
            ),
            ("PATH".into(), String::new()),
        ]);
        let mut prior_prints = Value::Null;
        for _ in 0..2 {
            let mut fp = json!({"_store": {"settledBefore": {kind: cutoff}, "settledSlot": slot}});
            if !prior_prints.is_null() {
                fp[kind] = prior_prints.clone();
            }
            let input = json!({
                "kinds": [kind],
                "minDateMs": lab.cutoff(),
                "messages": true,
                "cwd": false,
                "fingerprints": fp,
            });
            let req = aac_usage::protocol::parse_request(input.to_string().as_bytes())
                .expect("seal request");
            let answer = aac_usage::protocol::scan_persistent(&req, &lab.root, &seal_env);
            prior_prints = answer["kinds"][kind]["fingerprints"].clone();
        }
        let seal_src = seal_ccs.path().join("analytics-sealed-folders-v1");
        let seal_doc: Value = serde_json::from_slice(&std::fs::read(&seal_src).expect("seal file"))
            .expect("seal json");
        assert!(
            seal_doc["folders"]
                .as_object()
                .is_some_and(|folders| !folders.is_empty()),
            "{kind}: expected at least one pre-upgrade sealed folder: {seal_doc}"
        );
        std::fs::create_dir_all(lab.root.join(".ccs")).expect("ccs dir");
        std::fs::copy(&seal_src, lab.root.join(".ccs/analytics-sealed-folders-v1"))
            .expect("copy seals");

        let upgrade = lab.scan(true);
        assert_no_read_failures(&upgrade, kind, "upgrade-from-sealed");
        assert_eq!(upgrade["kinds"][kind]["state"], "ok", "{kind}: {upgrade}");
        assert_ne!(
            upgrade["kinds"][kind]["partial"], true,
            "{kind}: upgrade must not stay partial: {upgrade}"
        );
        let rec_count = lab
            .entries()
            .iter()
            .filter(|path| {
                path.file_name()
                    .is_some_and(|n| n.to_string_lossy().ends_with(".rec"))
            })
            .count();
        assert_eq!(
            rec_count, 3,
            "{kind}: every old sealed file and recent file must have its .rec after upgrade"
        );
        assert_eq!(store_columns(&lab), (exp_in, exp_out, 0, 0, exp_ev));

        std::fs::remove_file(&recent).expect("delete recent");
        let after_del = lab.scan(true);
        assert_no_read_failures(&after_del, kind, "after-delete");
        assert_eq!(
            after_del["kinds"][kind]["state"], "ok",
            "{kind}: tool must stay ok after deleting recent session: {after_del}"
        );
        assert_ne!(
            after_del["kinds"][kind]["partial"], true,
            "{kind}: deleting recent session must not leave tool scanning/partial: {after_del}"
        );
        assert_eq!(
            store_columns(&lab),
            (exp_in, exp_out, 0, 0, exp_ev),
            "{kind}: totals must remain exact after deletion"
        );
    }
}
