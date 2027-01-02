use aac_usage::{discover::Env, protocol, util};
use rusqlite::Connection;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;
const RECORDS: &str = "analytics-records-v1";

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64
}

fn hour_ago(hours: i64) -> i64 {
    (now_ms() / HOUR - hours) * HOUR + 60_000
}

#[derive(Default, Clone)]
struct Central {
    prints: Map<String, Value>,
    rows: BTreeMap<String, Vec<Value>>,
}

fn same_mock_file(old: Option<&Value>, fresh: &Value) -> bool {
    let Some(old) = old else {
        return false;
    };
    ["size", "mtimeMs", "head", "tail", "walSize", "walMtimeMs"]
        .iter()
        .all(|field| old.get(*field) == fresh.get(*field))
        && (old.get("fileIdentity").is_none() || old.get("fileIdentity") == fresh.get("fileIdentity"))
}

impl Central {
    fn apply(&mut self, kind: &str, answer: &Value) {
        let read = &answer["kinds"][kind];
        if matches!(read["state"].as_str(), Some("pending" | "error")) {
            return;
        }
        let Some(prints) = read["fingerprints"].as_object() else {
            return;
        };
        let complete = read["cursorComplete"].as_bool().unwrap_or(answer["truncated"] != true);
        let open = read["state"] == "ok"
            && read["searchLimit"].is_null()
            && complete
            && read["readFailures"].as_u64().unwrap_or(0) == 0
            && read["unreadableFolders"].as_u64().unwrap_or(0) == 0;
        let whole = kind == "cursor" && read["cursorSnapshot"] == "whole" && open;
        let delta = kind == "cursor" && read["cursorSnapshot"] == "delta";
        if whole {
            self.prints.retain(|key, _| prints.contains_key(key));
            self.rows.retain(|key, _| prints.contains_key(key));
        }
        for (key, print) in prints {
            if print.get("settledConfirmed").is_some() {
                continue;
            }
            let rows: Vec<Value> = answer["rows"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|row| row["k"] == kind && row["f"] == key.as_str())
                .cloned()
                .collect();
            if delta {
                self.rows.entry(key.clone()).or_default().extend(rows);
            } else if whole || !same_mock_file(self.prints.get(key), print) || !rows.is_empty() {
                self.rows.insert(key.clone(), rows);
            }
            self.prints.insert(key.clone(), print.clone());
        }
    }

    fn total(&self, field: &str) -> u64 {
        self.rows
            .values()
            .flatten()
            .map(|row| row[field].as_u64().unwrap())
            .sum()
    }

    fn at_hour(&self, at: i64) -> u64 {
        let label = util::hour_label(at, now_ms()).unwrap();
        self.rows
            .values()
            .flatten()
            .filter(|row| row["h"] == label.as_str())
            .map(|row| row["i"].as_u64().unwrap())
            .sum()
    }
}

struct Lab {
    kind: &'static str,
    home: tempfile::TempDir,
    ccs: tempfile::TempDir,
    central: Central,
    min_date_ms: i64,
    messages: bool,
    declares_cursor_tombstones: bool,
}

impl Lab {
    fn new(kind: &'static str) -> Lab {
        Lab {
            kind,
            home: tempfile::Builder::new()
                .tempdir_in(util::realpath(&std::env::temp_dir()))
                .unwrap(),
            ccs: tempfile::tempdir().unwrap(),
            central: Central::default(),
            min_date_ms: now_ms() - 31 * DAY,
            messages: true,
            declares_cursor_tombstones: true,
        }
    }

    fn env(&self) -> Env {
        Env::from([
            ("HOME".into(), self.home.path().to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
            ("CCS_HOME".into(), self.ccs.path().to_string_lossy().into_owned()),
            (
                "XDG_CONFIG_HOME".into(),
                self.home.path().join("config").to_string_lossy().into_owned(),
            ),
        ])
    }

    fn request(&self, extra: Value) -> protocol::Request {
        let mut body = json!({
            "kinds": [self.kind],
            "minDateMs": self.min_date_ms,
            "deadlineMs": 80000,
            "presence": false,
            "messages": self.messages,
            "fingerprints": {self.kind: Value::Object(self.central.prints.clone())},
        });
        if self.kind == "cursor" && self.declares_cursor_tombstones {
            body["fingerprints"]["_store"] = json!({"cursorTombstones": true});
        }
        for (key, value) in extra.as_object().unwrap() {
            body[key] = value.clone();
        }
        protocol::parse_request(body.to_string().as_bytes()).unwrap()
    }

    fn scan(&mut self) -> Value {
        self.scan_with(json!({}))
    }

    fn scan_with(&mut self, extra: Value) -> Value {
        let bytes = protocol::scan_persistent_owned_bytes(self.request(extra), self.home.path(), &self.env());
        let answer: Value = serde_json::from_slice(&bytes).unwrap();
        self.central.apply(self.kind, &answer);
        answer
    }

    fn scan_without_index(&mut self) -> Value {
        let answer = protocol::scan(&self.request(json!({})), self.home.path(), &self.env());
        self.central.apply(self.kind, &answer);
        answer
    }

    fn records(&self) -> PathBuf {
        self.ccs.path().join(RECORDS).join(aac_usage::kind_folder(self.kind))
    }

    fn entries(&self) -> Vec<PathBuf> {
        fs::read_dir(self.records())
            .map(|names| {
                let mut list: Vec<PathBuf> = names.flatten().map(|entry| entry.path()).collect();
                list.sort();
                list
            })
            .unwrap_or_default()
    }

    fn kept_entries(&self) -> usize {
        self.entries()
            .iter()
            .filter(|path| path.extension().is_some_and(|ext| ext == "kep"))
            .count()
    }
}

fn devin_db(lab: &Lab) -> Connection {
    let db = lab.home.path().join(".local/share/devin/cli/sessions.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let conn = Connection::open(&db).unwrap();
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS sessions (id TEXT PRIMARY KEY, working_directory TEXT, model TEXT);
         CREATE TABLE IF NOT EXISTS message_nodes (row_id INTEGER PRIMARY KEY, session_id TEXT,
           chat_message TEXT, created_at INTEGER);
         INSERT OR IGNORE INTO sessions VALUES ('s-devin', '/home/u/proj', 'swe-2-max');",
    )
    .unwrap();
    conn
}

fn devin_reply(conn: &Connection, row_id: i64, id: &str, at: i64, input: u64) {
    let message = json!({
        "message_id": id,
        "role": "assistant",
        "metadata": {
            "created_at": util::iso_from_ms(at),
            "generation_model": "swe-2-max",
            "request_id": format!("req-{id}"),
            "metrics": {"input_tokens": input, "output_tokens": 10, "cache_read_tokens": 0, "cache_creation_tokens": 0}
        }
    });
    conn.execute(
        "INSERT INTO message_nodes VALUES (?1, 's-devin', ?2, ?3)",
        rusqlite::params![row_id, message.to_string(), at / 1000],
    )
    .unwrap();
}

fn devin_delete(conn: &Connection, row_id: i64) {
    conn.execute("DELETE FROM message_nodes WHERE row_id = ?1", [row_id])
        .unwrap();
}

struct DevinCase {
    lab: Lab,
    conn: Connection,
    old_at: i64,
}

fn devin_case() -> DevinCase {
    let mut lab = Lab::new("devin");
    let conn = devin_db(&lab);
    let old_at = hour_ago(4);
    devin_reply(&conn, 1, "old", old_at, 125);
    devin_reply(&conn, 2, "keeper", hour_ago(3), 50);
    let first = lab.scan();
    assert_eq!(first["kinds"]["devin"]["state"], "ok", "{first}");
    assert_eq!(lab.central.total("i"), 175);
    DevinCase { lab, conn, old_at }
}

#[test]
fn a_devin_reply_deleted_inside_the_database_keeps_its_usage() {
    let DevinCase { mut lab, conn, old_at } = devin_case();
    devin_delete(&conn, 1);
    devin_reply(&conn, 3, "new", hour_ago(2), 70);
    let second = lab.scan();
    assert_eq!(second["kinds"]["devin"]["state"], "ok", "{second}");
    assert_eq!(
        lab.central.at_hour(old_at),
        125,
        "the deleted reply's hour keeps its input"
    );
    assert_eq!(lab.central.total("i"), 245);
    assert_eq!(lab.kept_entries(), 1);
    lab.scan();
    assert_eq!(
        lab.central.total("i"),
        245,
        "an unchanged database keeps the kept usage"
    );
    devin_reply(&conn, 4, "later", hour_ago(1), 5);
    lab.scan();
    assert_eq!(
        lab.central.total("i"),
        250,
        "the next whole read still carries the kept reply"
    );
}

#[test]
fn a_busy_record_index_leaves_the_database_for_the_next_scan() {
    let DevinCase { mut lab, conn, old_at } = devin_case();
    devin_delete(&conn, 1);
    devin_reply(&conn, 3, "new", hour_ago(2), 70);
    fs::create_dir_all(lab.ccs.path().join(RECORDS)).unwrap();
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lab.ccs.path().join(RECORDS).join("lock"))
        .unwrap();
    lock.try_lock().unwrap();
    let busy = lab.scan();
    drop(lock);
    assert_eq!(busy["kinds"]["devin"]["state"], "pending", "{busy}");
    assert_eq!(lab.central.total("i"), 175, "a busy index changes nothing");
    let free = lab.scan();
    assert_eq!(free["kinds"]["devin"]["state"], "ok", "{free}");
    assert_eq!(lab.central.at_hour(old_at), 125, "the deleted reply keeps its input");
    assert_eq!(lab.central.total("i"), 245);
}

#[test]
fn a_devin_reply_left_in_place_but_unreadable_is_not_kept() {
    let DevinCase { mut lab, conn, old_at } = devin_case();
    let message = json!({
        "message_id": "old",
        "role": "assistant",
        "metadata": {
            "created_at": util::iso_from_ms(old_at),
            "generation_model": "swe-2-max",
            "request_id": "req-old",
            "metrics": {"output_tokens": 10}
        }
    });
    conn.execute(
        "UPDATE message_nodes SET chat_message = ?1 WHERE row_id = 1",
        [message.to_string()],
    )
    .unwrap();
    let second = lab.scan();
    assert_eq!(second["kinds"]["devin"]["unreadableRecords"], 1, "{second}");
    assert_eq!(
        lab.central.at_hour(old_at),
        0,
        "a reply still in the database is read, not kept"
    );
    assert_eq!(lab.central.total("i"), 50);
    assert_eq!(lab.kept_entries(), 0);
}

#[test]
fn a_devin_reply_left_in_place_is_counted_once() {
    let DevinCase { mut lab, conn, old_at } = devin_case();
    devin_reply(&conn, 3, "new", hour_ago(2), 70);
    lab.scan();
    assert_eq!(lab.central.at_hour(old_at), 125);
    assert_eq!(lab.central.total("i"), 245);
    assert_eq!(lab.kept_entries(), 0, "nothing was deleted, so nothing is kept");
}

#[test]
fn a_kept_devin_reply_that_comes_back_is_counted_once() {
    let DevinCase { mut lab, conn, old_at } = devin_case();
    devin_delete(&conn, 1);
    lab.scan();
    assert_eq!(lab.central.total("i"), 175);
    assert_eq!(lab.kept_entries(), 1);
    devin_reply(&conn, 5, "old", old_at, 125);
    lab.scan();
    assert_eq!(lab.central.total("i"), 175, "the returning reply replaces the kept one");
    assert_eq!(lab.kept_entries(), 0);
}

#[test]
fn a_kept_devin_reply_leaves_with_the_window() {
    let DevinCase { mut lab, conn, old_at } = devin_case();
    devin_delete(&conn, 1);
    lab.scan();
    assert_eq!(lab.kept_entries(), 1);
    lab.min_date_ms = old_at + HOUR;
    devin_reply(&conn, 3, "new", hour_ago(2), 70);
    let answer = lab.scan();
    let label = util::hour_label(old_at, now_ms()).unwrap();
    assert!(
        answer["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["h"] != label.as_str()),
        "no row is sent for the hour that left the window: {answer}"
    );
    assert_eq!(lab.kept_entries(), 0, "the aged-out reply leaves the index");
}

#[test]
fn a_lost_devin_index_sends_no_evidence() {
    let DevinCase { mut lab, conn, old_at } = devin_case();
    fs::remove_dir_all(lab.ccs.path().join(RECORDS)).unwrap();
    devin_delete(&conn, 1);
    lab.scan();
    assert_eq!(
        lab.central.at_hour(old_at),
        0,
        "without the index the read is today's read"
    );
    assert_eq!(lab.central.total("i"), 50);
    lab.scan();
    assert_eq!(lab.central.total("i"), 50, "nothing is invented later");
}

#[test]
fn a_damaged_or_foreign_devin_entry_sends_no_evidence() {
    for damage in ["truncated", "flipped", "foreign"] {
        let DevinCase { mut lab, conn, old_at } = devin_case();
        let entry = lab.entries().pop().unwrap();
        match damage {
            "truncated" => {
                let bytes = fs::read(&entry).unwrap();
                fs::write(&entry, &bytes[..bytes.len() / 2]).unwrap();
            }
            "flipped" => {
                let mut bytes = fs::read(&entry).unwrap();
                let middle = bytes.len() / 2;
                bytes[middle] ^= 0x55;
                fs::write(&entry, bytes).unwrap();
            }
            _ => {
                let other = devin_case();
                let foreign = other.lab.entries().pop().unwrap();
                fs::copy(foreign, &entry).unwrap();
            }
        }
        devin_delete(&conn, 1);
        lab.scan();
        assert_eq!(lab.central.at_hour(old_at), 0, "{damage}: no evidence from a bad entry");
        assert_eq!(lab.central.total("i"), 50, "{damage}");
    }
}

#[test]
fn an_old_agent_between_new_ones_drops_kept_usage_and_the_new_one_restores_it_once() {
    let DevinCase { mut lab, conn, old_at } = devin_case();
    devin_delete(&conn, 1);
    lab.scan();
    assert_eq!(lab.central.total("i"), 175);
    devin_reply(&conn, 3, "new", hour_ago(2), 70);
    lab.scan_without_index();
    assert_eq!(
        lab.central.at_hour(old_at),
        0,
        "an agent without the index reads as today"
    );
    assert_eq!(lab.central.total("i"), 120);
    devin_reply(&conn, 4, "later", hour_ago(1), 5);
    lab.scan();
    assert_eq!(
        lab.central.at_hour(old_at),
        125,
        "the index still holds the deleted reply"
    );
    assert_eq!(lab.central.total("i"), 250);
}

#[test]
fn the_answer_shape_is_unchanged_by_kept_usage() {
    let DevinCase { mut lab, conn, .. } = devin_case();
    devin_delete(&conn, 1);
    let kept = lab.scan();
    let fields = |answer: &Value| {
        let mut keys: Vec<String> = answer["kinds"]["devin"].as_object().unwrap().keys().cloned().collect();
        keys.extend(answer.as_object().unwrap().keys().cloned());
        keys.sort();
        keys
    };
    let mut plain = Lab::new("devin");
    let conn = devin_db(&plain);
    devin_reply(&conn, 2, "keeper", hour_ago(3), 50);
    let neighbor = plain.scan();
    assert_eq!(fields(&kept), fields(&neighbor));
    let shapes = |answer: &Value| {
        let mut shapes: Vec<Vec<String>> = answer["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row.as_object().unwrap().keys().cloned().collect())
            .collect();
        shapes.sort();
        shapes.dedup();
        shapes
    };
    assert_eq!(shapes(&kept), shapes(&neighbor), "kept rows are ordinary rows");
}

fn cursor_store(lab: &Lab, project: &str) -> PathBuf {
    let db = lab
        .home
        .path()
        .join(format!(".cursor/projects/{project}/sdk-agent-store/store/index.db"));
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    Connection::open(&db)
        .unwrap()
        .execute_batch(
            "CREATE TABLE runs (run_id TEXT, agent_id TEXT, model TEXT, started_at TEXT,
              finished_at TEXT, usage_json TEXT);",
        )
        .unwrap();
    db
}

fn cursor_run(db: &Path, id: &str, at: i64, input: u64) {
    let usage = json!({"inputTokens": input, "outputTokens": 20, "cacheReadTokens": 0,
        "cacheWriteTokens": 0, "totalTokens": input + 20});
    Connection::open(db)
        .unwrap()
        .execute(
            "INSERT INTO runs VALUES (?1, 'agent-one', 'fixture-model', ?2, ?2, ?3)",
            rusqlite::params![id, util::iso_from_ms(at), usage.to_string()],
        )
        .unwrap();
}

fn cursor_delete(db: &Path, id: &str) {
    Connection::open(db)
        .unwrap()
        .execute("DELETE FROM runs WHERE run_id = ?1", [id])
        .unwrap();
}

struct CursorCase {
    lab: Lab,
    a: PathBuf,
    b: PathBuf,
    moved_at: i64,
}

fn cursor_case() -> CursorCase {
    let mut lab = Lab::new("cursor");
    let a = cursor_store(&lab, "a-project");
    let b = cursor_store(&lab, "b-project");
    let moved_at = hour_ago(5);
    cursor_run(&a, "run-moved", moved_at, 100);
    cursor_run(&a, "run-a", hour_ago(4), 30);
    cursor_run(&b, "run-b", hour_ago(3), 7);
    lab.scan();
    assert_eq!(lab.central.total("i"), 137);
    CursorCase { lab, a, b, moved_at }
}

#[test]
fn a_cursor_run_deleted_inside_a_store_keeps_its_usage() {
    let CursorCase {
        mut lab, a, moved_at, ..
    } = cursor_case();
    cursor_delete(&a, "run-moved");
    let second = lab.scan();
    assert_eq!(second["kinds"]["cursor"]["cursorSnapshot"], "whole", "{second}");
    assert_eq!(lab.central.at_hour(moved_at), 100);
    assert_eq!(lab.central.total("i"), 137);
    assert_eq!(lab.kept_entries(), 1);
}

#[test]
fn a_cursor_run_left_in_place_but_unreadable_is_not_kept() {
    let CursorCase {
        mut lab, a, moved_at, ..
    } = cursor_case();
    Connection::open(&a)
        .unwrap()
        .execute(
            "UPDATE runs SET usage_json = ?1 WHERE run_id = 'run-moved'",
            [json!({"outputTokens": 20}).to_string()],
        )
        .unwrap();
    let second = lab.scan();
    assert_eq!(second["kinds"]["cursor"]["unreadableRecords"], 1, "{second}");
    assert_eq!(
        lab.central.at_hour(moved_at),
        0,
        "a run still in the store is read, not kept"
    );
    assert_eq!(lab.central.total("i"), 37);
    assert_eq!(lab.kept_entries(), 0);
}

#[test]
fn a_cursor_run_moved_between_stores_counts_once() {
    let CursorCase {
        mut lab,
        a,
        b,
        moved_at,
    } = cursor_case();
    cursor_delete(&a, "run-moved");
    cursor_run(&b, "run-moved", moved_at, 100);
    lab.scan();
    assert_eq!(lab.central.total("i"), 137, "a move is not a deletion");
    assert_eq!(lab.kept_entries(), 0);
}

#[test]
fn a_kept_cursor_run_that_reappears_in_another_store_counts_once() {
    let CursorCase {
        mut lab,
        a,
        b,
        moved_at,
    } = cursor_case();
    cursor_delete(&a, "run-moved");
    lab.scan();
    assert_eq!(lab.central.total("i"), 137);
    assert_eq!(lab.kept_entries(), 1);
    cursor_delete(&b, "run-b");
    cursor_run(&b, "run-b", hour_ago(3), 7);
    cursor_run(&b, "run-moved", moved_at, 100);
    lab.scan();
    assert_eq!(
        lab.central.total("i"),
        137,
        "the store that holds it now counts it, the kept copy leaves"
    );
    assert_eq!(lab.kept_entries(), 0);
}

#[test]
fn a_kept_cursor_run_appended_to_another_store_waits_for_its_holder() {
    let CursorCase {
        mut lab,
        a,
        b,
        moved_at,
    } = cursor_case();
    lab.messages = false;
    let incremental = |lab: &Lab| {
        json!({"fingerprints": {
            "_store": {"cursorIncremental": true, "cursorTombstones": true},
            "cursor": Value::Object(lab.central.prints.clone()),
        }})
    };
    cursor_delete(&a, "run-moved");
    lab.scan_with(incremental(&lab));
    assert_eq!(lab.central.total("i"), 137);
    assert_eq!(lab.kept_entries(), 1);
    let quiet = lab.scan_with(incremental(&lab));
    assert_eq!(quiet["kinds"]["cursor"]["cursorSnapshot"], "delta", "{quiet}");
    assert_eq!(lab.central.total("i"), 137);
    cursor_run(&b, "run-moved", moved_at, 100);
    let found = lab.scan_with(incremental(&lab));
    assert_eq!(
        found["kinds"]["cursor"]["partial"], true,
        "the holder was not read: {found}"
    );
    assert_eq!(lab.central.total("i"), 137, "withheld, not counted twice");
    let reread = lab.scan_with(incremental(&lab));
    assert_ne!(reread["kinds"]["cursor"]["partial"], true, "{reread}");
    assert_eq!(
        lab.central.total("i"),
        137,
        "the holder let it go and the new store counts it"
    );
    assert_eq!(lab.kept_entries(), 0);
    lab.scan_with(incremental(&lab));
    assert_eq!(lab.central.total("i"), 137);
}

fn varint(mut value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    while value >= 128 {
        out.push((value as u8 & 127) | 128);
        value >>= 7;
    }
    out.push(value as u8);
    out
}

fn number(field: u64, value: u64) -> Vec<u8> {
    [varint(field * 8), varint(value)].concat()
}

fn bytes(field: u64, value: &[u8]) -> Vec<u8> {
    [varint(field * 8 + 2), varint(value.len() as u64), value.to_vec()].concat()
}

fn agy_step(id: &str, at: i64, input: u64) -> Vec<u8> {
    let model = [bytes(12, b"claude-opus-4-6"), number(1, 1026)].concat();
    let usage = [number(1, 0), number(2, input), number(3, 7), bytes(11, id.as_bytes())].concat();
    let stamp = [number(1, (at / 1000) as u64), number(2, (at % 1000) as u64 * 1_000_000)].concat();
    [bytes(24, &model), bytes(9, &usage), bytes(8, &stamp)].concat()
}

fn agy_db(lab: &Lab, name: &str) -> PathBuf {
    let path = lab
        .home
        .path()
        .join(format!(".gemini/antigravity/conversations/{name}.db"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS steps (idx INTEGER, metadata BLOB);
             CREATE TABLE IF NOT EXISTS trajectory_metadata_blob (data BLOB);",
        )
        .unwrap();
    path
}

fn agy_put(db: &Path, idx: i64, id: &str, at: i64, input: u64) {
    Connection::open(db)
        .unwrap()
        .execute(
            "INSERT INTO steps VALUES (?1, ?2)",
            rusqlite::params![idx, agy_step(id, at, input)],
        )
        .unwrap();
}

fn agy_delete(db: &Path, idx: i64) {
    Connection::open(db)
        .unwrap()
        .execute("DELETE FROM steps WHERE idx = ?1", [idx])
        .unwrap();
}

struct AgyCase {
    lab: Lab,
    one: PathBuf,
    two: PathBuf,
    moved_at: i64,
}

fn agy_case() -> AgyCase {
    let mut lab = Lab::new("antigravity");
    let one = agy_db(&lab, "conversation-one");
    let two = agy_db(&lab, "conversation-two");
    let moved_at = hour_ago(5);
    agy_put(&one, 0, "usage-moved", moved_at, 100);
    agy_put(&one, 1, "usage-one", hour_ago(4), 30);
    agy_put(&two, 0, "usage-two", hour_ago(3), 7);
    let first = lab.scan();
    assert_eq!(first["kinds"]["antigravity"]["state"], "ok", "{first}");
    assert_eq!(lab.central.total("i"), 137);
    AgyCase {
        lab,
        one,
        two,
        moved_at,
    }
}

#[test]
fn an_antigravity_step_deleted_inside_a_conversation_keeps_its_usage() {
    let AgyCase {
        mut lab, one, moved_at, ..
    } = agy_case();
    agy_delete(&one, 0);
    lab.scan();
    assert_eq!(lab.central.at_hour(moved_at), 100);
    assert_eq!(lab.central.total("i"), 137);
    assert_eq!(lab.kept_entries(), 1);
}

#[test]
fn an_antigravity_step_moved_between_conversations_counts_once() {
    let AgyCase {
        mut lab,
        one,
        two,
        moved_at,
    } = agy_case();
    agy_delete(&one, 0);
    agy_put(&two, 1, "usage-moved", moved_at, 100);
    lab.scan();
    assert_eq!(lab.central.total("i"), 137);
    assert_eq!(lab.kept_entries(), 0);
}

#[test]
fn a_deleted_antigravity_conversation_keeps_its_usage_through_the_record_index() {
    let AgyCase {
        mut lab, one, moved_at, ..
    } = agy_case();
    fs::remove_file(&one).unwrap();
    lab.scan();
    assert_eq!(lab.central.at_hour(moved_at), 100);
    assert_eq!(lab.central.total("i"), 137);
    assert_eq!(lab.kept_entries(), 1);
    lab.scan();
    assert_eq!(lab.central.total("i"), 137);
}

fn touched(path: &Path, at: i64) {
    let time = UNIX_EPOCH + std::time::Duration::from_millis(at as u64);
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(time))
        .unwrap();
}

#[test]
fn an_antigravity_step_moved_into_a_database_past_the_page_is_counted_once() {
    const PAGE: i64 = 2_000;
    let mut lab = Lab::new("antigravity");
    let at = hour_ago(8);
    let dbs: Vec<PathBuf> = (0..=PAGE)
        .map(|n| {
            let db = agy_db(&lab, &format!("conversation-{n:05}"));
            agy_put(&db, 0, &format!("usage-{n:05}"), at, 100);
            touched(&db, at + n * 1000);
            db
        })
        .collect();
    let newest = &dbs[PAGE as usize];
    agy_put(newest, 1, "usage-moved", at, 50);
    touched(newest, at + (PAGE + 1) * 1000);
    let mut settled = Vec::new();
    for _ in 0..3 {
        lab.scan();
        settled.push(lab.central.total("i"));
    }
    let before = (PAGE as u64 + 1) * 100 + 50;
    assert_eq!(settled.last(), Some(&before), "{settled:?}");

    let later = at + HOUR;
    for (n, db) in dbs.iter().enumerate() {
        agy_put(db, 2, &format!("later-{n:05}"), later, 100);
        touched(db, later + n as i64 * 1000);
    }
    agy_delete(newest, 1);
    touched(newest, later + (PAGE + 1) * 1000);
    let oldest = &dbs[0];
    agy_put(oldest, 3, "usage-moved", at, 50);
    touched(oldest, later - 1000);
    let after = before + (PAGE as u64 + 1) * 100;
    let mut totals = Vec::new();
    let mut partial = false;
    for _ in 0..4 {
        let answer = lab.scan();
        partial |= answer["kinds"]["antigravity"]["partial"] == true;
        totals.push(lab.central.total("i"));
    }
    assert!(partial, "the oldest database was left past the page: {totals:?}");
    assert_eq!(
        totals[0],
        after - 100,
        "only the unread later step is missing; the moved step is kept once"
    );
    assert!(
        totals.iter().all(|total| *total <= after),
        "never counted twice: {totals:?}"
    );
    assert_eq!(totals.last(), Some(&after), "{totals:?}");
    assert_eq!(lab.kept_entries(), 0);
}

#[test]
fn a_scan_of_kinds_without_record_evidence_leaves_no_index() {
    let mut lab = Lab::new("zcode");
    lab.scan();
    assert!(!lab.ccs.path().join(RECORDS).exists());
    let mut lab = Lab::new("devin");
    let conn = devin_db(&lab);
    devin_reply(&conn, 1, "one", hour_ago(2), 10);
    lab.scan();
    assert!(lab.ccs.path().join(RECORDS).exists());
}

#[test]
fn a_deleted_antigravity_conversation_needs_only_the_record_index_to_keep_its_usage() {
    for lost in ["entry", "folder"] {
        let AgyCase {
            mut lab, one, moved_at, ..
        } = agy_case();
        let cache = lab.ccs.path().join("antigravity-dbs-v1");
        match lost {
            "entry" => {
                let walked = if cfg!(windows) {
                    one.clone()
                } else {
                    util::realpath(&one)
                };
                fs::remove_file(cache.join(format!("{}.agy", util::filekey("antigravity", &walked)))).unwrap()
            }
            _ => fs::remove_dir_all(&cache).unwrap(),
        }
        fs::remove_file(&one).unwrap();
        let answer = lab.scan();
        assert_ne!(answer["kinds"]["antigravity"]["partial"], true, "{lost}: {answer}");
        assert_eq!(lab.central.at_hour(moved_at), 100, "{lost}");
        assert_eq!(lab.central.total("i"), 137, "{lost}");
    }
}

#[test]
fn a_deleted_antigravity_conversation_without_its_record_index_shows_partial() {
    let AgyCase { mut lab, one, .. } = agy_case();
    fs::remove_dir_all(lab.ccs.path().join(RECORDS)).unwrap();
    fs::remove_file(&one).unwrap();
    let answer = lab.scan();
    assert_eq!(answer["kinds"]["antigravity"]["partial"], true, "{answer}");
    assert_eq!(lab.central.total("i"), 7, "delivered without it, the loss shown");
}

#[test]
fn entries_of_files_the_central_no_longer_holds_and_stray_temp_files_are_removed() {
    let DevinCase { mut lab, .. } = devin_case();
    assert_eq!(lab.entries().len(), 1);
    fs::write(lab.records().join("stray.rec.next"), b"partial").unwrap();
    fs::write(lab.ccs.path().join(RECORDS).join("reread.bin.next"), b"partial").unwrap();
    lab.scan();
    assert_eq!(lab.entries().len(), 1, "a held file keeps its entry");
    fs::remove_file(lab.home.path().join(".local/share/devin/cli/sessions.db")).unwrap();
    lab.central = Central::default();
    lab.scan();
    assert!(lab.entries().is_empty(), "{:?}", lab.entries());
    assert!(!lab.ccs.path().join(RECORDS).join("reread.bin.next").exists());
}

#[test]
fn a_store_that_appears_later_keeps_the_usage_of_a_run_deleted_inside_it() {
    let CursorCase { mut lab, .. } = cursor_case();
    let c = cursor_store(&lab, "c-project");
    cursor_run(&c, "run-c", hour_ago(6), 40);
    cursor_run(&c, "run-c-keeper", hour_ago(6) + 1000, 2);
    lab.scan();
    assert_eq!(lab.central.total("i"), 179);
    cursor_delete(&c, "run-c");
    lab.scan();
    assert_eq!(
        lab.central.total("i"),
        179,
        "the later store's deleted run keeps its usage"
    );
    assert_eq!(lab.kept_entries(), 1);
}

#[test]
fn a_central_without_cursor_tombstones_drops_a_deleted_store_as_before() {
    let CursorCase { mut lab, a, .. } = cursor_case();
    lab.declares_cursor_tombstones = false;
    let filekey = util::filekey("cursor", &a);
    let entry = |lab: &Lab, suffix: &str| lab.records().join(format!("{filekey}.{suffix}")).exists();
    assert!(entry(&lab, "rec"));
    fs::remove_file(&a).unwrap();
    let gone = lab.scan();
    assert!(
        !lab.central.prints.contains_key(&filekey),
        "the whole snapshot drops the store: {gone}"
    );
    assert_eq!(lab.central.total("i"), 7, "the base's loss, not a stall: {gone}");
    assert_eq!(lab.kept_entries(), 0, "{:?}", lab.entries());
    lab.scan();
    assert!(!entry(&lab, "rec") && !entry(&lab, "kep"), "{:?}", lab.entries());
    assert_eq!(lab.entries().len(), 1, "the other store keeps its entry");
}

#[test]
fn the_entry_of_a_deleted_store_leaves_once_the_central_drops_it() {
    let CursorCase { mut lab, a, .. } = cursor_case();
    let filekey = util::filekey("cursor", &a);
    let entry = |lab: &Lab, suffix: &str| lab.records().join(format!("{filekey}.{suffix}")).exists();
    assert!(entry(&lab, "rec"));
    assert_eq!(lab.entries().len(), 2);
    fs::remove_file(&a).unwrap();
    lab.scan();
    assert!(
        lab.central.prints.contains_key(&filekey),
        "the deleted store is kept by its tombstone"
    );
    assert!(entry(&lab, "kep"), "{:?}", lab.entries());
    assert_eq!(lab.central.total("i"), 137);
    lab.min_date_ms = hour_ago(4) + HOUR;
    let aged = lab.scan();
    assert_ne!(aged["kinds"]["cursor"]["partial"], true, "{aged}");
    assert!(
        aged["kinds"]["cursor"]["fingerprints"].get(&filekey).is_none(),
        "the tombstone leaves with the window: {aged}"
    );
    lab.central.prints.remove(&filekey);
    lab.central.rows.remove(&filekey);
    lab.scan();
    assert!(!entry(&lab, "rec") && !entry(&lab, "kep"), "{:?}", lab.entries());
    assert_eq!(lab.entries().len(), 1, "the other store keeps its entry");
}

fn omp_turn(at: i64, id: &str, input: u64) -> String {
    json!({"type": "message", "id": id, "timestamp": at,
        "message": {"role": "assistant", "model": "fixture-model",
            "usage": {"input": input, "output": 1, "cacheRead": 0, "cacheWrite": 0}}})
    .to_string()
        + "\n"
}

fn graves(answer: &Value, kind: &str) -> usize {
    answer["kinds"][kind]["fingerprints"]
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

fn copies_deleted_together(lead: usize, restored: usize) -> (u64, u64, usize, usize) {
    let mut lab = Lab::new("omp");
    let at = hour_ago(3);
    let sessions = lab.home.path().join(".omp/agent/sessions");
    let files = [
        (sessions.join("one/2026-12-17T10-00-00_one.jsonl"), "own-one", 5),
        (sessions.join("two/2026-12-17T10-00-00_two.jsonl"), "own-two", 7),
    ];
    let bodies: Vec<String> = files
        .iter()
        .map(|(_, own, input)| omp_turn(at, "shared", 41) + &omp_turn(at + 60_000, own, *input))
        .collect();
    for ((path, _, _), body) in files.iter().zip(&bodies) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    }
    lab.scan();
    let first = util::filekey("omp", &util::realpath(&files[lead].0));
    assert!(lab.central.prints.contains_key(&first));
    let mut prints: Vec<(String, Value)> = std::mem::take(&mut lab.central.prints).into_iter().collect();
    prints.sort_by_key(|(key, _)| *key != first);
    lab.central.prints = prints.into_iter().collect();
    assert_eq!(lab.central.prints.keys().next(), Some(&first));
    for (path, _, _) in &files {
        fs::remove_file(path).unwrap();
    }
    let gone = lab.scan();
    assert!(gone["kinds"]["omp"].is_object(), "the deleted OMP kind answer exists");
    assert_eq!(graves(&gone, "omp"), 2);
    assert_ne!(gone["kinds"]["omp"]["partial"], true);
    let kept = lab.central.total("i");
    let sizes: Vec<u64> = files
        .iter()
        .map(|(path, _, _)| {
            fs::metadata(
                lab.records()
                    .join(format!("{}.kep", util::filekey("omp", &util::realpath(path)))),
            )
            .unwrap()
            .len()
        })
        .collect();
    assert_ne!(sizes[0], sizes[1]);
    let holder = usize::from(sizes[1] > sizes[0]);
    fs::write(&files[restored].0, &bodies[restored]).unwrap();
    let back = lab.scan();
    assert!(back["kinds"]["omp"].is_object(), "the restored OMP kind answer exists");
    assert_eq!(graves(&back, "omp"), 1);
    (kept, lab.central.total("i"), lab.kept_entries(), holder)
}

#[test]
fn records_shared_by_files_deleted_together_count_once_whichever_file_the_prior_lists_first() {
    let mut holders = std::collections::BTreeSet::new();
    for lead in [0, 1] {
        for restored in [0, 1] {
            let (kept, back, entries, holder) = copies_deleted_together(lead, restored);
            holders.insert(holder);
            assert_eq!(kept, 41 + 5 + 7, "lead {lead}: the shared turn once and both own turns");
            assert_eq!(back, 41 + 5 + 7, "lead {lead}, restored {restored}: counted once");
            assert_eq!(entries, 1, "lead {lead}, restored {restored}: one tombstone left");
        }
    }
    assert_eq!(holders.len(), 2, "each file held the shared turn in one order");
}

#[cfg(unix)]
mod unix_permissions_blocked_writes {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    struct ReadOnly(PathBuf);

    impl Drop for ReadOnly {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Blocked {
        Nothing,
        SomeWrites,
        Folder,
    }

    fn deletions_under(blocked: Blocked) -> ((u64, usize, bool), bool, u64) {
        let mut lab = Lab::new("omp");
        let at = hour_ago(3);
        let sessions = lab.home.path().join(".omp/agent/sessions/p");
        fs::create_dir_all(&sessions).unwrap();
        let a = sessions.join("2026-12-17T10-00-00_a.jsonl");
        let b = sessions.join("2026-12-17T10-00-00_b.jsonl");
        let c = sessions.join("2026-12-17T10-00-00_c.jsonl");
        fs::write(&a, omp_turn(at, "a-1", 10) + &omp_turn(at + 60_000, "a-2", 20)).unwrap();
        fs::write(&b, omp_turn(at, "b-1", 5)).unwrap();
        fs::write(&c, omp_turn(at, "c-1", 7)).unwrap();
        lab.scan();
        assert_eq!(lab.central.total("i"), 42);
        fs::write(&a, omp_turn(at, "a-1", 10)).unwrap();
        fs::remove_file(&c).unwrap();
        let before: Vec<(PathBuf, Vec<u8>)> = lab
            .entries()
            .into_iter()
            .map(|path| (path.clone(), fs::read(&path).unwrap()))
            .collect();
        let guard = match blocked {
            Blocked::Nothing => None,
            Blocked::SomeWrites => {
                for (path, _) in &before {
                    let key = path
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .split('.')
                        .next()
                        .unwrap()
                        .to_string();
                    for suffix in [".rec.next", ".kep.next", ".fresh.next"] {
                        fs::create_dir(lab.records().join(format!("{key}{suffix}"))).unwrap();
                    }
                }
                None
            }
            Blocked::Folder => {
                fs::set_permissions(lab.records(), fs::Permissions::from_mode(0o500)).unwrap();
                Some(ReadOnly(lab.records()))
            }
        };
        let answer = lab.scan();
        drop(guard);
        let reading = &answer["kinds"]["omp"];
        let decided = (
            lab.central.total("i"),
            graves(&answer, "omp"),
            reading["partial"] == true,
        );
        let kept_index = before
            .iter()
            .all(|(path, bytes)| fs::read(path).is_ok_and(|now| &now == bytes));
        for entry in fs::read_dir(lab.records()).unwrap().flatten() {
            if entry.file_type().unwrap().is_dir() {
                fs::remove_dir(entry.path()).unwrap();
            }
        }
        lab.scan();
        (decided, kept_index, lab.central.total("i"))
    }

    #[test]
    fn blocked_record_writes_give_the_same_decisions_and_keep_the_old_index() {
        let writable = deletions_under(Blocked::Nothing);
        assert_eq!(
            (writable.0.1, writable.0.2, writable.1),
            (1, false, false),
            "writable: {writable:?}"
        );
        for blocked in [Blocked::SomeWrites, Blocked::Folder] {
            assert_eq!(
                deletions_under(blocked),
                (writable.0, true, writable.2),
                "{blocked:?}: (total, graves, partial) as writable, old index kept, total once the writes work again"
            );
        }
    }

    #[test]
    fn grown_and_new_files_under_blocked_folder_do_not_claim_recorded_and_recover_before_deletion() {
        let mut lab = Lab::new("omp");
        let at = hour_ago(3);
        let sessions = lab.home.path().join(".omp/agent/sessions/p");
        fs::create_dir_all(&sessions).unwrap();
        let grown = sessions.join("2026-12-17T10-00-00_grown.jsonl");
        let steady = sessions.join("2026-12-17T10-00-00_steady.jsonl");
        let created = sessions.join("2026-12-17T10-00-00_created.jsonl");
        fs::write(&grown, omp_turn(at, "g-1", 100)).unwrap();
        fs::write(&steady, omp_turn(at, "s-1", 50)).unwrap();
        let pass1 = lab.scan();
        assert_eq!(lab.central.total("i"), 150);
        let grown_key = aac_usage::util::filekey("omp", &aac_usage::util::realpath(&grown));
        let steady_key = aac_usage::util::filekey("omp", &aac_usage::util::realpath(&steady));
        assert_eq!(pass1["kinds"]["omp"]["fingerprints"][&grown_key]["recorded"], true);
        assert_eq!(pass1["kinds"]["omp"]["fingerprints"][&steady_key]["recorded"], true);
        let old_rec_path = lab.records().join(format!("{grown_key}.rec"));
        let old_rec_bytes = fs::read(&old_rec_path).unwrap();

        fs::write(&grown, omp_turn(at, "g-1", 100) + &omp_turn(at + 60_000, "g-2", 250)).unwrap();
        fs::write(&created, omp_turn(at, "c-1", 75)).unwrap();
        let created_key = aac_usage::util::filekey("omp", &aac_usage::util::realpath(&created));
        fs::set_permissions(lab.records(), fs::Permissions::from_mode(0o500)).unwrap();
        let guard = ReadOnly(lab.records());
        let pass2 = lab.scan();
        drop(guard);

        assert_eq!(lab.central.total("i"), 475);
        assert_ne!(pass2["kinds"]["omp"]["partial"], true, "{pass2}");
        assert!(
            pass2["kinds"]["omp"]["fingerprints"][&grown_key]
                .get("recorded")
                .is_none(),
            "failed rename must not claim recorded for grown file: {pass2}"
        );
        assert!(
            pass2["kinds"]["omp"]["fingerprints"][&created_key]
                .get("recorded")
                .is_none(),
            "failed rename must not claim recorded for new file: {pass2}"
        );
        assert_eq!(
            pass2["kinds"]["omp"]["fingerprints"][&steady_key]["recorded"], true,
            "untouched file keeps recorded claim"
        );
        assert_eq!(
            fs::read(&old_rec_path).unwrap(),
            old_rec_bytes,
            "old .rec stays in place when rename fails"
        );
        assert!(!lab.records().join(format!("{created_key}.rec")).exists());

        let pass3 = lab.scan();
        assert_eq!(lab.central.total("i"), 475);
        assert_ne!(pass3["kinds"]["omp"]["partial"], true, "{pass3}");
        assert_eq!(pass3["kinds"]["omp"]["fingerprints"][&grown_key]["recorded"], true);
        assert_eq!(pass3["kinds"]["omp"]["fingerprints"][&created_key]["recorded"], true);
        assert_ne!(
            fs::read(&old_rec_path).unwrap(),
            old_rec_bytes,
            "healthy pass must rewrite stale .rec without further file change"
        );
        assert!(lab.records().join(format!("{created_key}.rec")).exists());

        fs::remove_file(&grown).unwrap();
        fs::remove_file(&created).unwrap();
        let pass4 = lab.scan();
        assert_eq!(
            lab.central.total("i"),
            475,
            "deleting grown and created files after healthy pass keeps 100% of usage: {pass4}"
        );
        assert_eq!(graves(&pass4, "omp"), 2);
    }
}
