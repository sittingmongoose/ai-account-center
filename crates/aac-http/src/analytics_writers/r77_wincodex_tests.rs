#![cfg(test)]
use super::scan_state::Checkpoint;
use super::*;
use std::io::Write as _;

const HOST: &str = "windows";
const SETTLED_BEFORE: &str = "2026-11-28T18:00:00.000Z";
const QUIET_HOUR: &str = "2026-12-01T10:00:00.000Z";
const SETTLED_HOUR: &str = "2026-11-20T10:00:00.000Z";
const NEW_TURN_HOUR: &str = "2026-12-03T12:00:00.000Z";
const RECENT: usize = 240;
const SETTLED: usize = 40;
const SETTLE_ADVANCE_NS: i128 = 100_000_000;

fn at(text: &str) -> i64 {
    aac_store::contract::parse_iso(text).expect("fixture time") as i64
}

fn session_id(tag: u32, i: usize) -> String {
    format!("{tag:08x}-7777-4777-8777-{i:012}")
}

fn token_count(when: &str, input: u64, output: u64) -> Value {
    json!({"timestamp": when, "type": "event_msg", "payload": {"type": "token_count",
        "info": {"total_token_usage": {"input_tokens": input, "output_tokens": output}}}})
}

fn write_rollout(dir: &Path, day: &str, id: &str, when: &str) -> PathBuf {
    std::fs::create_dir_all(dir).expect("rollout dir");
    let path = dir.join(format!("rollout-{day}T10-00-00-{id}.jsonl"));
    let mut file = std::fs::File::create(&path).expect("create rollout");
    for line in [
        json!({"type": "session_meta", "payload": {"id": id, "originator": "codex_cli_rs", "cli_version": "1"}}),
        json!({"type": "turn_context", "payload": {"model": "gpt-6.1-sol"}}),
        token_count(when, 100, 10),
    ] {
        writeln!(file, "{line}").expect("rollout line");
    }
    path
}

fn change_stamp(path: &Path) -> i128 {
    let meta = std::fs::metadata(path).expect("rollout metadata");
    aac_usage::fsx::identity_and_change_stamp(path, &meta)
        .expect("rollout change stamp")
        .1
}

fn scan_frame(
    engine: &aac_store::engine::Engine,
    now: i64,
    overflowed: bool,
) -> (String, HashSet<String>) {
    let kinds = ["codex".to_owned()];
    let args = scan_request(&kinds, now - 31 * DAY, json!({}), false, None, true);
    let settled = HashMap::from([("codex".to_owned(), at(SETTLED_BEFORE) as u64)]);
    let mut checkpoint = Checkpoint::load(engine, HOST).expect("load checkpoint");
    let requests = checkpoint
        .requests(engine, HOST, args, &kinds, &settled, now)
        .expect("requests");
    let scan_args = checkpoint
        .args(engine, HOST, &requests, &kinds)
        .expect("args")
        .expect("request fits");
    let text = scan_args.text.get().to_owned();
    if !overflowed {
        return (text, scan_args.packed);
    }
    let mut frame: Value = serde_json::from_str(&text).expect("request json");
    let prints = frame["fingerprints"]["codex"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    assert!(!prints.is_empty(), "the inventory is saved");
    let packed = aac_usage::protocol::pack_settled(&prints).expect("pack");
    frame["fingerprints"]["_store"]["settledPacked"] = json!({"codex": packed});
    frame["fingerprints"]["codex"] = json!({});
    (frame.to_string(), HashSet::from(["codex".to_owned()]))
}

fn saved_prints(engine: &aac_store::engine::Engine) -> Map<String, Value> {
    let (text, _) = scan_frame(engine, at("2026-12-04T00:00:00.000Z"), false);
    let frame: Value = serde_json::from_str(&text).expect("request json");
    frame["fingerprints"]["codex"]
        .as_object()
        .cloned()
        .unwrap_or_default()
}

struct Lab {
    home: tempfile::TempDir,
    ccs: tempfile::TempDir,
    store: tempfile::TempDir,
    engine: Arc<aac_store::engine::Engine>,
    pricing: ResolverPricing,
    ingestor: Ingestor,
    absent: PathBuf,
    current: PathBuf,
    wall_clock_ns: i128,
}

struct Pass {
    answer: Value,
    complete: bool,
}

impl Lab {
    fn new() -> Self {
        let home = tempfile::tempdir().expect("home");
        let ccs = tempfile::tempdir().expect("ccs home");
        let store = tempfile::tempdir().expect("store");
        let recent = home.path().join(".codex/sessions/2026/12/01");
        let old = home.path().join(".codex/sessions/2026/11/20");
        let mut absent = PathBuf::new();
        let mut current = PathBuf::new();
        let old_mtime = std::time::UNIX_EPOCH + Duration::from_millis(at(SETTLED_HOUR) as u64);
        let recent_mtime = std::time::UNIX_EPOCH + Duration::from_millis(at(QUIET_HOUR) as u64);
        let mut newest_change_stamp = i128::MIN;
        for i in 0..RECENT {
            let path = write_rollout(
                &recent,
                "2026-12-01",
                &session_id(0x1111_1111, i),
                "2026-12-01T10:00:00Z",
            );
            std::fs::File::options()
                .write(true)
                .open(&path)
                .and_then(|file| file.set_modified(recent_mtime))
                .expect("recent mtime");
            newest_change_stamp = newest_change_stamp.max(change_stamp(&path));
            match i {
                0 => absent = path,
                1 => current = path,
                _ => {}
            }
        }
        for i in 0..SETTLED {
            let path = write_rollout(
                &old,
                "2026-11-20",
                &session_id(0x2222_2222, i),
                "2026-11-20T10:00:00Z",
            );
            std::fs::File::options()
                .write(true)
                .open(&path)
                .and_then(|file| file.set_modified(old_mtime))
                .expect("settled mtime");
            newest_change_stamp = newest_change_stamp.max(change_stamp(&path));
        }
        let wall_clock_ns = newest_change_stamp + SETTLE_ADVANCE_NS;
        let engine = Arc::new(
            aac_store::ops::open_engine(store.path().to_str().expect("store path"), None, None)
                .expect("open store"),
        );
        let pricing = ResolverPricing::new(ccs.path());
        Lab {
            home,
            ccs,
            store,
            engine,
            pricing,
            ingestor: Ingestor::new(),
            absent,
            current,
            wall_clock_ns,
        }
    }

    fn env(&self) -> aac_usage::discover::Env {
        aac_usage::discover::Env::from([
            (
                "HOME".into(),
                self.home.path().to_string_lossy().into_owned(),
            ),
            (
                "CCS_HOME".into(),
                self.ccs.path().to_string_lossy().into_owned(),
            ),
            ("PATH".into(), String::new()),
        ])
    }

    fn request(&self, now: i64, overflowed: bool) -> (String, HashSet<String>) {
        scan_frame(&self.engine, now, overflowed)
    }

    fn settle_current(&mut self) {
        let stamp = change_stamp(&self.current);
        self.wall_clock_ns = self.wall_clock_ns.max(stamp) + SETTLE_ADVANCE_NS;
    }

    fn uncapped_len(&self, now: i64, overflowed: bool) -> usize {
        let (text, _) = self.request(now, overflowed);
        let request = aac_usage::protocol::parse_request(text.as_bytes()).expect("agent request");
        serde_json::to_vec(&aac_usage::with_fixture_clock(|| {
            aac_usage::set_fixture_unix_ns(self.wall_clock_ns);
            aac_usage::protocol::scan(&request, self.home.path(), &self.env())
        }))
        .expect("uncapped answer")
        .len()
    }

    fn pass(&mut self, now: i64, overflowed: bool, cap: usize) -> Pass {
        let (text, packed) = self.request(now, overflowed);
        let request = aac_usage::protocol::parse_request(text.as_bytes()).expect("agent request");
        let bytes = aac_usage::with_fixture_clock(|| {
            aac_usage::set_fixture_unix_ns(self.wall_clock_ns);
            aac_usage::protocol::scan_persistent_bounded_bytes(
                request,
                self.home.path(),
                &self.env(),
                cap,
            )
        });
        assert!(bytes.len() <= cap, "{} > {cap}", bytes.len());
        let answer: Value = serde_json::from_slice(&bytes).expect("answer json");
        let mut states = Vec::new();
        let mut checkpoint = Checkpoint::load(&self.engine, HOST).expect("load checkpoint");
        let (applied, saved) = apply_calls(
            &mut checkpoint,
            &self.engine,
            HOST,
            (now, now - 31 * DAY),
            vec![(
                vec!["codex".to_owned()],
                Call::Answered {
                    packed,
                    ledger: HashSet::new(),
                    answer: Ok(scan_answer::Held::plain(bytes)),
                },
            )],
            &|_| (false, false),
            &self.pricing,
            &mut states,
        )
        .expect("apply calls");
        saved.expect("saved option").expect("saved checkpoint");
        let scanner_owned = HashSet::from(["codex".to_owned()]);
        let no_local = HashSet::new();
        let frame = ReportFrame {
            window_from_ms: now - 31 * DAY,
            now,
            local_complete: &no_local,
            scanner_owned: &scanner_owned,
        };
        let mut shaped = Shaped::default();
        shaped.keep(
            &self.ingestor,
            Shaped::build(&frame, &states, vec![0], HashMap::new(), applied.remote),
        );
        let (typed, remember) = shaped.finish().expect("shaped live report");
        let complete = typed[0].complete;
        let result = ingest_live_reports(&self.engine, typed).expect("ingest live report");
        assert!(result.refused.is_empty());
        self.ingestor.accept(remember, &result);
        Pass { answer, complete }
    }

    fn prints(&self) -> Map<String, Value> {
        saved_prints(&self.engine)
    }

    fn hour_input(&self, hour: &str) -> u64 {
        let from = at(hour);
        aac_store::ops::call(
            &self.engine,
            "activityRange",
            &json!({"fromMs": from, "toMs": from + 3_600_000}).to_string(),
        )
        .expect("activity range")["rows"]
            .as_array()
            .expect("range rows")
            .iter()
            .map(|row| row[5].as_u64().expect("input tokens"))
            .sum()
    }

    fn messages(&self) -> usize {
        aac_store::activity::dump_messages(&self.engine)
            .expect("dump messages")
            .len()
    }

    fn last_full_read(&self, now: i64) -> Value {
        crate::analytics_route::compose(
            Arc::clone(&self.engine),
            self.store.path(),
            None,
            &crate::analytics_live::Live::default(),
            Some("range=30d&tz=UTC"),
            now,
        )
        .expect("native Analytics answer")["activity"]["history"]["sources"][0]["lastFullReadAt"]
            .clone()
    }
}

fn without_null_slot(print: &Value) -> Value {
    let mut print = print.clone();
    if let Some(map) = print.as_object_mut()
        && map.get("settledCheckedSlot") == Some(&Value::Null)
    {
        map.remove("settledCheckedSlot");
    }
    print
}

#[test]
fn r77_wincodex_a_quiet_inventory_over_the_reply_cap_completes_and_stores_the_new_turn_once() {
    let mut lab = Lab::new();
    let first = at("2026-12-04T00:00:00.000Z");
    let one = lab.pass(first, false, 64 * 1024 * 1024);
    assert!(
        one.complete,
        "the cold read completes: {}",
        one.answer["kinds"]["codex"]["partial"]
    );
    let saved = lab.prints();
    assert_eq!(saved.len(), RECENT + SETTLED);
    assert!(
        saved.values().all(|print| print["changeStamp"].is_string()),
        "every cold-read print binds a settled changeStamp"
    );
    let quiet_tokens = lab.hour_input(QUIET_HOUR);
    let settled_tokens = lab.hour_input(SETTLED_HOUR);
    assert_eq!(quiet_tokens, 100 * RECENT as u64);
    assert_eq!(settled_tokens, 100 * SETTLED as u64);
    assert_eq!(lab.hour_input(NEW_TURN_HOUR), 0);
    let messages = lab.messages();
    assert_eq!(
        lab.last_full_read(first + 60_000),
        json!(aac_store::usage::iso(first))
    );

    std::fs::remove_file(&lab.absent).expect("remove the absent rollout");
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&lab.current)
        .expect("current rollout");
    writeln!(file, "{}", token_count("2026-12-03T12:30:00Z", 175, 25)).expect("new turn");
    drop(file);
    lab.settle_current();

    let second = at("2026-12-04T00:10:00.000Z");
    let uncapped = lab.uncapped_len(second, true);
    let cap = uncapped / 2;
    let two = lab.pass(second, true, cap);
    let codex = &two.answer["kinds"]["codex"];
    assert_eq!(codex["settledPacked"], true);
    assert_ne!(
        codex["partial"],
        true,
        "the over-cap quiet inventory came back partial with {} prints",
        codex["fingerprints"].as_object().map_or(0, Map::len)
    );
    assert!(
        two.complete,
        "the source completes on the first over-cap pass"
    );
    assert_eq!(two.answer["messages"].as_array().map(Vec::len), Some(1));

    let after = lab.prints();
    let absent_keys: Vec<&String> = saved
        .keys()
        .filter(|key| !after.contains_key(*key))
        .collect();
    assert!(
        absent_keys.is_empty(),
        "the absent rollout's print becomes its tombstone"
    );
    assert_eq!(after.len(), RECENT + SETTLED);
    let mut changed = 0;
    for (key, print) in &after {
        let before = &saved[key];
        if without_null_slot(print) != without_null_slot(before) {
            let settled_slot_only = {
                let mut print = print.clone();
                let mut before = before.clone();
                print
                    .as_object_mut()
                    .map(|map| map.remove("settledCheckedSlot"));
                before
                    .as_object_mut()
                    .map(|map| map.remove("settledCheckedSlot"));
                print == before
            };
            if !settled_slot_only {
                changed += 1;
            }
        }
    }
    assert_eq!(
        changed, 2,
        "only the current rollout's print and the absent rollout's tombstone change"
    );
    assert_eq!(
        lab.hour_input(NEW_TURN_HOUR),
        75,
        "the new turn is stored once"
    );
    assert_eq!(
        lab.hour_input(QUIET_HOUR),
        quiet_tokens,
        "the quiet rollouts keep their rows and the absent one's stay in its tombstone"
    );
    assert_eq!(lab.hour_input(SETTLED_HOUR), settled_tokens);
    assert_eq!(lab.messages(), messages + 1);
    assert_eq!(
        lab.last_full_read(second + 60_000),
        json!(aac_store::usage::iso(second))
    );

    let third = at("2026-12-04T00:20:00.000Z");
    assert!(
        lab.uncapped_len(third, true) > cap,
        "the quiet inventory alone overflows the cap"
    );
    let three = lab.pass(third, true, cap);
    assert_ne!(three.answer["kinds"]["codex"]["partial"], true);
    assert!(three.complete, "a quiet follow-up stays complete");
    assert_eq!(three.answer["rows"], json!([]));
    assert_eq!(lab.prints().len(), RECENT + SETTLED);
    assert_eq!(
        lab.hour_input(NEW_TURN_HOUR),
        75,
        "the new turn is not stored again"
    );
    assert_eq!(lab.hour_input(QUIET_HOUR), quiet_tokens);
    assert_eq!(lab.messages(), messages + 1);
    assert_eq!(
        lab.last_full_read(third + 60_000),
        json!(aac_store::usage::iso(third))
    );
}

#[test]
fn r77_wincodex_a_compact_confirm_keeps_the_saved_print_and_its_rows_unedited() {
    let store = tempfile::tempdir().expect("store");
    let engine =
        aac_store::ops::open_engine(store.path().to_str().expect("store path"), None, None)
            .expect("open store");
    let quiet = "a".repeat(64);
    let settled = "b".repeat(64);
    let quiet_print = json!({"newestUsageMs": 1_796_000_000_000i64, "size": 640, "mtimeMs": 1_796_000_000_000i64,
        "head": "c".repeat(64), "tail": "d".repeat(64), "pathKey": "e".repeat(64), "fileIdentity": "9:1",
        "changeStamp": "134000000000000000", "msgThrough": 640, "msgHead": "f".repeat(64),
        "appendState": {"head": "c".repeat(64), "tail": "d".repeat(64), "parser": {"model": "gpt-6.1-sol"}}});
    let settled_print = json!({"newestUsageMs": 1_795_000_000_000i64, "size": 320, "mtimeMs": 1_795_000_000_000i64,
        "head": "1".repeat(64), "tail": "2".repeat(64), "pathKey": "3".repeat(64), "fileIdentity": "9:2",
        "msgThrough": 320, "msgHead": "4".repeat(64), "settledCheckedSlot": 1});
    let row = |file: &str, hour: &str, input: u64| json!({"k": "codex", "f": file, "m": "gpt-6.1-sol", "p": "openai", "h": hour, "i": input, "o": 0, "cr": 0, "cw": 0, "c": 0.0, "n": 1});
    let apply = |answer: Value| {
        let mut checkpoint = Checkpoint::load(&engine, HOST).expect("load checkpoint");
        let changed = checkpoint
            .change(&engine, HOST, 0, None, |change| {
                let mut cache = change.tool("codex")?;
                let complete = change.apply(
                    "codex",
                    &mut cache,
                    &mut scan_answer::Answer::from_value(&answer),
                    true,
                )?;
                let rows: Vec<(String, u64)> = cache
                    .rows
                    .iter()
                    .map(|row| (row.file.to_string(), row.tokens[0]))
                    .collect();
                change.put("codex", cache)?;
                Ok(((complete, rows), true))
            })
            .expect("change");
        changed.saved.expect("saved").expect("write");
        changed.out
    };
    let (complete, rows) = apply(json!({
        "truncated": false,
        "kinds": {"codex": {"state": "ok", "fingerprints": {quiet.clone(): quiet_print, settled.clone(): settled_print}}},
        "rows": [row(&quiet, "2026-12-01 10:00", 100), row(&settled, "2026-11-20 10:00", 40)],
        "srows": [],
    }));
    assert!(complete);
    assert_eq!(rows.len(), 2);
    let before = saved_prints(&engine);
    assert_eq!(before[&quiet], quiet_print);

    let (complete, rows_after) = apply(json!({
        "truncated": false,
        "kinds": {"codex": {"state": "ok", "settledPacked": true, "fingerprints": {
            quiet.clone(): {"settledConfirmed": true},
            settled.clone(): {"settledCheckedSlot": 2, "settledConfirmed": true},
        }}},
        "rows": [],
        "srows": [],
    }));
    assert!(complete, "a reply of keep markers is a complete inventory");
    assert_eq!(rows_after, rows, "the kept files keep their rows");
    let after = saved_prints(&engine);
    assert_eq!(after.len(), 2);
    assert_eq!(
        after[&quiet], quiet_print,
        "the compact confirm keeps the saved print byte for byte"
    );
    let mut settled_after = settled_print.clone();
    settled_after["settledCheckedSlot"] = json!(2);
    assert_eq!(
        after[&settled], settled_after,
        "a settled confirm still moves its checked slot"
    );
}
