#![cfg(test)]
use super::*;
use std::io::Write as _;
use std::path::Path;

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
