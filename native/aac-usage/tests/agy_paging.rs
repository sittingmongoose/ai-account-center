use aac_usage::{discover::Env, protocol, util};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;
const PAGE: usize = 2_000;
const KEPT_MANIFESTS: usize = 4;

type Sent = BTreeMap<String, BTreeSet<(i64, u64)>>;

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64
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

struct Step<'a> {
    id: &'a str,
    at_ms: Option<i64>,
    input: u64,
    model: Model<'a>,
}

enum Model<'a> {
    Named(&'a str, u64),
    Unnamed(u64),
}

fn metadata(step: &Step<'_>) -> Vec<u8> {
    let (model, usage_id) = match step.model {
        Model::Named(name, id) => ([bytes(12, name.as_bytes()), number(1, id)].concat(), 0),
        Model::Unnamed(id) => (number(1, id), id),
    };
    let usage = [
        number(1, usage_id),
        number(2, step.input),
        number(3, 7),
        bytes(11, step.id.as_bytes()),
    ]
    .concat();
    let mut meta = [bytes(24, &model), bytes(9, &usage)].concat();
    if let Some(at) = step.at_ms {
        let stamp = [number(1, (at / 1000) as u64), number(2, (at % 1000) as u64 * 1_000_000)].concat();
        meta.extend(bytes(8, &stamp));
    }
    meta
}

fn conversation(path: &Path, trajectory_ms: Option<i64>) -> Connection {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let connection = Connection::open(path).unwrap();
    connection
        .execute_batch("PRAGMA synchronous = OFF; PRAGMA journal_mode = MEMORY;")
        .unwrap();
    connection
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS steps (idx INTEGER, metadata BLOB);
             CREATE TABLE IF NOT EXISTS trajectory_metadata_blob (data BLOB);",
        )
        .unwrap();
    if let Some(at) = trajectory_ms {
        let stamp = number(1, (at / 1000) as u64);
        connection.execute("DELETE FROM trajectory_metadata_blob", []).unwrap();
        connection
            .execute("INSERT INTO trajectory_metadata_blob VALUES (?1)", [bytes(2, &stamp)])
            .unwrap();
    }
    connection
}

fn append(path: &Path, trajectory_ms: Option<i64>, steps: &[Step<'_>]) {
    let connection = conversation(path, trajectory_ms);
    let next: i64 = connection
        .query_row("SELECT COALESCE(MAX(idx), -1) + 1 FROM steps", [], |row| row.get(0))
        .unwrap();
    for (offset, step) in steps.iter().enumerate() {
        connection
            .execute(
                "INSERT INTO steps VALUES (?1, ?2)",
                rusqlite::params![next + offset as i64, metadata(step)],
            )
            .unwrap();
    }
}

fn touched(path: &Path, at: i64) {
    let time = UNIX_EPOCH + Duration::from_millis(at as u64);
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(time))
        .unwrap();
}

fn one(id: &str, at: i64, input: u64) -> Step<'_> {
    Step {
        id,
        at_ms: Some(at),
        input,
        model: Model::Named("claude-opus-4-6", 1026),
    }
}

struct Lab {
    home: tempfile::TempDir,
    ccs: tempfile::TempDir,
}

impl Lab {
    fn new() -> Lab {
        Lab {
            home: tempfile::Builder::new()
                .tempdir_in(util::realpath(&std::env::temp_dir()))
                .unwrap(),
            ccs: tempfile::tempdir().unwrap(),
        }
    }

    fn conversations(&self) -> PathBuf {
        self.home.path().join(".gemini/antigravity/conversations")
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

    fn cache_dir(&self) -> PathBuf {
        self.ccs.path().join("antigravity-dbs-v1")
    }

    fn entries(&self) -> usize {
        fs::read_dir(self.cache_dir()).map_or(0, |names| {
            names
                .flatten()
                .filter(|name| name.file_name().to_string_lossy().ends_with(".agy"))
                .count()
        })
    }

    fn records_dir(&self) -> PathBuf {
        self.ccs.path().join("analytics-records-v1")
    }

    fn entry(&self, db: &Path) -> PathBuf {
        let walked = if cfg!(windows) {
            db.to_path_buf()
        } else {
            util::realpath(db)
        };
        self.cache_dir()
            .join(format!("{}.agy", util::filekey("antigravity", &walked)))
    }

    fn scan(&self, prior: Option<&Value>, extra: Value) -> Value {
        protocol::scan_persistent(&request(prior, extra), self.home.path(), &self.env())
    }

    fn whole(&self, prior: Option<&Value>, extra: Value) -> Value {
        protocol::scan(&request(prior, extra), self.home.path(), &self.env())
    }
}

fn request(prior: Option<&Value>, extra: Value) -> protocol::Request {
    let fingerprints = prior.map_or_else(
        || json!({}),
        |answer| json!({"antigravity": answer["kinds"]["antigravity"]["fingerprints"].clone()}),
    );
    let mut body = json!({
        "kinds": ["antigravity"],
        "minDateMs": 0,
        "deadlineMs": 80000,
        "presence": false,
        "fingerprints": fingerprints,
    });
    for (key, value) in extra.as_object().unwrap() {
        body[key] = value.clone();
    }
    protocol::parse_request(body.to_string().as_bytes()).unwrap()
}

fn input(answer: &Value) -> u64 {
    answer["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["k"] == "antigravity")
        .map(|row| row["i"].as_u64().unwrap())
        .sum()
}

fn read(answer: &Value) -> &Value {
    &answer["kinds"]["antigravity"]
}

fn prints(answer: &Value) -> usize {
    read(answer)["fingerprints"]
        .as_object()
        .map_or(0, |prints| prints.len())
}

fn head(answer: &Value) -> Option<String> {
    read(answer)["fingerprints"]
        .as_object()
        .and_then(|prints| prints.values().next())
        .and_then(|print| print["head"].as_str())
        .map(str::to_string)
}

#[derive(Default)]
struct Central {
    head: Option<String>,
    usage: u64,
}

impl Central {
    fn apply(&mut self, answer: &Value) -> u64 {
        let Some(head) = head(answer) else {
            return self.usage;
        };
        let rows = answer["rows"].as_array().is_some_and(|rows| !rows.is_empty());
        if rows || self.head.as_deref() != Some(head.as_str()) {
            self.usage = input(answer);
        }
        self.head = Some(head);
        self.usage
    }
}

fn many(lab: &Lab, count: usize, at: i64) -> Vec<PathBuf> {
    let ids: Vec<String> = (0..count).map(|n| format!("usage-{n:05}")).collect();
    (0..count)
        .map(|n| {
            let db = lab.conversations().join(format!("conversation-{n:05}.db"));
            append(&db, None, &[one(&ids[n], at, 100)]);
            touched(&db, at - HOUR + n as i64 * 1000);
            db
        })
        .collect()
}

#[test]
fn a_home_past_the_database_page_delivers_what_it_read_and_completes_over_scans() {
    let lab = Lab::new();
    let at = (now_ms() - 2 * HOUR) / 1000 * 1000;
    many(&lab, PAGE + 1, at);

    let mut central = Central::default();
    let first = lab.scan(None, json!({}));
    assert_eq!(read(&first)["partial"], true, "{}", read(&first));
    assert_eq!(read(&first)["searchLimit"], json!({"read": PAGE, "found": PAGE + 1}));
    assert_eq!(prints(&first), 1);
    assert_eq!(
        central.apply(&first),
        100 * PAGE as u64,
        "the page it read is delivered"
    );

    let second = lab.scan(Some(&first), json!({}));
    assert!(read(&second).get("partial").is_none(), "{}", read(&second));
    assert_eq!(
        central.apply(&second),
        100 * (PAGE as u64 + 1),
        "the next scan reads the rest"
    );

    let settled = lab.scan(Some(&second), json!({}));
    assert!(read(&settled).get("partial").is_none());
    assert_eq!(head(&settled), head(&second), "nothing changed");
    assert_eq!(central.apply(&settled), 100 * (PAGE as u64 + 1));
}

#[test]
fn a_database_changed_past_the_page_keeps_its_last_known_content() {
    let lab = Lab::new();
    let at = (now_ms() - 3 * HOUR) / 1000 * 1000;
    let dbs = many(&lab, PAGE + 1, at);
    let mut central = Central::default();
    let first = lab.scan(None, json!({}));
    central.apply(&first);
    let whole = lab.scan(Some(&first), json!({}));
    assert_eq!(central.apply(&whole), 100 * (PAGE as u64 + 1));

    let later = at + HOUR;
    for (n, db) in dbs.iter().enumerate() {
        let id = format!("later-{n:05}");
        append(db, None, &[one(&id, later, 100)]);
        touched(db, later + n as i64 * 1000);
    }
    let over = lab.scan(Some(&whole), json!({}));
    assert_eq!(read(&over)["partial"], true, "{}", read(&over));
    assert_eq!(read(&over)["searchLimit"], json!({"read": PAGE, "found": PAGE + 1}));
    assert_eq!(
        central.apply(&over),
        200 * PAGE as u64 + 100,
        "the unread database keeps its last known usage"
    );

    let caught_up = lab.scan(Some(&over), json!({}));
    assert!(read(&caught_up).get("partial").is_none(), "{}", read(&caught_up));
    assert_eq!(central.apply(&caught_up), 200 * (PAGE as u64 + 1));
}

#[test]
fn a_delivered_database_past_the_page_without_its_cache_entry_freezes_until_it_is_read() {
    let lab = Lab::new();
    let at = (now_ms() - 3 * HOUR) / 1000 * 1000;
    many(&lab, PAGE, at);
    let mut central = Central::default();
    let first = lab.scan(None, json!({}));
    assert!(read(&first).get("partial").is_none(), "{}", read(&first));
    assert_eq!(central.apply(&first), 100 * PAGE as u64);

    fs::remove_dir_all(lab.cache_dir()).unwrap();
    fs::remove_dir_all(lab.records_dir()).unwrap();
    let newest = lab.conversations().join("conversation-newest.db");
    append(&newest, None, &[one("usage-newest", at + HOUR, 500)]);
    touched(&newest, at + HOUR);
    let frozen = lab.scan(Some(&first), json!({}));
    assert_eq!(read(&frozen)["partial"], true, "{}", read(&frozen));
    assert_eq!(read(&frozen)["searchLimit"], json!({"read": PAGE, "found": PAGE + 1}));
    assert_eq!(read(&frozen)["fingerprints"], json!({}), "{}", read(&frozen));
    assert_eq!(
        central.apply(&frozen),
        100 * PAGE as u64,
        "the oldest database was delivered before and is unknown now"
    );

    let rebuilt = lab.scan(Some(&first), json!({}));
    assert_eq!(
        read(&rebuilt)["partial"],
        true,
        "delivered without its manifest, so deletions since the last scan are not known: {}",
        read(&rebuilt)
    );
    assert!(read(&rebuilt).get("searchLimit").is_none(), "{}", read(&rebuilt));
    assert_eq!(central.apply(&rebuilt), 100 * PAGE as u64 + 500);

    let known = lab.scan(Some(&rebuilt), json!({}));
    assert!(read(&known).get("partial").is_none(), "{}", read(&known));
    assert_eq!(central.apply(&known), 100 * PAGE as u64 + 500);
}

fn message_keys(answer: &Value, into: &mut Sent) {
    for message in answer["messages"].as_array().unwrap() {
        if message["k"] == "antigravity" {
            into.entry(message["key"].as_str().unwrap().to_string())
                .or_default()
                .insert((message["at"].as_i64().unwrap(), message["i"].as_u64().unwrap()));
        }
    }
}

fn late_read_messages(others_offset: i64, late_offset: i64) -> (Sent, i64, i64, u64) {
    let lab = Lab::new();
    let at = (now_ms() - 5 * HOUR) / 1000 * 1000;
    let dbs = many(&lab, PAGE + 1, at);
    let extra = json!({"messages": true});
    let mut sent = BTreeMap::new();
    let first = lab.scan(None, extra.clone());
    assert_eq!(read(&first)["partial"], true, "{}", read(&first));
    assert_eq!(prints(&first), 1);
    message_keys(&first, &mut sent);

    for (n, db) in dbs.iter().enumerate().skip(1) {
        let id = format!("later-{n:05}");
        append(db, None, &[one(&id, at + others_offset, 100)]);
        touched(db, at + others_offset + n as i64 * 1000);
    }
    append(&dbs[0], None, &[one("late-later", at + late_offset, 100)]);
    touched(&dbs[0], at - HOUR);

    let second = lab.scan(Some(&first), extra.clone());
    assert_eq!(read(&second)["partial"], true, "{}", read(&second));
    message_keys(&second, &mut sent);

    let third = lab.scan(Some(&second), extra.clone());
    assert!(read(&third).get("partial").is_none(), "{}", read(&third));
    message_keys(&third, &mut sent);

    let settled = lab.scan(Some(&third), extra);
    message_keys(&settled, &mut sent);
    (sent, at, at + late_offset, input(&third))
}

fn assert_every_message_once(sent: &Sent, at: i64, late_at: i64) {
    let messages: Vec<(i64, u64)> = sent.values().flatten().copied().collect();
    assert_eq!(messages.len(), sent.len(), "a key that carried two different messages");
    assert_eq!(
        messages.iter().filter(|(when, _)| *when == at).count(),
        PAGE + 1,
        "every first-round message, the late database's included"
    );
    assert_eq!(
        messages.iter().filter(|(when, _)| *when == late_at).count(),
        1,
        "the late database's second message"
    );
    assert_eq!(sent.len(), 2 * (PAGE + 1), "every message under one key");
}

#[test]
fn messages_of_a_database_read_late_past_the_page_arrive_when_the_page_moved_hours_ahead() {
    let (sent, at, late_at, paged_input) = late_read_messages(3 * HOUR, HOUR);
    assert_eq!(paged_input, 200 * (PAGE as u64 + 1), "hourly rows stay whole");
    assert_every_message_once(&sent, at, late_at);
}

#[test]
fn messages_of_a_database_read_late_past_the_page_arrive_within_the_lookback() {
    let (sent, at, late_at, paged_input) = late_read_messages(20 * 60_000, 10 * 60_000);
    assert_eq!(paged_input, 200 * (PAGE as u64 + 1));
    assert_every_message_once(&sent, at, late_at);
}

#[test]
fn a_suspect_scan_prunes_orphaned_entries_and_temporary_files() {
    let lab = Lab::new();
    let at = (now_ms() - 3 * HOUR) / 1000 * 1000;
    let dbs = many(&lab, PAGE, at);
    let first = lab.scan(None, json!({}));
    assert!(read(&first).get("partial").is_none(), "{}", read(&first));
    let orphan = lab.cache_dir().join(format!("{}.agy", "0".repeat(64)));
    fs::copy(lab.entry(&dbs[1]), &orphan).unwrap();
    let temporary = lab.cache_dir().join(format!("{}.agy.next", "1".repeat(64)));
    fs::write(&temporary, b"left by a write that stopped").unwrap();
    fs::remove_file(lab.entry(&dbs[0])).unwrap();
    let later = at + HOUR;
    for (n, db) in dbs.iter().enumerate().skip(1) {
        let id = format!("later-{n:05}");
        append(db, None, &[one(&id, later, 100)]);
        touched(db, later + n as i64 * 1000);
    }
    let newest = lab.conversations().join("conversation-newest.db");
    append(&newest, None, &[one("usage-newest", later, 100)]);
    touched(&newest, later + 2_500_000);

    let frozen = lab.scan(Some(&first), json!({}));
    assert_eq!(read(&frozen)["fingerprints"], json!({}), "{}", read(&frozen));
    assert_eq!(read(&frozen)["partial"], true, "{}", read(&frozen));
    assert!(
        !orphan.exists(),
        "an entry no listing or manifest names is pruned on a suspect scan"
    );
    assert!(
        !temporary.exists(),
        "a temporary file left by a stopped write is removed"
    );
    assert!(lab.entry(&dbs[1]).is_file());
}

fn depth_home(lab: &Lab, at: i64) -> (PathBuf, PathBuf) {
    let shown = lab.conversations().join("a.db");
    let moved = lab.conversations().join("b.db");
    append(&shown, None, &[one("a-0", at, 100)]);
    append(&moved, None, &[one("b-0", at, 100), one("b-1", at, 100)]);
    (shown, moved)
}

fn hide(lab: &Lab, moved: &Path) -> PathBuf {
    let deep = (0..33).fold(lab.conversations(), |path, _| path.join("d"));
    fs::create_dir_all(&deep).unwrap();
    let hidden = deep.join("b.db");
    fs::rename(moved, &hidden).unwrap();
    hidden
}

fn reveal(lab: &Lab, hidden: &Path, moved: &Path) {
    fs::rename(hidden, moved).unwrap();
    fs::remove_dir_all(lab.conversations().join("d")).unwrap();
}

#[test]
fn a_database_moved_past_the_depth_limit_keeps_its_cached_usage_while_the_rest_flows() {
    let lab = Lab::new();
    let at = (now_ms() - 2 * HOUR) / 1000 * 1000;
    let (shown, moved) = depth_home(&lab, at);
    let mut central = Central::default();
    let first = lab.scan(None, json!({}));
    assert_eq!(central.apply(&first), 300);

    let hidden = hide(&lab, &moved);
    append(&shown, None, &[one("a-1", at, 400)]);
    let grown = lab.scan(Some(&first), json!({}));
    assert_eq!(read(&grown)["partial"], true, "{}", read(&grown));
    assert_eq!(read(&grown)["searchLimit"], json!({"read": 1, "found": null}));
    assert_eq!(prints(&grown), 1);
    assert_eq!(input(&grown), 700, "a's growth flows and the hidden b keeps its usage");
    central.apply(&grown);

    reveal(&lab, &hidden, &moved);
    let cleared = lab.scan(Some(&grown), json!({}));
    assert!(read(&cleared).get("partial").is_none(), "{}", read(&cleared));
    assert_eq!(central.apply(&cleared), 700);

    let whole = lab.whole(Some(&first), json!({}));
    assert_eq!(input(&whole), 700, "the whole read agrees");
}

fn damaged_cache_is_left_out_visibly_then_rebuilds(damage: impl Fn(&Lab, &Path)) {
    let lab = Lab::new();
    let at = (now_ms() - 2 * HOUR) / 1000 * 1000;
    let (shown, moved) = depth_home(&lab, at);
    let mut central = Central::default();
    let first = lab.scan(None, json!({}));
    assert_eq!(central.apply(&first), 300);
    assert!(lab.entry(&moved).is_file());

    damage(&lab, &moved);
    let hidden = hide(&lab, &moved);
    append(&shown, None, &[one("a-1", at, 400)]);
    let amber = lab.scan(Some(&first), json!({}));
    assert_eq!(read(&amber)["partial"], true, "{}", read(&amber));
    assert_eq!(prints(&amber), 1, "new hours keep flowing");
    assert_eq!(
        central.apply(&amber),
        500,
        "the unknown database is left out while the source shows partial"
    );

    reveal(&lab, &hidden, &moved);
    let rebuilt = lab.scan(Some(&amber), json!({}));
    assert!(read(&rebuilt).get("partial").is_none(), "{}", read(&rebuilt));
    assert_eq!(central.apply(&rebuilt), 700);

    let hidden = hide(&lab, &moved);
    append(&shown, None, &[one("a-2", at, 50)]);
    let again = lab.scan(Some(&rebuilt), json!({}));
    assert_eq!(read(&again)["partial"], true);
    assert_eq!(input(&again), 750, "the rebuilt cache covers the hidden database again");
    reveal(&lab, &hidden, &moved);
}

#[test]
fn a_lost_cache_freezes_then_rebuilds() {
    let lab = Lab::new();
    let at = (now_ms() - 2 * HOUR) / 1000 * 1000;
    let (shown, moved) = depth_home(&lab, at);
    let mut central = Central::default();
    let first = lab.scan(None, json!({}));
    assert_eq!(central.apply(&first), 300);

    fs::remove_dir_all(lab.cache_dir()).unwrap();
    fs::remove_dir_all(lab.records_dir()).unwrap();
    let hidden = hide(&lab, &moved);
    append(&shown, None, &[one("a-1", at, 400)]);
    let frozen = lab.scan(Some(&first), json!({}));
    assert_eq!(read(&frozen)["partial"], true, "{}", read(&frozen));
    assert_eq!(read(&frozen)["fingerprints"], json!({}), "{}", read(&frozen));
    assert_eq!(
        input(&frozen),
        0,
        "with no manifest a limited walk freezes as a whole read does"
    );
    assert_eq!(central.apply(&frozen), 300);

    reveal(&lab, &hidden, &moved);
    let rebuilt = lab.scan(Some(&first), json!({}));
    assert_eq!(
        read(&rebuilt)["partial"],
        true,
        "delivered without its manifest: {}",
        read(&rebuilt)
    );
    assert_eq!(central.apply(&rebuilt), 700);

    let known = lab.scan(Some(&rebuilt), json!({}));
    assert!(read(&known).get("partial").is_none(), "{}", read(&known));

    let hidden = hide(&lab, &moved);
    append(&shown, None, &[one("a-2", at, 50)]);
    let again = lab.scan(Some(&known), json!({}));
    assert_eq!(read(&again)["partial"], true);
    assert_eq!(input(&again), 750, "the rebuilt cache covers the hidden database again");
    reveal(&lab, &hidden, &moved);
}

#[test]
fn a_truncated_cache_entry_is_left_out_visibly_then_rebuilds() {
    damaged_cache_is_left_out_visibly_then_rebuilds(|lab, db| {
        let entry = lab.entry(db);
        let length = fs::metadata(&entry).unwrap().len();
        fs::OpenOptions::new()
            .write(true)
            .open(&entry)
            .unwrap()
            .set_len(length / 2)
            .unwrap();
    });
}

#[test]
fn a_corrupt_cache_entry_is_left_out_visibly_then_rebuilds() {
    damaged_cache_is_left_out_visibly_then_rebuilds(|lab, db| {
        let entry = lab.entry(db);
        let mut data = fs::read(&entry).unwrap();
        let middle = data.len() / 2;
        data[middle] ^= 0x55;
        fs::write(&entry, data).unwrap();
    });
}

#[test]
fn a_foreign_cache_entry_is_left_out_visibly_then_rebuilds() {
    damaged_cache_is_left_out_visibly_then_rebuilds(|lab, db| {
        let other = Lab::new();
        let at = (now_ms() - 2 * HOUR) / 1000 * 1000;
        let (_, other_moved) = depth_home(&other, at);
        other.scan(None, json!({}));
        fs::copy(other.entry(&other_moved), lab.entry(db)).unwrap();
    });
}

#[test]
fn a_deleted_database_with_window_usage_keeps_it_and_a_moved_copy_counts_once() {
    let lab = Lab::new();
    let at = (now_ms() - 2 * HOUR) / 1000 * 1000;
    let (shown, gone) = depth_home(&lab, at);
    let mut central = Central::default();
    let first = lab.scan(None, json!({}));
    assert_eq!(central.apply(&first), 300);

    let kept_copy = lab.home.path().join("b-kept.db");
    fs::copy(&gone, &kept_copy).unwrap();
    fs::remove_file(&gone).unwrap();
    append(&shown, None, &[one("a-1", at, 50)]);
    let deleted = lab.scan(Some(&first), json!({}));
    assert!(read(&deleted).get("partial").is_none(), "{}", read(&deleted));
    assert_eq!(input(&deleted), 350, "the deleted database keeps its usage");
    central.apply(&deleted);
    assert_eq!(
        input(&lab.whole(Some(&first), json!({}))),
        150,
        "a whole read drops it, as before"
    );

    let moved = lab.conversations().join("archive/b.db");
    fs::create_dir_all(moved.parent().unwrap()).unwrap();
    fs::copy(&kept_copy, &moved).unwrap();
    let returned = lab.scan(Some(&deleted), json!({}));
    assert_eq!(input(&returned), 350, "the moved copy dedupes against the kept one");
    assert_eq!(central.apply(&returned), 350);
}

#[test]
fn a_deleted_database_whose_entry_is_lost_is_left_out_visibly_until_its_usage_leaves_the_window() {
    let lab = Lab::new();
    let now = now_ms();
    let at = (now - 2 * HOUR) / 1000 * 1000;
    let later = (now - HOUR) / 1000 * 1000;
    let window = json!({"minDateMs": now - 31 * DAY});
    let (shown, gone) = depth_home(&lab, at);
    let mut central = Central::default();
    let first = lab.scan(None, window.clone());
    assert_eq!(central.apply(&first), 300);

    fs::remove_file(lab.entry(&gone)).unwrap();
    fs::remove_dir_all(lab.records_dir()).unwrap();
    fs::remove_file(&gone).unwrap();
    append(&shown, None, &[one("a-1", later, 50)]);
    let deleted = lab.scan(Some(&first), window.clone());
    assert_eq!(
        read(&deleted)["partial"],
        true,
        "a delivered database with no trusted entry is unknown: {}",
        read(&deleted)
    );
    assert_eq!(prints(&deleted), 1);
    assert_eq!(central.apply(&deleted), 150);

    append(&shown, None, &[one("a-2", later, 25)]);
    let flowing = lab.scan(Some(&deleted), window);
    assert_eq!(read(&flowing)["partial"], true, "{}", read(&flowing));
    assert_eq!(
        central.apply(&flowing),
        175,
        "new usage keeps flowing while the source is partial"
    );

    append(&shown, None, &[one("a-3", later, 5)]);
    let past = lab.scan(Some(&flowing), json!({"minDateMs": at + 1000}));
    assert!(
        read(&past).get("partial").is_none(),
        "the prior delivery's usage left the window: {}",
        read(&past)
    );
    assert_eq!(input(&past), 80);
}

#[test]
fn a_deleted_database_with_an_intact_entry_keeps_its_usage_without_partial() {
    let lab = Lab::new();
    let at = (now_ms() - 2 * HOUR) / 1000 * 1000;
    let (shown, gone) = depth_home(&lab, at);
    let first = lab.scan(None, json!({}));
    assert_eq!(input(&first), 300);
    fs::remove_file(&gone).unwrap();
    append(&shown, None, &[one("a-1", at, 50)]);
    let deleted = lab.scan(Some(&first), json!({}));
    assert!(read(&deleted).get("partial").is_none(), "{}", read(&deleted));
    assert_eq!(prints(&deleted), 1);
    assert_eq!(input(&deleted), 350);
}

#[test]
fn a_lost_cache_folder_with_a_deletion_since_the_last_scan_shows_partial_for_one_scan() {
    let lab = Lab::new();
    let at = (now_ms() - 2 * HOUR) / 1000 * 1000;
    let (shown, gone) = depth_home(&lab, at);
    let mut central = Central::default();
    let first = lab.scan(None, json!({}));
    assert_eq!(central.apply(&first), 300);

    fs::remove_dir_all(lab.cache_dir()).unwrap();
    fs::remove_dir_all(lab.records_dir()).unwrap();
    fs::remove_file(&gone).unwrap();
    append(&shown, None, &[one("a-1", at, 50)]);
    let lost = lab.scan(Some(&first), json!({}));
    assert_eq!(read(&lost)["partial"], true, "{}", read(&lost));
    assert_eq!(central.apply(&lost), 150, "delivered as a whole read, the loss shown");

    append(&shown, None, &[one("a-2", at, 25)]);
    let known = lab.scan(Some(&lost), json!({}));
    assert!(read(&known).get("partial").is_none(), "{}", read(&known));
    assert_eq!(central.apply(&known), 175);
}

#[test]
fn transient_databases_leave_no_entries_while_the_source_shows_partial() {
    let lab = Lab::new();
    let at = (now_ms() - 2 * HOUR) / 1000 * 1000;
    let (shown, moved) = depth_home(&lab, at);
    let first = lab.scan(None, json!({}));
    assert_eq!(input(&first), 300);
    fs::remove_file(lab.entry(&moved)).unwrap();
    let hidden = hide(&lab, &moved);
    append(&shown, None, &[one("a-1", at, 400)]);
    let bound = 2 + KEPT_MANIFESTS;
    for n in 0..12 {
        let transient = lab.conversations().join(format!("c{n:02}.db"));
        let id = format!("t-{n}");
        append(&transient, None, &[one(&id, at, 10)]);
        let answer = lab.scan(Some(&first), json!({}));
        assert!(
            lab.entries() <= bound,
            "entries at {n}: {}, past the listed databases and the kept snapshots",
            lab.entries()
        );
        assert_eq!(read(&answer)["partial"], true, "{}", read(&answer));
        fs::remove_file(&transient).unwrap();
    }
    reveal(&lab, &hidden, &moved);
    let rebuilt = lab.scan(Some(&first), json!({}));
    assert!(read(&rebuilt).get("partial").is_none(), "{}", read(&rebuilt));
    assert_eq!(input(&rebuilt), 700);
    assert!(lab.entries() <= bound, "{}", lab.entries());
}

#[test]
fn a_deleted_database_without_window_usage_leaves_the_cache() {
    let lab = Lab::new();
    let now = now_ms();
    let window = json!({"minDateMs": now - 31 * DAY});
    let old = lab.conversations().join("old.db");
    append(&old, None, &[one("old-0", now - 60 * DAY, 100)]);
    touched(&old, now - 59 * DAY);
    let live = lab.conversations().join("live.db");
    append(&live, None, &[one("live-0", now - 2 * HOUR, 100)]);
    let mut answer = lab.scan(None, window.clone());
    assert!(lab.entry(&old).is_file());

    fs::remove_file(&old).unwrap();
    for n in 0..6 {
        let id = format!("live-{}", n + 1);
        append(&live, None, &[one(&id, now - HOUR, 100)]);
        answer = lab.scan(Some(&answer), window.clone());
        assert!(read(&answer).get("partial").is_none(), "{}", read(&answer));
    }
    assert_eq!(input(&answer), 700);
    assert!(
        !lab.entry(&old).exists(),
        "the entry of a deleted, settled database is pruned"
    );
    let names: Vec<String> = fs::read_dir(lab.cache_dir())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".agy"))
        .collect();
    assert_eq!(names.len(), 1, "{names:?}");
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

fn random_step<'a>(rng: &mut Rng, id: &'a str, now: i64) -> Step<'a> {
    let at = match rng.below(4) {
        0 => None,
        1 => Some(now - 50 * DAY - rng.below(10 * DAY as u64) as i64),
        _ => Some(now - rng.below(40 * DAY as u64) as i64),
    };
    let model = match rng.below(3) {
        0 => Model::Named("gemini-3.1-pro", 1016),
        1 => Model::Named("antigravity custom", 9001),
        _ => Model::Unnamed(9001),
    };
    Step {
        id,
        at_ms: at,
        input: 10 + rng.below(90),
        model,
    }
}

fn comparable(answer: &Value) -> Value {
    json!({
        "rows": answer["rows"],
        "srows": answer["srows"],
        "messages": answer["messages"],
        "fingerprints": read(answer)["fingerprints"],
        "partial": read(answer)["partial"],
    })
}

#[test]
fn the_snapshot_from_cache_answers_as_a_whole_read() {
    let now = (now_ms() / 1000) * 1000;
    for seed in 1..=12u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let lab = Lab::new();
        let extra = json!({"minDateMs": now - 31 * DAY, "messages": true});
        let pool: Vec<String> = (0..40).map(|n| format!("shared-{seed}-{n}")).collect();
        let mut dbs: Vec<(PathBuf, Option<i64>)> = Vec::new();
        for n in 0..10 {
            let db = lab.conversations().join(format!("c{n:02}.db"));
            let trajectory = match rng.below(3) {
                0 => None,
                1 => Some(now - 45 * DAY),
                _ => Some(now - rng.below(20 * DAY as u64) as i64),
            };
            let steps: Vec<Step<'_>> = (0..rng.below(8) + 1)
                .map(|_| {
                    let id = &pool[rng.below(pool.len() as u64) as usize];
                    random_step(&mut rng, id, now)
                })
                .collect();
            append(&db, trajectory, &steps);
            let mtime = if trajectory.is_some_and(|t| t < now - 31 * DAY) && rng.below(2) == 0 {
                now - 40 * DAY
            } else {
                now - rng.below(30 * DAY as u64) as i64
            };
            touched(&db, mtime);
            dbs.push((db, trajectory));
        }
        let mut whole = lab.whole(None, extra.clone());
        let mut paged = lab.scan(None, extra.clone());
        assert_eq!(comparable(&paged), comparable(&whole), "seed {seed} cold");
        for round in 0..4 {
            for _ in 0..rng.below(3) + 1 {
                let pick = rng.below(dbs.len() as u64) as usize;
                let (db, trajectory) = &dbs[pick];
                let fresh_trajectory = if rng.below(2) == 0 {
                    Some(now - rng.below(5 * DAY as u64) as i64)
                } else {
                    *trajectory
                };
                let id = &pool[rng.below(pool.len() as u64) as usize];
                let step = random_step(&mut rng, id, now);
                append(db, fresh_trajectory, &[step]);
                touched(db, now - rng.below(DAY as u64) as i64 + round);
                dbs[pick].1 = fresh_trajectory;
            }
            if rng.below(3) == 0 {
                let db = lab.conversations().join(format!("new-{round}.db"));
                let id = &pool[rng.below(pool.len() as u64) as usize];
                append(&db, Some(now - HOUR), &[random_step(&mut rng, id, now)]);
                dbs.push((db, Some(now - HOUR)));
            }
            let next_whole = lab.whole(Some(&whole), extra.clone());
            let next_paged = lab.scan(Some(&paged), extra.clone());
            assert_eq!(
                comparable(&next_paged),
                comparable(&next_whole),
                "seed {seed} round {round}"
            );
            whole = next_whole;
            paged = next_paged;
        }
    }
}

#[test]
fn an_in_db_step_deleted_during_a_limited_walk_keeps_its_usage() {
    let now = now_ms();
    let at = (now / HOUR - 3) * HOUR + 60_000;
    let extra = json!({"minDateMs": at - DAY, "messages": false});
    for limited in [true, false] {
        let lab = Lab::new();
        let db = lab.conversations().join("a-conv.db");
        append(&db, Some(at), &[one("step-1", at, 100), one("step-2", at + HOUR, 200)]);
        touched(&db, at + HOUR);
        let s1 = lab.scan(None, extra.clone());
        let mut total = input(&s1);
        assert_eq!(total, 300, "limited={limited}: initial scan");

        fs::remove_file(&db).unwrap();
        append(&db, Some(at + HOUR), &[one("step-2", at + HOUR, 200)]);
        touched(&db, at + 2 * HOUR);
        let mut deep = lab.conversations().join("z-deep");
        if limited {
            for i in 0..34 {
                deep = deep.join(format!("d{i}"));
            }
            fs::create_dir_all(&deep).unwrap();
        }
        let s2 = lab.scan(Some(&s1), extra.clone());
        if !s2["rows"].as_array().unwrap().is_empty() {
            total = input(&s2);
        }
        if limited {
            assert_eq!(s2["truncated"], true, "limited walk must cut: {s2}");
            assert_eq!(
                read(&s2)["partial"],
                true,
                "limited walk with kept reread must stay partial: {s2}"
            );
            assert_eq!(total, 300, "deleted step stays counted during limited scan: {s2}");
            fs::remove_dir_all(lab.conversations().join("z-deep")).unwrap();
        } else {
            assert_eq!(read(&s2)["partial"], Value::Null, "uncut neighbor: {s2}");
            assert_eq!(total, 300, "uncut neighbor keeps deleted step: {s2}");
        }

        let s3 = lab.scan(Some(&s2), extra.clone());
        if !s3["rows"].as_array().unwrap().is_empty() {
            total = input(&s3);
        }
        assert_eq!(
            read(&s3)["partial"],
            Value::Null,
            "limited={limited}: follow-up uncut scan must settle clean: {s3}"
        );
        assert_eq!(
            total, 300,
            "limited={limited}: deleted step must survive after limited walk"
        );

        let s4 = lab.scan(Some(&s3), extra.clone());
        assert_eq!(read(&s4)["partial"], Value::Null);
        assert!(s4["rows"].as_array().unwrap().is_empty());
        assert_eq!(total, 300);
    }
}
