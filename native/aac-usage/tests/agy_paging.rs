use aac_usage::{discover::Env, protocol, util};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;
const PAGE: usize = 2_000;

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
            home: tempfile::tempdir().unwrap(),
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

    fn entry(&self, db: &Path) -> PathBuf {
        self.cache_dir()
            .join(format!("{}.agy", util::filekey("antigravity", db)))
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
    assert!(read(&rebuilt).get("partial").is_none(), "{}", read(&rebuilt));
    assert_eq!(central.apply(&rebuilt), 100 * PAGE as u64 + 500);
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

fn damaged_cache_freezes_then_rebuilds(damage: impl Fn(&Lab, &Path)) {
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
    let frozen = lab.scan(Some(&first), json!({}));
    assert_eq!(read(&frozen)["partial"], true, "{}", read(&frozen));
    assert_eq!(read(&frozen)["fingerprints"], json!({}), "{}", read(&frozen));
    assert_eq!(
        input(&frozen),
        0,
        "an unknown database must not be dropped from the print"
    );
    assert_eq!(central.apply(&frozen), 300);

    reveal(&lab, &hidden, &moved);
    let rebuilt = lab.scan(Some(&first), json!({}));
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
    damaged_cache_freezes_then_rebuilds(|lab, _| fs::remove_dir_all(lab.cache_dir()).unwrap());
}

#[test]
fn a_truncated_cache_entry_freezes_then_rebuilds() {
    damaged_cache_freezes_then_rebuilds(|lab, db| {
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
fn a_corrupt_cache_entry_freezes_then_rebuilds() {
    damaged_cache_freezes_then_rebuilds(|lab, db| {
        let entry = lab.entry(db);
        let mut data = fs::read(&entry).unwrap();
        let middle = data.len() / 2;
        data[middle] ^= 0x55;
        fs::write(&entry, data).unwrap();
    });
}

#[test]
fn a_foreign_cache_entry_freezes_then_rebuilds() {
    damaged_cache_freezes_then_rebuilds(|lab, db| {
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
