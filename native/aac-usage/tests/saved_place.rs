use aac_usage::{discover::Env, protocol, util};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const FIRST_REQUEST_MS: i64 = 1_796_000_000_000;
const FIRST_REQUEST: u64 = 100;
const TOOLS: [&str; 3] = ["claude", "omp", "vibe"];

fn line(tool: &str, request: u64, content: &str) -> String {
    let at = FIRST_REQUEST_MS + request as i64 * 60_000;
    let time = util::iso_from_ms(at);
    let value = match tool {
        "claude" => format!(
            r#"{{"parentUuid":"00000000-0000-4000-8000-000000000000","isSidechain":false,"message":{{"model":"claude-opus-5-5","id":"msg_{request}","type":"message","role":"assistant","content":[{{"type":"text","text":"{content}"}}],"stop_reason":"end_turn","usage":{{"input_tokens":{request},"output_tokens":20}}}},"requestId":"req_{request}","type":"assistant","uuid":"00000000-0000-4000-8000-000000000{request}","timestamp":"{time}","cwd":"/home/u/work","sessionId":"s-1","version":"2.1.0"}}"#
        ),
        "omp" => format!(
            r#"{{"type":"message","id":"m{request}","parentId":"p1","timestamp":"{time}","message":{{"role":"assistant","content":[{{"type":"text","text":"{content}"}}],"provider":"fixture","model":"fixture-model","responseId":"resp-{request}","usage":{{"input":{request},"output":20,"cacheRead":0,"cacheWrite":0}},"timestamp":{at}}}}}"#
        ),
        "vibe" => format!(
            r#"{{"type":"core_input","sequence":{request},"payload":{{"input":{{"command":{{"action_id":"action-{request}","type":"generate","result":{{"text":"{content}","usage":{{"input_tokens":{request},"output_tokens":20,"cached_input_tokens":0,"cache_write_tokens":0,"reasoning_tokens":0}}}}}},"determinism":{{"random_seed":0,"time_unix_ms":{at}}},"input_id":"in-{request}","protocol_version":1}}}}}}"#
        ),
        other => panic!("no line for {other}"),
    };
    value + "\n"
}

fn log_path(home: &Path, tool: &str) -> PathBuf {
    match tool {
        "claude" => home.join(".claude/projects/-home-u-work/s-1.jsonl"),
        "omp" => home.join(".omp/agent/sessions/work/2026-11-20T10-00-00_s-1.jsonl"),
        "vibe" => home.join(".vibe/logs/session/unified/s-1/journal/000001.jsonl"),
        other => panic!("no log for {other}"),
    }
}

#[derive(Debug)]
enum Step {
    Add(usize),
    TakeLast(usize),
    Remove(usize),
    Remember,
    PutBack,
    Scan,
    ScanLost,
    ScanStoppedAfter(u64),
    ScanWhileTheStoreIsBusy,
}
use Step::*;

struct Log {
    home: tempfile::TempDir,
    tool: &'static str,
    content: String,
    requests: Vec<u64>,
    remembered: Vec<u64>,
    next: u64,
    writes: u64,
    prints: Map<String, Value>,
    held: BTreeSet<u64>,
    seen_by_a_scan: BTreeSet<u64>,
}

impl Log {
    fn new(tool: &'static str, content: &str) -> Self {
        let home = tempfile::tempdir().expect("home");
        fs::create_dir_all(log_path(home.path(), tool).parent().expect("folder")).expect("log folder");
        if tool == "vibe" {
            fs::write(
                home.path().join(".vibe/logs/session/unified/s-1/meta.json"),
                json!({"session_id": "s-1", "config": {"active_model": "devstral"}}).to_string(),
            )
            .expect("session");
        }
        Self {
            home,
            tool,
            content: content.to_owned(),
            requests: Vec::new(),
            remembered: Vec::new(),
            next: FIRST_REQUEST,
            writes: 0,
            prints: Map::new(),
            held: BTreeSet::new(),
            seen_by_a_scan: BTreeSet::new(),
        }
    }

    fn write(&mut self) {
        let path = log_path(self.home.path(), self.tool);
        let text: String = self
            .requests
            .iter()
            .map(|request| line(self.tool, *request, &self.content))
            .collect();
        fs::write(&path, text).expect("write log");
        self.writes += 1;
        fs::File::options()
            .write(true)
            .open(&path)
            .expect("open log")
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_796_100_000 + self.writes))
            .expect("write time");
    }

    fn scan(&self, lines: Option<u64>) -> Value {
        let mut prints = json!({"_store": {"settledBefore": {}, "settledSlot": 1}});
        prints[self.tool] = Value::Object(self.prints.clone());
        let mut request = protocol::parse_request(
            json!({"kinds": [self.tool], "minDateMs": 0, "messages": true, "cwd": false, "fingerprints": prints})
                .to_string()
                .as_bytes(),
        )
        .expect("request");
        request.line_budget = lines;
        let home = self.home.path();
        let env = Env::from([
            ("HOME".into(), home.to_string_lossy().into_owned()),
            ("CCS_HOME".into(), home.join("ccs").to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ]);
        protocol::scan(&request, home, &env)
    }

    fn save(&mut self, answer: &Value) -> Vec<u64> {
        for (key, print) in answer["kinds"][self.tool]["fingerprints"]
            .as_object()
            .into_iter()
            .flatten()
        {
            self.prints.insert(key.clone(), print.clone());
        }
        let sent: Vec<u64> = answer["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|message| message["i"].as_u64().expect("input tokens"))
            .collect();
        self.held.extend(&sent);
        sent
    }

    fn whole_scan(&mut self) -> Vec<u64> {
        self.seen_by_a_scan.extend(&self.requests);
        let answer = self.scan(None);
        self.save(&answer)
    }

    fn take(&mut self, step: &Step) {
        match step {
            Add(count) => {
                for _ in 0..*count {
                    self.requests.push(self.next);
                    self.next += 1;
                }
                self.write();
            }
            TakeLast(count) => {
                self.requests.truncate(self.requests.len() - count);
                self.write();
            }
            Remove(index) => {
                self.requests.remove(*index);
                self.write();
            }
            Remember => self.remembered = self.requests.clone(),
            PutBack => {
                self.requests = self.remembered.clone();
                self.write();
            }
            Scan => {
                self.whole_scan();
            }
            ScanLost => {
                self.scan(None);
            }
            ScanStoppedAfter(lines) => {
                let answer = self.scan(Some(*lines));
                self.save(&answer);
            }
            ScanWhileTheStoreIsBusy => {
                let sent = self.print().clone();
                let mut answer = self.scan(None);
                answer["messages"] = json!([]);
                let kept = answer["kinds"][self.tool]["fingerprints"]
                    .as_object_mut()
                    .and_then(|prints| prints.values_mut().next())
                    .and_then(Value::as_object_mut)
                    .expect("one log");
                kept.insert("msgThrough".into(), sent["msgThrough"].clone());
                kept.insert(
                    "msgHead".into(),
                    json!({"place": sent["msgHead"], "size": sent["size"], "tail": sent["tail"]}),
                );
                self.save(&answer);
            }
        }
    }

    fn print(&self) -> &Value {
        self.prints.values().next().expect("one log")
    }
}

fn every_request_arrives(steps: &[Step]) {
    let mut lost = Vec::new();
    for tool in TOOLS {
        for content in ["ok".to_owned(), "a long reply ".repeat(800)] {
            let mut log = Log::new(tool, &content);
            for step in steps {
                log.take(step);
            }
            let missing: Vec<u64> = log.seen_by_a_scan.difference(&log.held).copied().collect();
            if !missing.is_empty() {
                lost.push(format!(
                    "{tool} with replies of {} bytes lost {missing:?}",
                    content.len()
                ));
            }
        }
    }
    assert!(lost.is_empty(), "after {steps:?}: {lost:#?}");
}

#[test]
fn a_request_written_where_the_removed_last_one_stood_arrives() {
    every_request_arrives(&[Add(1), Add(1), Scan, TakeLast(1), Add(1), Scan]);
}

#[test]
fn requests_written_where_two_removed_ones_stood_arrive() {
    every_request_arrives(&[Add(1), Add(1), Add(1), Scan, TakeLast(2), Add(1), Add(1), Scan]);
}

#[test]
fn a_request_added_after_the_first_line_left_arrives() {
    every_request_arrives(&[Add(1), Add(1), Scan, Remove(0), Add(1), Scan]);
}

#[test]
fn a_request_added_to_an_older_copy_put_back_arrives() {
    every_request_arrives(&[Add(1), Remember, Add(1), Scan, PutBack, Add(1), Scan]);
}

#[test]
fn a_request_whose_answer_was_lost_arrives_after_an_earlier_line_left() {
    every_request_arrives(&[Add(4), Scan, Add(1), ScanLost, Remove(3), Scan]);
}

#[test]
fn a_request_after_a_stopped_scan_and_a_lost_answer_arrives() {
    every_request_arrives(&[
        Add(2),
        Scan,
        Add(1),
        ScanStoppedAfter(1),
        TakeLast(2),
        ScanLost,
        Add(1),
        Scan,
    ]);
}

#[test]
fn a_request_that_moved_up_while_the_store_was_busy_arrives() {
    every_request_arrives(&[Add(4), Scan, TakeLast(1), Add(2), ScanWhileTheStoreIsBusy, Scan]);
}

#[test]
fn a_log_that_grew_while_the_store_was_busy_sends_only_its_new_requests() {
    for tool in TOOLS {
        let mut log = Log::new(tool, "ok");
        for step in [Add(6), Scan, Add(2), ScanWhileTheStoreIsBusy] {
            log.take(&step);
        }
        assert_eq!(log.whole_scan(), [106, 107], "{tool}");
        assert_eq!(log.whole_scan(), Vec::<u64>::new(), "{tool} did not change");
    }
}

#[test]
fn a_log_that_only_grew_sends_only_its_new_requests() {
    for tool in TOOLS {
        let mut log = Log::new(tool, "ok");
        log.take(&Add(6));
        assert_eq!(log.whole_scan(), [100, 101, 102, 103, 104, 105], "{tool}");
        log.take(&Add(2));
        assert_eq!(log.whole_scan(), [106, 107], "{tool}");
        assert_eq!(log.whole_scan(), Vec::<u64>::new(), "{tool} did not change");
    }
}

#[test]
fn a_log_cut_and_grown_to_the_same_length_is_read_again() {
    for tool in TOOLS {
        let mut log = Log::new(tool, "ok");
        log.take(&Add(6));
        log.whole_scan();
        let size = log.print()["size"].clone();
        log.take(&TakeLast(3));
        log.take(&Add(3));
        let sent = log.whole_scan();
        assert_eq!(log.print()["size"], size, "{tool}");
        assert_eq!(sent, [100, 101, 102, 106, 107, 108], "{tool}");
    }
}

#[test]
fn a_place_an_older_agent_saved_holds_until_its_log_changes() {
    for (tool, sent_after_a_request_was_added) in [
        ("claude", vec![100, 101, 102, 103, 104, 105, 106]),
        ("omp", vec![106]),
        ("vibe", vec![106]),
    ] {
        let mut log = Log::new(tool, "ok");
        log.take(&Add(6));
        log.whole_scan();
        let path = log_path(log.home.path(), tool);
        let older = util::head_digest(&path, log.print()["msgThrough"].as_u64().expect("place")).expect("older place");
        assert_eq!(log.print()["msgHead"] == json!(older), tool != "claude", "{tool}");
        for print in log.prints.values_mut() {
            print["msgHead"] = json!(older);
        }
        assert_eq!(log.whole_scan(), Vec::<u64>::new(), "{tool} did not change");
        log.take(&Add(1));
        assert_eq!(log.whole_scan(), sent_after_a_request_was_added, "{tool}");
        log.take(&Add(1));
        assert_eq!(log.whole_scan(), [107], "{tool}");
    }
}

#[test]
fn a_request_that_was_half_written_when_its_log_was_read_arrives_once() {
    for tool in TOOLS {
        let mut log = Log::new(tool, "ok");
        log.take(&Add(3));
        let path = log_path(log.home.path(), tool);
        let whole = fs::read(&path).expect("whole log");
        fs::write(&path, &whole[..whole.len() - 40]).expect("half a line");
        assert_eq!(log.whole_scan(), [100, 101], "{tool}");
        log.write();
        assert_eq!(log.whole_scan(), [102], "{tool}");
        log.take(&Add(1));
        assert_eq!(log.whole_scan(), [103], "{tool}");
    }
}
