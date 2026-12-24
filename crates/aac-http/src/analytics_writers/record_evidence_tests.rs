#![cfg(test)]
use super::*;

const HOUR: i64 = 3_600_000;

#[derive(Clone, Copy, PartialEq)]
enum Agent {
    Indexed,
    WithoutIndex,
}

struct Lab {
    _home: tempfile::TempDir,
    root: PathBuf,
    store: Arc<aac_store::engine::Engine>,
    now: i64,
    old_at: i64,
    window: std::cell::Cell<Option<i64>>,
    messages: std::cell::Cell<bool>,
    central_declares_cursor_tombstones: std::cell::Cell<bool>,
}

impl Lab {
    fn new() -> Lab {
        let home = tempfile::tempdir().expect("home");
        let root = home.path().to_path_buf();
        let store = Arc::new(
            aac_store::ops::open_engine(root.join("store").to_str().expect("utf8"), None, None)
                .expect("store"),
        );
        let now = aac_store::engine::now_ms() as i64;
        let old_at = (now.div_euclid(HOUR) - 4) * HOUR;
        Lab {
            _home: home,
            root,
            store,
            now,
            old_at,
            window: std::cell::Cell::new(None),
            messages: std::cell::Cell::new(true),
            central_declares_cursor_tombstones: std::cell::Cell::new(true),
        }
    }

    fn cutoff(&self) -> i64 {
        self.window.get().unwrap_or(self.now - 31 * DAY)
    }

    fn pass(&self, kind: &str, when: i64, agent: Agent, cap: Option<usize>) -> (String, bool) {
        let (state, truncated, _) = self.pass_answer(kind, when, agent, cap);
        (state, truncated)
    }

    fn pass_answer(
        &self,
        kind: &str,
        when: i64,
        agent: Agent,
        cap: Option<usize>,
    ) -> (String, bool, Value) {
        let (state, _, _, truncated, last) = self.pass_report(kind, when, agent, cap);
        (state, truncated, last)
    }

    fn pass_report(
        &self,
        kind: &str,
        when: i64,
        agent: Agent,
        cap: Option<usize>,
    ) -> (String, bool, usize, bool, Value) {
        let kinds = [kind.to_owned()];
        let cutoff = self.cutoff();
        let mut checkpoint =
            scan_state::Checkpoint::load(&self.store, "ubuntu").expect("checkpoint");
        let args = scan_request(&kinds, cutoff, json!({}), false, None, self.messages.get());
        let requests = checkpoint
            .requests(&self.store, "ubuntu", args, &kinds, &HashMap::new(), when)
            .expect("requests");
        let env = aac_usage::discover::Env::default();
        let mut calls = Vec::new();
        let mut truncated = false;
        let mut last = Value::Null;
        for batch in &requests.batches {
            let req = checkpoint
                .args(&self.store, "ubuntu", &requests, batch)
                .expect("args")
                .expect("a request");
            let mut wire: Value = serde_json::from_str(req.text.get()).expect("request json");
            if !self.central_declares_cursor_tombstones.get() {
                wire["fingerprints"]["_store"]
                    .as_object_mut()
                    .expect("store settings")
                    .remove("cursorTombstones")
                    .expect("the central declares cursor tombstones");
            }
            let request =
                aac_usage::protocol::parse_request(wire.to_string().as_bytes()).expect("request");
            let bytes = match (agent, cap) {
                (Agent::Indexed, Some(cap)) => aac_usage::protocol::scan_persistent_bounded_bytes(
                    request, &self.root, &env, cap,
                ),
                (Agent::Indexed, None) => {
                    aac_usage::protocol::scan_persistent_owned_bytes(request, &self.root, &env)
                }
                (Agent::WithoutIndex, _) => {
                    aac_usage::protocol::scan_owned_bytes(request, &self.root, &env)
                }
            };
            let answer: Value = serde_json::from_slice(&bytes).expect("answer");
            truncated |= answer["truncated"] == true
                || answer["messagesCut"] == true
                || answer["kinds"][kind]["partial"] == true;
            last = answer;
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
            (when, cutoff),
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
            now: when,
            local_complete: &none,
            scanner_owned: &owned,
        };
        let mut shaped = Shaped::default();
        shaped.keep_scanned(&frame, &Ingestor::default(), &states, 0, applied);
        let (typed, _) = shaped.finish().expect("shaped");
        let state = typed[0].state.clone();
        let complete = typed[0].complete;
        let cells = typed[0].cells.len();
        assert!(
            ingest_live_reports(&self.store, typed)
                .expect("ingest")
                .refused
                .is_empty()
        );
        (state, complete, cells, truncated, last)
    }

    fn source_view(&self, kind: &str) -> (Value, Value, Value, u64) {
        let query = json!({"fromMs": self.cutoff(), "toMs": self.now + HOUR}).to_string();
        let answer = aac_store::ops::call(&self.store, "activitySources", &query).expect("sources");
        let source = answer["sources"]
            .as_array()
            .expect("sources")
            .iter()
            .find(|source| source["tool"] == kind)
            .cloned()
            .unwrap_or(Value::Null);
        (
            source["complete"].clone(),
            source["state"].clone(),
            source["cause"].clone(),
            self.input_total(),
        )
    }

    fn held_prints(&self, kind: &str) -> usize {
        scan_state::Cache::load(&self.store, "ubuntu")
            .expect("cache")
            .fingerprints
            .get(kind)
            .map_or(0, |prints| prints.len())
    }

    fn cold_answer_bytes(&self, kind: &str) -> usize {
        let request = json!({"kinds":[kind],"minDateMs":self.cutoff(),"deadlineMs":80_000,
            "presence":false,"messages":true,"fingerprints":{}});
        let request =
            aac_usage::protocol::parse_request(request.to_string().as_bytes()).expect("request");
        aac_usage::protocol::scan_owned_bytes(
            request,
            &self.root,
            &aac_usage::discover::Env::default(),
        )
        .len()
    }

    fn input_between(&self, from: i64, to: i64) -> u64 {
        let query = json!({"fromMs":from,"toMs":to}).to_string();
        let answer = aac_store::ops::call(&self.store, "activityRange", &query).expect("range");
        answer["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|row| row[5].as_u64().expect("input"))
            .sum()
    }

    fn input_at(&self, at: i64) -> u64 {
        self.input_between(at, at + HOUR - 1)
    }

    fn input_total(&self) -> u64 {
        self.input_between(self.cutoff(), self.now + HOUR)
    }

    fn kept_entries(&self, kind: &str) -> usize {
        std::fs::read_dir(
            self.root
                .join(".ccs/analytics-records-v1")
                .join(aac_usage::kind_folder(kind)),
        )
        .map(|names| {
            names
                .flatten()
                .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "kep"))
                .count()
        })
        .unwrap_or(0)
    }
}

struct Devin<'a> {
    lab: &'a Lab,
    conn: rusqlite::Connection,
}

impl<'a> Devin<'a> {
    fn new(lab: &'a Lab) -> Devin<'a> {
        let db = lab.root.join(".local/share/devin/cli/sessions.db");
        std::fs::create_dir_all(db.parent().expect("parent")).expect("devin dir");
        let conn = rusqlite::Connection::open(db).expect("devin db");
        conn.execute_batch(
            "CREATE TABLE sessions(id TEXT PRIMARY KEY, working_directory TEXT, model TEXT);
            CREATE TABLE message_nodes(session_id TEXT, chat_message TEXT, created_at INTEGER);
            INSERT INTO sessions VALUES ('s','/workspace','swe-test');",
        )
        .expect("schema");
        Devin { lab, conn }
    }

    fn insert(&self, id: &str, at: i64, metrics: Value, dims: Value) {
        let payload = json!({"message_id":id,"role":"assistant","metadata":{
            "generation_model":"swe-test","created_at":aac_num::ecma::to_iso_string(at).expect("iso"),
            "finish_reason":null,"metrics":metrics,"response_dimensions":dims}});
        self.conn
            .execute(
                "INSERT INTO message_nodes VALUES ('s', ?, ?)",
                rusqlite::params![payload.to_string(), at / 1000],
            )
            .expect("insert");
    }

    fn measured(&self, id: &str, at: i64, input: u64) {
        self.insert(
            id,
            at,
            json!({"input_tokens":input,"output_tokens":23,"cache_read_tokens":0,"cache_creation_tokens":0}),
            Value::Null,
        );
    }

    fn interrupted(&self, at: i64) {
        self.insert(
            "interrupted",
            at,
            json!({"input_tokens":null,"output_tokens":0,"total_time_ms":981}),
            json!([{"uid":"output_tokens","kind":{"CumulativeMetric":{"value":120}}}]),
        );
    }

    fn delete_at(&self, at: i64) {
        self.conn
            .execute(
                "DELETE FROM message_nodes WHERE created_at = ?",
                [at / 1000],
            )
            .expect("delete");
    }

    fn pass(&self, when: i64, agent: Agent) -> String {
        self.lab.pass("devin", when, agent, None).0
    }
}

fn reviewer_case(keep_in_source: bool, agent: Agent) -> (String, u64) {
    let lab = Lab::new();
    let devin = Devin::new(&lab);
    devin.measured("old", lab.old_at, 125);
    assert_eq!(devin.pass(lab.now, agent), "ok");
    assert_eq!(lab.input_at(lab.old_at), 125);
    if !keep_in_source {
        devin.delete_at(lab.old_at);
    }
    devin.interrupted(lab.old_at + 2 * HOUR);
    let second = devin.pass(lab.now + 30_000, agent);
    (second, lab.input_at(lab.old_at))
}

#[test]
fn a_devin_reply_deleted_inside_the_database_keeps_its_stored_hour() {
    assert_eq!(reviewer_case(false, Agent::Indexed), ("ok".into(), 125));
}

#[test]
fn a_devin_reply_left_in_the_database_keeps_its_stored_hour() {
    assert_eq!(reviewer_case(true, Agent::Indexed), ("ok".into(), 125));
}

#[test]
fn a_scan_without_the_record_index_reads_the_database_as_it_is_now() {
    assert_eq!(reviewer_case(false, Agent::WithoutIndex), ("ok".into(), 0));
    assert_eq!(reviewer_case(true, Agent::WithoutIndex), ("ok".into(), 125));
}

#[test]
fn a_kept_devin_hour_survives_later_writes_and_a_returning_reply_counts_once() {
    let lab = Lab::new();
    let devin = Devin::new(&lab);
    devin.measured("old", lab.old_at, 125);
    devin.measured("keeper", lab.old_at + HOUR, 50);
    assert_eq!(devin.pass(lab.now, Agent::Indexed), "ok");
    devin.delete_at(lab.old_at);
    devin.measured("new", lab.old_at + 2 * HOUR, 70);
    assert_eq!(devin.pass(lab.now + 30_000, Agent::Indexed), "ok");
    assert_eq!(lab.input_at(lab.old_at), 125);
    assert_eq!(lab.kept_entries("devin"), 1);
    devin.measured("later", lab.old_at + 3 * HOUR, 5);
    assert_eq!(devin.pass(lab.now + 60_000, Agent::Indexed), "ok");
    assert_eq!(lab.input_at(lab.old_at), 125);
    devin.measured("old", lab.old_at, 125);
    assert_eq!(devin.pass(lab.now + 90_000, Agent::Indexed), "ok");
    assert_eq!(
        lab.input_at(lab.old_at),
        125,
        "the returning reply replaces the kept one"
    );
    assert_eq!(lab.input_at(lab.old_at + HOUR), 50);
    assert_eq!(lab.input_total(), 250);
    assert_eq!(lab.kept_entries("devin"), 0);
}

fn cursor_store(lab: &Lab, project: &str) -> PathBuf {
    let db = lab.root.join(format!(
        ".cursor/projects/{project}/sdk-agent-store/store/index.db"
    ));
    std::fs::create_dir_all(db.parent().expect("parent")).expect("cursor dir");
    rusqlite::Connection::open(&db)
        .expect("cursor db")
        .execute_batch(
            "CREATE TABLE runs (run_id TEXT, agent_id TEXT, model TEXT, started_at TEXT,
              finished_at TEXT, usage_json TEXT);",
        )
        .expect("schema");
    db
}

fn cursor_runs(db: &Path, runs: &[(String, i64, u64)]) {
    let mut conn = rusqlite::Connection::open(db).expect("cursor db");
    let tx = conn.transaction().expect("tx");
    for (id, at, input) in runs {
        let usage = json!({"inputTokens": input, "outputTokens": 20, "cacheReadTokens": 0,
            "cacheWriteTokens": 0, "totalTokens": input + 20});
        let when = aac_num::ecma::to_iso_string(*at).expect("iso");
        tx.execute(
            "INSERT INTO runs VALUES (?1, 'agent-one', 'fixture-model', ?2, ?2, ?3)",
            rusqlite::params![id, when, usage.to_string()],
        )
        .expect("run");
    }
    tx.commit().expect("commit");
}

fn cursor_delete(db: &Path, id: &str) {
    rusqlite::Connection::open(db)
        .expect("cursor db")
        .execute("DELETE FROM runs WHERE run_id = ?1", [id])
        .expect("delete");
}

#[test]
fn a_cursor_run_deleted_inside_a_store_keeps_its_stored_hour() {
    let lab = Lab::new();
    let a = cursor_store(&lab, "a-project");
    let b = cursor_store(&lab, "b-project");
    cursor_runs(
        &a,
        &[
            ("run-deleted".into(), lab.old_at, 100),
            ("run-a".into(), lab.old_at + HOUR, 30),
        ],
    );
    cursor_runs(&b, &[("run-b".into(), lab.old_at + 2 * HOUR, 7)]);
    assert_eq!(lab.pass("cursor", lab.now, Agent::Indexed, None).0, "ok");
    assert_eq!(lab.input_total(), 137);
    cursor_delete(&a, "run-deleted");
    assert_eq!(
        lab.pass("cursor", lab.now + 30_000, Agent::Indexed, None).0,
        "ok"
    );
    assert_eq!(lab.input_at(lab.old_at), 100);
    assert_eq!(lab.input_total(), 137);
    assert_eq!(lab.kept_entries("cursor"), 1);
}

#[test]
fn a_cursor_run_moved_into_a_new_store_across_cut_pages_is_counted_once() {
    let lab = Lab::new();
    let a = cursor_store(&lab, "a-project");
    let b = cursor_store(&lab, "b-project");
    cursor_runs(
        &a,
        &[
            ("run-moved".into(), lab.old_at, 100),
            ("run-a".into(), lab.old_at + HOUR, 30),
        ],
    );
    cursor_runs(&b, &[("run-b".into(), lab.old_at + 3 * HOUR, 7)]);
    let mut when = lab.now;
    assert_eq!(lab.pass("cursor", when, Agent::Indexed, None).0, "ok");
    assert_eq!(lab.input_total(), 137);
    cursor_delete(&a, "run-moved");
    let c = cursor_store(&lab, "c-project");
    let mut runs: Vec<(String, i64, u64)> = (0..400)
        .map(|n| (format!("filler-{n}"), lab.old_at + 2 * HOUR + n * 1000, 1))
        .collect();
    runs.push(("run-moved".into(), lab.old_at, 100));
    cursor_runs(&c, &runs);
    let full = 537;
    let cap = lab.cold_answer_bytes("cursor") / 4;
    let mut totals = Vec::new();
    let mut paged = false;
    for _ in 0..12 {
        when += 30_000;
        let (_, truncated) = lab.pass("cursor", when, Agent::Indexed, Some(cap));
        paged |= truncated;
        totals.push(lab.input_total());
    }
    assert!(paged, "the pages deferred part of the answer: {totals:?}");
    assert!(
        totals.iter().all(|total| *total <= full),
        "never counted twice: {totals:?}"
    );
    assert_eq!(
        *totals.last().expect("totals"),
        full,
        "it arrives once: {totals:?}"
    );
    assert_eq!(lab.input_at(lab.old_at), 100);
    assert_eq!(lab.kept_entries("cursor"), 0);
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
                        .is_some_and(|head| head.starts_with(aac_usage::TOMBSTONE_HEAD))
                })
                .count()
        })
        .unwrap_or(0)
}

fn two_stores(lab: &Lab) -> (PathBuf, PathBuf) {
    let a = cursor_store(lab, "a-project");
    let b = cursor_store(lab, "b-project");
    cursor_runs(
        &a,
        &[
            ("run-a-old".into(), lab.old_at, 100),
            ("run-a".into(), lab.old_at + HOUR, 30),
        ],
    );
    cursor_runs(&b, &[("run-b".into(), lab.old_at + 2 * HOUR, 7)]);
    (a, b)
}

fn remove_store(db: &Path) {
    std::fs::remove_dir_all(
        db.ancestors()
            .nth(3)
            .expect("the project folder of the store"),
    )
    .expect("delete the project");
}

#[test]
fn a_central_that_stops_declaring_cursor_tombstones_gets_the_base_deletion_and_counts_new_usage() {
    let lab = Lab::new();
    lab.messages.set(false);
    let (a, b) = two_stores(&lab);
    let mut when = lab.now;
    assert_eq!(lab.pass("cursor", when, Agent::Indexed, None).0, "ok");
    remove_store(&b);
    when += 30_000;
    let (_, _, gone) = lab.pass_answer("cursor", when, Agent::Indexed, None);
    assert_eq!(graves(&gone, "cursor"), 1, "{gone}");
    assert_eq!(lab.input_total(), 137);
    lab.central_declares_cursor_tombstones.set(false);
    when += 30_000;
    let (state, _, released) = lab.pass_answer("cursor", when, Agent::Indexed, None);
    assert_eq!(state, "ok");
    assert_eq!(
        released["kinds"]["cursor"]["cursorSnapshot"], "whole",
        "{released}"
    );
    assert_eq!(graves(&released, "cursor"), 0, "{released}");
    assert_eq!(
        lab.input_total(),
        130,
        "the deleted store leaves as on the base"
    );
    quiet_until_delta(&lab, &mut when);
    cursor_runs(&a, &[("run-a-new".into(), lab.old_at + 3 * HOUR, 1000)]);
    when += 30_000;
    let (state, _, found) = lab.pass_answer("cursor", when, Agent::Indexed, None);
    assert_eq!(state, "ok");
    assert_eq!(
        found["kinds"]["cursor"]["cursorSnapshot"], "delta",
        "{found}"
    );
    assert_eq!(lab.input_total(), 1130);
}

#[test]
fn a_deleted_cursor_store_keeps_its_usage_and_a_restored_one_counts_once() {
    let lab = Lab::new();
    let (_, b) = two_stores(&lab);
    assert_eq!(lab.pass("cursor", lab.now, Agent::Indexed, None).0, "ok");
    assert_eq!(lab.input_total(), 137);
    remove_store(&b);
    let (state, _, gone) = lab.pass_answer("cursor", lab.now + 30_000, Agent::Indexed, None);
    assert_eq!(state, "ok");
    assert_eq!(graves(&gone, "cursor"), 1, "{gone}");
    assert_eq!(lab.input_total(), 137, "the deleted store keeps its usage");
    assert_eq!(lab.input_at(lab.old_at + 2 * HOUR), 7);
    let (state, _, again) = lab.pass_answer("cursor", lab.now + 60_000, Agent::Indexed, None);
    assert_eq!(state, "ok");
    assert_eq!(graves(&again, "cursor"), 1, "{again}");
    assert_eq!(lab.input_total(), 137);
    let b = cursor_store(&lab, "b-project");
    cursor_runs(&b, &[("run-b".into(), lab.old_at + 2 * HOUR, 7)]);
    let (state, _, back) = lab.pass_answer("cursor", lab.now + 90_000, Agent::Indexed, None);
    assert_eq!(state, "ok");
    assert_eq!(graves(&back, "cursor"), 0, "{back}");
    assert_eq!(lab.input_total(), 137, "the restored store counts once");
    assert_eq!(lab.kept_entries("cursor"), 0);
}

#[test]
fn a_deleted_cursor_store_lets_quiet_scans_return_to_deltas_and_leaves_with_the_window() {
    let lab = Lab::new();
    lab.messages.set(false);
    let (a, b) = two_stores(&lab);
    let mut when = lab.now;
    assert_eq!(lab.pass("cursor", when, Agent::Indexed, None).0, "ok");
    remove_store(&b);
    when += 30_000;
    let (_, _, gone) = lab.pass_answer("cursor", when, Agent::Indexed, None);
    assert_eq!(gone["kinds"]["cursor"]["cursorSnapshot"], "whole", "{gone}");
    assert_eq!(graves(&gone, "cursor"), 1, "{gone}");
    let mut snapshots = Vec::new();
    for _ in 0..2 {
        when += 30_000;
        let (state, _, quiet) = lab.pass_answer("cursor", when, Agent::Indexed, None);
        assert_eq!(state, "ok");
        snapshots.push(quiet["kinds"]["cursor"]["cursorSnapshot"].clone());
    }
    assert_eq!(snapshots.last(), Some(&json!("delta")), "{snapshots:?}");
    assert_eq!(lab.input_total(), 137);
    cursor_runs(&a, &[("run-a-new".into(), lab.old_at + 3 * HOUR, 1000)]);
    when += 30_000;
    let (state, _, delta) = lab.pass_answer("cursor", when, Agent::Indexed, None);
    assert_eq!(state, "ok");
    assert_eq!(
        delta["kinds"]["cursor"]["cursorSnapshot"], "delta",
        "{delta}"
    );
    assert_eq!(
        lab.input_total(),
        1137,
        "a delta beside a tombstone is applied"
    );
    assert_eq!(lab.input_at(lab.old_at + 2 * HOUR), 7);
    lab.window.set(Some(lab.old_at + 3 * HOUR));
    when += 30_000;
    let (state, _, aged) = lab.pass_answer("cursor", when, Agent::Indexed, None);
    assert_eq!(state, "ok");
    assert_eq!(graves(&aged, "cursor"), 0, "{aged}");
    assert_eq!(lab.kept_entries("cursor"), 0);
    assert_eq!(lab.input_total(), 1000);
}

#[test]
fn a_deleted_devin_database_keeps_its_usage_and_a_restored_one_counts_once() {
    let lab = Lab::new();
    let devin = Devin::new(&lab);
    devin.measured("old", lab.old_at, 125);
    devin.measured("keeper", lab.old_at + HOUR, 50);
    assert_eq!(devin.pass(lab.now, Agent::Indexed), "ok");
    assert_eq!(lab.input_total(), 175);
    let Devin { conn, .. } = devin;
    drop(conn);
    let folder = lab.root.join(".local/share/devin/cli");
    std::fs::remove_dir_all(&folder).expect("delete the database");
    let (state, _, gone) = lab.pass_answer("devin", lab.now + 30_000, Agent::Indexed, None);
    assert_eq!(state, "ok", "the database is gone, its history stays");
    assert_eq!(graves(&gone, "devin"), 1, "{gone}");
    assert_eq!(
        lab.input_total(),
        175,
        "the deleted database keeps its usage"
    );
    assert_eq!(lab.input_at(lab.old_at), 125);
    let (_, _, again) = lab.pass_answer("devin", lab.now + 60_000, Agent::Indexed, None);
    assert_eq!(graves(&again, "devin"), 1, "{again}");
    assert_eq!(lab.input_total(), 175);
    let devin = Devin::new(&lab);
    devin.measured("old", lab.old_at, 125);
    devin.measured("keeper", lab.old_at + HOUR, 50);
    let (state, _, back) = lab.pass_answer("devin", lab.now + 90_000, Agent::Indexed, None);
    assert_eq!(state, "ok");
    assert_eq!(graves(&back, "devin"), 0, "{back}");
    assert_eq!(lab.input_total(), 175, "the restored database counts once");
    assert_eq!(lab.kept_entries("devin"), 0);
}

#[test]
fn deleting_the_last_cursor_store_keeps_its_usage() {
    let lab = Lab::new();
    let a = cursor_store(&lab, "a-project");
    cursor_runs(&a, &[("run-a".into(), lab.old_at, 30)]);
    assert_eq!(lab.pass("cursor", lab.now, Agent::Indexed, None).0, "ok");
    remove_store(&a);
    let (state, complete, cells, _, gone) =
        lab.pass_report("cursor", lab.now + 30_000, Agent::Indexed, None);
    assert_eq!(state, "ok", "no store is left, its history stays");
    assert!(complete, "last deleted cursor store stays complete");
    assert!(cells > 0, "last deleted cursor store publishes kept cells");
    assert_eq!(graves(&gone, "cursor"), 1, "{gone}");
    assert_eq!(
        lab.source_view("cursor"),
        (json!(true), json!("ok"), Value::Null, 30)
    );
    assert_eq!(lab.input_total(), 30);
}

#[test]
fn deleting_the_devin_database_publishes_its_kept_cells_whether_the_parent_stays_or_goes() {
    for remove_parent in [false, true] {
        let lab = Lab::new();
        let devin = Devin::new(&lab);
        devin.measured("old", lab.old_at, 125);
        assert_eq!(devin.pass(lab.now, Agent::Indexed), "ok");
        let Devin { conn, .. } = devin;
        drop(conn);
        if remove_parent {
            std::fs::remove_dir_all(lab.root.join(".local/share/devin/cli")).expect("remove dir");
        } else {
            std::fs::remove_file(lab.root.join(".local/share/devin/cli/sessions.db"))
                .expect("remove db");
        }
        let (state, complete, cells, _, gone) =
            lab.pass_report("devin", lab.now + 30_000, Agent::Indexed, None);
        assert_eq!(
            graves(&gone, "devin"),
            1,
            "remove_parent={remove_parent}: {gone}"
        );
        assert_eq!(
            (state.as_str(), complete, cells > 0),
            ("ok", true, true),
            "remove_parent={remove_parent}: report must stay ok/complete and publish kept cells"
        );
        lab.pass("devin", lab.now + 60_000, Agent::Indexed, None);
        assert_eq!(
            lab.source_view("devin"),
            (json!(true), json!("ok"), Value::Null, 125),
            "remove_parent={remove_parent}"
        );
    }
}

#[test]
fn an_aged_out_devin_tombstone_leaves_scan_state_and_reports_not_installed() {
    let lab = Lab::new();
    let devin = Devin::new(&lab);
    devin.measured("old", lab.old_at, 125);
    assert_eq!(devin.pass(lab.now, Agent::Indexed), "ok");
    let Devin { conn, .. } = devin;
    drop(conn);
    std::fs::remove_file(lab.root.join(".local/share/devin/cli/sessions.db")).expect("remove db");
    let (_, _, gone) = lab.pass_answer("devin", lab.now + 30_000, Agent::Indexed, None);
    assert_eq!(graves(&gone, "devin"), 1, "{gone}");
    lab.window.set(Some(lab.old_at + HOUR));
    let (_, _, aged) = lab.pass_answer("devin", lab.now + 60_000, Agent::Indexed, None);
    assert_eq!(graves(&aged, "devin"), 0, "{aged}");
    assert_eq!(
        lab.held_prints("devin"),
        0,
        "aged-out Devin tombstone print must leave scan_state"
    );
    assert_eq!(
        lab.source_view("devin"),
        (json!(false), json!("not_installed"), Value::Null, 0)
    );
}

fn quiet_until_delta(lab: &Lab, when: &mut i64) {
    let mut snapshots = Vec::new();
    for _ in 0..3 {
        *when += 30_000;
        let (state, _, quiet) = lab.pass_answer("cursor", *when, Agent::Indexed, None);
        assert_eq!(state, "ok");
        snapshots.push(quiet["kinds"]["cursor"]["cursorSnapshot"].clone());
        if snapshots.last() == Some(&json!("delta")) {
            return;
        }
    }
    panic!("quiet scans never reached a delta: {snapshots:?}");
}

fn run_deleted_after_delta_scans(born_in_delta: bool) -> (u64, usize) {
    let lab = Lab::new();
    lab.messages.set(false);
    let (a, _) = two_stores(&lab);
    let mut when = lab.now;
    if !born_in_delta {
        cursor_runs(&a, &[("run-gone".into(), lab.old_at + 3 * HOUR, 100)]);
    }
    assert_eq!(lab.pass("cursor", when, Agent::Indexed, None).0, "ok");
    quiet_until_delta(&lab, &mut when);
    if born_in_delta {
        cursor_runs(&a, &[("run-gone".into(), lab.old_at + 3 * HOUR, 100)]);
        when += 30_000;
        let (state, _, born) = lab.pass_answer("cursor", when, Agent::Indexed, None);
        assert_eq!(state, "ok");
        assert_eq!(born["kinds"]["cursor"]["cursorSnapshot"], "delta", "{born}");
    }
    assert_eq!(lab.input_total(), 237);
    cursor_delete(&a, "run-gone");
    let c = cursor_store(&lab, "c-project");
    cursor_runs(&c, &[("run-c".into(), lab.old_at + 4 * HOUR, 1)]);
    when += 30_000;
    let (state, _, whole) = lab.pass_answer("cursor", when, Agent::Indexed, None);
    assert_eq!(state, "ok");
    assert_eq!(
        whole["kinds"]["cursor"]["cursorSnapshot"], "whole",
        "{whole}"
    );
    (lab.input_total(), lab.kept_entries("cursor"))
}

#[test]
fn a_cursor_run_born_in_a_delta_scan_and_deleted_keeps_its_usage_at_the_next_whole() {
    assert_eq!(run_deleted_after_delta_scans(true), (238, 1));
}

#[test]
fn a_cursor_run_born_before_delta_scans_and_deleted_keeps_its_usage_at_the_next_whole() {
    assert_eq!(run_deleted_after_delta_scans(false), (238, 1));
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum CursorTrouble {
    UnreadableRun,
    UnreadLog,
}

impl CursorTrouble {
    fn beside(db: &Path, suffix: &str) -> PathBuf {
        PathBuf::from(format!("{}{suffix}", db.display()))
    }

    fn cause(self, db: &Path, at: i64) {
        let conn = rusqlite::Connection::open(db).expect("cursor db");
        match self {
            Self::UnreadableRun => {
                let when = aac_num::ecma::to_iso_string(at).expect("iso");
                conn.execute(
                    "INSERT INTO runs VALUES ('run-bad', 'agent-one', 'fixture-model', ?1, ?1, '{\"outputTokens\":20}')",
                    [when],
                )
                .expect("unreadable run");
            }
            Self::UnreadLog => {
                conn.execute_batch(
                    "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; CREATE TABLE late (v INTEGER);",
                )
                .expect("write-ahead log");
                std::fs::copy(db, Self::beside(db, ".held")).expect("hold the store");
                std::fs::copy(Self::beside(db, "-wal"), Self::beside(db, ".held-wal"))
                    .expect("hold the log");
                drop(conn);
                std::fs::copy(Self::beside(db, ".held"), db).expect("store back");
                std::fs::copy(Self::beside(db, ".held-wal"), Self::beside(db, "-wal"))
                    .expect("log back");
                let _ = std::fs::remove_file(Self::beside(db, "-shm"));
                std::fs::create_dir(Self::beside(db, "-shm")).expect("block the shared memory");
            }
        }
    }

    fn clear(self, db: &Path) {
        match self {
            Self::UnreadableRun => cursor_delete(db, "run-bad"),
            Self::UnreadLog => {
                std::fs::remove_dir(Self::beside(db, "-shm")).expect("free the shared memory");
            }
        }
    }

    fn visible_in(self, read: &Value) -> bool {
        match self {
            Self::UnreadableRun => read["unreadableRecords"] == 1,
            Self::UnreadLog => read["walUnread"] == true,
        }
    }
}

struct MovedRun {
    lab: Lab,
    when: i64,
    gone: PathBuf,
    now_in: PathBuf,
    other: PathBuf,
}

impl MovedRun {
    fn ready(kept_elsewhere: bool) -> (Self, u64) {
        Self::ready_in(Lab::new(), kept_elsewhere)
    }

    fn ready_in(lab: Lab, kept_elsewhere: bool) -> (Self, u64) {
        let gone = cursor_store(&lab, "a-project");
        let now_in = cursor_store(&lab, "c-project");
        let other = cursor_store(&lab, "d-project");
        cursor_runs(
            &gone,
            &[
                ("run-moved".into(), lab.old_at, 100),
                ("run-a".into(), lab.old_at + HOUR, 30),
            ],
        );
        cursor_runs(&now_in, &[("run-c".into(), lab.old_at + 3 * HOUR, 1000)]);
        cursor_runs(&other, &[("run-d".into(), lab.old_at + HOUR, 5)]);
        if kept_elsewhere {
            cursor_runs(&other, &[("run-d-deleted".into(), lab.old_at, 50_000)]);
        }
        let total = if kept_elsewhere { 51_135 } else { 1_135 };
        let when = lab.now;
        let mut moved = Self {
            lab,
            when,
            gone,
            now_in,
            other,
        };
        assert_eq!(moved.pass().1, total);
        if kept_elsewhere {
            cursor_delete(&moved.other, "run-d-deleted");
        }
        (moved, total)
    }

    fn pass(&mut self) -> (Value, u64) {
        self.when += 30_000;
        let (_, _, answer) = self
            .lab
            .pass_answer("cursor", self.when, Agent::Indexed, None);
        (answer["kinds"]["cursor"].clone(), self.lab.input_total())
    }

    fn move_the_run(&mut self) {
        remove_store(&self.gone);
        cursor_runs(&self.now_in, &[("run-moved".into(), self.lab.old_at, 100)]);
    }
}

fn a_store_deleted_after_its_run_moved_keeps_every_total(
    trouble: CursorTrouble,
    kept_elsewhere: bool,
) {
    let (mut moved, total) = MovedRun::ready(kept_elsewhere);
    cursor_delete(&moved.gone, "run-moved");
    assert_eq!(moved.pass().1, total);
    moved.move_the_run();
    trouble.cause(&moved.now_in, moved.lab.old_at);
    for _ in 0..2 {
        let (read, stored) = moved.pass();
        assert_eq!(read["partial"], true, "{read}");
        assert!(trouble.visible_in(&read), "{trouble:?}: {read}");
        assert_eq!(stored, total, "{trouble:?}: {read}");
    }
    trouble.clear(&moved.now_in);
    for _ in 0..4 {
        assert_eq!(moved.pass().1, total, "{trouble:?}");
    }
    let (read, _) = moved.pass();
    assert!(read.get("partial").is_none(), "{read}");
}

#[test]
fn a_cursor_store_gone_after_its_run_moved_beside_an_unreadable_run_keeps_its_other_runs() {
    a_store_deleted_after_its_run_moved_keeps_every_total(CursorTrouble::UnreadableRun, false);
}

#[test]
fn a_cursor_store_gone_after_its_run_moved_beside_an_unreadable_run_keeps_what_other_stores_kept() {
    a_store_deleted_after_its_run_moved_keeps_every_total(CursorTrouble::UnreadableRun, true);
}

#[test]
fn a_cursor_store_gone_after_its_run_moved_beside_an_unread_log_keeps_its_other_runs() {
    a_store_deleted_after_its_run_moved_keeps_every_total(CursorTrouble::UnreadLog, false);
}

#[test]
fn a_cursor_store_gone_after_its_run_moved_beside_an_unread_log_keeps_what_other_stores_kept() {
    a_store_deleted_after_its_run_moved_keeps_every_total(CursorTrouble::UnreadLog, true);
}

#[test]
fn a_held_back_cursor_answer_leaves_a_deleted_stores_usage_alone() {
    let (mut moved, total) = MovedRun::ready(true);
    moved.lab.messages.set(false);
    remove_store(&moved.gone);
    assert_eq!(moved.pass().1, total);
    quiet_until_delta(&moved.lab, &mut moved.when);
    let held = moved.lab.held_prints("cursor");
    cursor_runs(
        &moved.now_in,
        &[
            ("run-moved".into(), moved.lab.old_at, 100),
            ("run-d-deleted".into(), moved.lab.old_at, 50_000),
        ],
    );
    let (read, stored) = moved.pass();
    assert_eq!(read["partial"], true, "{read}");
    assert_eq!(read["fingerprints"], json!({}), "{read}");
    for full_list in ["cursorSnapshot", "cursorComplete", "replacedFiles"] {
        assert!(read.get(full_list).is_none(), "{full_list}: {read}");
    }
    assert_eq!(stored, total, "{read}");
    assert_eq!(moved.lab.held_prints("cursor"), held);
    for _ in 0..3 {
        assert_eq!(moved.pass().1, total);
    }
    assert!(moved.pass().0.get("partial").is_none());
}

#[test]
fn a_held_back_cursor_answer_beside_an_unreadable_run_keeps_every_stores_kept_runs() {
    let trouble = CursorTrouble::UnreadableRun;
    let (mut moved, _) = MovedRun::ready(true);
    moved.lab.messages.set(false);
    let old_at = moved.lab.old_at;
    let fourth = cursor_store(&moved.lab, "e-project");
    cursor_runs(
        &fourth,
        &[
            ("run-e".into(), old_at, 1),
            ("run-e-deleted".into(), old_at, 7_000),
        ],
    );
    assert_eq!(moved.pass().1, 58_136);
    cursor_delete(&fourth, "run-e-deleted");
    assert_eq!(moved.pass().1, 58_136);
    quiet_until_delta(&moved.lab, &mut moved.when);
    cursor_runs(&moved.now_in, &[("run-d-deleted".into(), old_at, 50_000)]);
    trouble.cause(&moved.now_in, old_at);
    let (read, during) = moved.pass();
    assert_eq!(read["partial"], true, "{read}");
    assert_eq!(read["fingerprints"], json!({}), "{read}");
    assert!(trouble.visible_in(&read), "{read}");
    let held = moved.lab.held_prints("cursor");
    trouble.clear(&moved.now_in);
    let after: Vec<u64> = (0..3).map(|_| moved.pass().1).collect();
    assert_eq!((during, held, after), (58_136, 4, vec![58_136; 3]));
}

#[test]
fn a_whole_cursor_list_beside_an_unreadable_run_drops_a_deleted_store_without_tombstones() {
    let trouble = CursorTrouble::UnreadableRun;
    let lab = Lab::new();
    lab.central_declares_cursor_tombstones.set(false);
    let (mut moved, _) = MovedRun::ready_in(lab, false);
    remove_store(&moved.other);
    trouble.cause(&moved.now_in, moved.lab.old_at);
    let (read, _) = moved.pass();
    assert_eq!(read["partial"], true, "{read}");
    assert!(trouble.visible_in(&read), "{read}");
    assert_eq!(moved.lab.held_prints("cursor"), 2, "{read}");
    trouble.clear(&moved.now_in);
    assert_eq!(moved.pass().1, 1_130);
}

#[test]
fn a_whole_cursor_answer_still_replaces_every_earlier_store() {
    let (mut moved, total) = MovedRun::ready(true);
    cursor_delete(&moved.gone, "run-moved");
    assert_eq!(moved.pass().1, total);
    moved.move_the_run();
    let (read, stored) = moved.pass();
    assert_eq!(read["cursorSnapshot"], "whole", "{read}");
    assert_eq!(read["cursorComplete"], true, "{read}");
    assert!(read.get("partial").is_none(), "{read}");
    assert_eq!(stored, total);
    let (_, again) = moved.pass();
    assert_eq!(again, total, "the moved run counts once");
}

fn a_store_gone_after_an_older_one(trouble: Option<CursorTrouble>) {
    let (mut moved, total) = MovedRun::ready(false);
    remove_store(&moved.other);
    assert_eq!(moved.pass().1, total);
    cursor_delete(&moved.gone, "run-moved");
    assert_eq!(moved.pass().1, total);
    moved.move_the_run();
    if let Some(trouble) = trouble {
        trouble.cause(&moved.now_in, moved.lab.old_at);
    }
    let (read, stored) = moved.pass();
    assert_eq!(read["partial"] == true, trouble.is_some(), "{read}");
    assert_eq!(stored, total, "{read}");
    assert_eq!(moved.lab.held_prints("cursor"), 3, "{read}");
    if let Some(trouble) = trouble {
        trouble.clear(&moved.now_in);
    }
    for _ in 0..4 {
        assert_eq!(moved.pass().1, total);
    }
}

#[test]
fn a_cursor_store_gone_after_an_older_one_beside_an_unreadable_run_keeps_both() {
    a_store_gone_after_an_older_one(Some(CursorTrouble::UnreadableRun));
}

#[test]
fn a_cursor_store_gone_after_an_older_one_keeps_both() {
    a_store_gone_after_an_older_one(None);
}

fn a_store_deleted_beside(trouble: CursorTrouble) {
    let (mut moved, total) = MovedRun::ready(false);
    moved.move_the_run();
    trouble.cause(&moved.now_in, moved.lab.old_at);
    let during: Vec<u64> = (0..2).map(|_| moved.pass().1).collect();
    trouble.clear(&moved.now_in);
    let after: Vec<u64> = (0..3).map(|_| moved.pass().1).collect();
    assert_eq!(
        (during, after),
        (vec![total; 2], vec![total; 3]),
        "{trouble:?}"
    );
}

#[test]
fn a_store_deleted_beside_an_unreadable_run_keeps_its_other_runs() {
    a_store_deleted_beside(CursorTrouble::UnreadableRun);
}

#[test]
fn a_store_deleted_beside_an_unread_log_keeps_its_other_runs() {
    a_store_deleted_beside(CursorTrouble::UnreadLog);
}
