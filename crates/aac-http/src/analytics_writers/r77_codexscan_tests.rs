#![cfg(test)]
use super::scan_state::Checkpoint;
use super::*;
use std::collections::BTreeMap;

const HOST: &str = "ubuntu";
const SETTLED_BEFORE: &str = "2026-11-20T00:00:00.000Z";
const FIRST_HOUR: &str = "2026-12-01T10:00:00.000Z";
const SECOND_HOUR: &str = "2026-12-02T10:00:00.000Z";
const THIRD_HOUR: &str = "2026-12-02T15:00:00.000Z";
const BYSTANDER_HOUR: &str = "2026-12-03T10:00:00.000Z";
const QUIET_HOUR: &str = "2026-12-03T15:00:00.000Z";
const REPLY_CAP: usize = 64 * 1024 * 1024;
const MINUTE: i64 = 60_000;

fn at(text: &str) -> i64 {
    aac_store::contract::parse_iso(text).expect("fixture time") as i64
}

fn session_id(tag: u32) -> String {
    format!("{tag:08x}-7777-4777-8777-000000000077")
}

fn file_key(tag: u32) -> String {
    aac_usage::read::codex::file_key_for(&session_id(tag))
}

fn rollout_body(tag: u32, hour: &str, input: u64) -> String {
    let when = hour.replace(".000Z", "Z");
    [
        json!({"type": "session_meta", "payload": {"id": session_id(tag), "originator": "codex_cli_rs", "cli_version": "1"}}),
        json!({"type": "turn_context", "payload": {"model": "gpt-6.1-sol"}}),
        json!({"timestamp": when, "type": "event_msg", "payload": {"type": "token_count",
            "info": {"total_token_usage": {"input_tokens": input, "output_tokens": 1}}}}),
    ]
    .iter()
    .map(|line| format!("{line}\n"))
    .collect()
}

struct Lab {
    home: Arc<tempfile::TempDir>,
    ccs: tempfile::TempDir,
    _store: tempfile::TempDir,
    engine: Arc<aac_store::engine::Engine>,
    pricing: ResolverPricing,
    ingestor: Ingestor,
    rebound: PathBuf,
    messages: bool,
    per_kind: bool,
    old_central: bool,
    line_from_store: bool,
    kind: &'static str,
}

struct Pass {
    answer: Value,
    complete: bool,
    states: Vec<Value>,
}

impl Lab {
    fn new() -> Self {
        let home = tempfile::tempdir().expect("home");
        let day = home.path().join(".codex/sessions/2026/12/01");
        std::fs::create_dir_all(&day).expect("rollout dir");
        let rebound = day.join(format!(
            "rollout-2026-12-01T10-00-00-{}.jsonl",
            session_id(0xaaaa_aaaa)
        ));
        std::fs::write(&rebound, rollout_body(0xaaaa_aaaa, FIRST_HOUR, 100))
            .expect("first session");
        let bystander = day.join(format!(
            "rollout-2026-12-01T11-00-00-{}.jsonl",
            session_id(0x5555_5555)
        ));
        std::fs::write(&bystander, rollout_body(0x5555_5555, BYSTANDER_HOUR, 50))
            .expect("bystander session");
        Lab::in_home(Arc::new(home), rebound)
    }

    fn beside(&self) -> Self {
        Lab::in_home(Arc::clone(&self.home), self.rebound.clone())
    }

    fn in_home(home: Arc<tempfile::TempDir>, rebound: PathBuf) -> Self {
        let ccs = tempfile::tempdir().expect("ccs home");
        let store = tempfile::tempdir().expect("store");
        let engine = Arc::new(
            aac_store::ops::open_engine(store.path().to_str().expect("store path"), None, None)
                .expect("open store"),
        );
        let pricing = ResolverPricing::new(ccs.path());
        Lab {
            home,
            ccs,
            _store: store,
            engine,
            pricing,
            ingestor: Ingestor::new(),
            rebound,
            messages: true,
            per_kind: false,
            old_central: false,
            line_from_store: false,
            kind: "codex",
        }
    }

    fn rebind(&self, tag: u32, hour: &str, input: u64) {
        std::fs::write(&self.rebound, rollout_body(tag, hour, input)).expect("rebind in place");
    }

    fn quiet_rollouts(&self, count: u32) {
        let day = self.rebound.parent().expect("rollout dir");
        for index in 0..count {
            let tag = 0x1000_0000 + index;
            std::fs::write(
                day.join(format!(
                    "rollout-2026-12-01T12-00-00-{}.jsonl",
                    session_id(tag)
                )),
                rollout_body(tag, QUIET_HOUR, 10),
            )
            .expect("quiet session");
        }
    }

    fn packed_request(
        &self,
        now: i64,
        edit: impl FnOnce(&mut Map<String, Value>),
    ) -> (String, HashSet<String>) {
        let (text, _) = self.request(now);
        let mut frame: Value = serde_json::from_str(&text).expect("request json");
        let mut prints = frame["fingerprints"]["codex"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        edit(&mut prints);
        let packed = aac_usage::protocol::pack_settled(&prints).expect("pack");
        frame["fingerprints"]["_store"]["settledPacked"] = json!({"codex": packed});
        frame["fingerprints"]["codex"] = json!({});
        (frame.to_string(), HashSet::from(["codex".to_owned()]))
    }

    fn scan_text(&self, text: &str, cap: usize) -> Vec<u8> {
        let request = aac_usage::protocol::parse_request(text.as_bytes()).expect("agent request");
        aac_usage::protocol::scan_persistent_bounded_bytes(
            request,
            self.home.path(),
            &self.env(),
            cap,
        )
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

    fn request(&self, now: i64) -> (String, HashSet<String>) {
        let scan_args = self.scan_args(now).expect("request fits");
        (scan_args.text.get().to_owned(), scan_args.packed)
    }

    fn settled(&self, now: i64) -> HashMap<String, u64> {
        let kinds = [self.kind.to_owned()];
        if self.line_from_store {
            settle_lines(&self.engine, HOST, &kinds, now)
        } else {
            HashMap::from([(self.kind.to_owned(), at(SETTLED_BEFORE) as u64)])
        }
    }

    fn scan_args(&self, now: i64) -> Option<scan_state::ScanArgs> {
        let kinds = [self.kind.to_owned()];
        let args = scan_request(
            &kinds,
            now - 31 * DAY,
            json!({}),
            false,
            None,
            self.messages,
        );
        let settled = self.settled(now);
        let mut checkpoint = Checkpoint::load(&self.engine, HOST).expect("load checkpoint");
        if self.old_central {
            checkpoint.forget_ledger_acks();
        }
        let mut requests = checkpoint
            .requests(&self.engine, HOST, args, &kinds, &settled, now)
            .expect("requests");
        if self.per_kind {
            requests = requests.per_kind();
        }
        checkpoint
            .args(&self.engine, HOST, &requests, &kinds)
            .expect("args")
    }

    fn scan(&self, now: i64) -> (HashSet<String>, Vec<u8>) {
        let (text, packed) = self.request(now);
        let request = aac_usage::protocol::parse_request(text.as_bytes()).expect("agent request");
        let bytes = aac_usage::protocol::scan_persistent_bounded_bytes(
            request,
            self.home.path(),
            &self.env(),
            REPLY_CAP,
        );
        (packed, bytes)
    }

    fn pass(&mut self, now: i64) -> Pass {
        let (packed, bytes) = self.scan(now);
        self.merge(now, packed, bytes)
    }

    fn merge(&mut self, now: i64, packed: HashSet<String>, bytes: Vec<u8>) -> Pass {
        let answer: Value = serde_json::from_slice(&bytes).expect("answer json");
        let call = Call::Answered {
            packed,
            ledger: HashSet::new(),
            answer: Ok(scan_answer::Held::plain(bytes)),
        };
        let (states, complete) = self.apply(now, call);
        Pass {
            answer,
            complete,
            states,
        }
    }

    fn apply(&mut self, now: i64, call: Call) -> (Vec<Value>, bool) {
        let checkpoint = Checkpoint::load(&self.engine, HOST).expect("load checkpoint");
        let (states, remote) = self.apply_change(checkpoint, now, call);
        let complete = self.apply_report(now, &states, remote);
        (states, complete)
    }

    fn apply_change(
        &mut self,
        mut checkpoint: Checkpoint,
        now: i64,
        call: Call,
    ) -> (Vec<Value>, Vec<Value>) {
        let skipped = matches!(call, Call::Skipped);
        let mut states = Vec::new();
        let (applied, saved) = apply_calls(
            &mut checkpoint,
            &self.engine,
            HOST,
            (now, now - 31 * DAY),
            vec![(vec![self.kind.to_owned()], call)],
            &|_| (false, false),
            &self.pricing,
            &mut states,
        )
        .expect("apply calls");
        match saved {
            Some(saved) => {
                saved.expect("saved checkpoint");
            }
            None => assert!(skipped, "an answered call saves the checkpoint: {states:?}"),
        }
        (states, applied.remote)
    }

    fn apply_report(&mut self, now: i64, states: &[Value], remote: Vec<Value>) -> bool {
        self.apply_report_marked(now, states, remote, &mut || {})
    }

    fn apply_report_marked(
        &mut self,
        now: i64,
        states: &[Value],
        remote: Vec<Value>,
        mark: &mut dyn FnMut(),
    ) -> bool {
        let scanner_owned = HashSet::from([self.kind.to_owned()]);
        let no_local = HashSet::new();
        let frame = ReportFrame {
            window_from_ms: now - 31 * DAY,
            now,
            local_complete: &no_local,
            scanner_owned: &scanner_owned,
        };
        let mut shaped = Shaped::default();
        let built = Shaped::build(&frame, states, vec![0], HashMap::new(), remote);
        mark();
        shaped.keep(&self.ingestor, built);
        let (typed, remember) = shaped.finish().expect("shaped live report");
        mark();
        let complete = typed[0].complete;
        let result = ingest_live_reports(&self.engine, typed).expect("ingest live report");
        assert!(result.refused.is_empty());
        self.ingestor.accept(remember, &result);
        complete
    }

    fn source(&self, now: i64) -> Value {
        let sources = aac_store::ops::call(
            &self.engine,
            "activitySources",
            &json!({"fromMs": now - 31 * DAY, "toMs": now}).to_string(),
        )
        .expect("activity sources");
        sources["sources"]
            .as_array()
            .expect("sources")
            .iter()
            .find(|source| source["computer"] == HOST && source["tool"] == self.kind)
            .cloned()
            .expect("the source")
    }

    fn prints(&self, now: i64) -> Map<String, Value> {
        let (text, _) = self.request(now);
        let frame: Value = serde_json::from_str(&text).expect("request json");
        frame["fingerprints"]["codex"]
            .as_object()
            .cloned()
            .unwrap_or_default()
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

    fn cached_hour_input(&self, hour: &str, now: i64) -> u64 {
        let label = format!("{}:00", hour[..13].replace('T', " "));
        let mut checkpoint = Checkpoint::load(&self.engine, HOST).expect("load checkpoint");
        checkpoint
            .change(&self.engine, HOST, now - 31 * DAY, None, |change| {
                let cache = change.tool("codex")?;
                let input = cache
                    .rows
                    .iter()
                    .filter(|row| row.hour.as_deref() == Some(label.as_str()))
                    .map(|row| row.tokens[0])
                    .sum();
                Ok((input, false))
            })
            .expect("read cached scanner rows")
            .out
    }

    fn inputs(&self) -> [u64; 4] {
        [FIRST_HOUR, SECOND_HOUR, THIRD_HOUR, BYSTANDER_HOUR].map(|hour| self.hour_input(hour))
    }
}

fn kept_sessions(prints: &Map<String, Value>) -> BTreeMap<String, Value> {
    prints
        .iter()
        .filter(|(_, print)| print["sessionRebound"] == true)
        .map(|(key, print)| (key.clone(), print.clone()))
        .collect()
}

fn tombstones(prints: &Map<String, Value>) -> usize {
    prints
        .values()
        .filter(|print| {
            print["head"]
                .as_str()
                .is_some_and(|head| head.starts_with("aac-gone-v1:"))
        })
        .count()
}

fn rebound_keys(prints: &Map<String, Value>) -> Vec<String> {
    kept_sessions(prints).into_keys().collect()
}

#[test]
fn r77_codexscan_a_rebound_rollout_keeps_the_old_session_counted_once() {
    let mut lab = Lab::new();
    let start = at("2026-12-04T00:00:00.000Z");
    let cold = lab.pass(start);
    assert!(cold.complete, "the cold read completes");
    assert_eq!(lab.inputs(), [100, 0, 0, 50]);
    let (old, new) = (file_key(0xaaaa_aaaa), file_key(0xbbbb_bbbb));
    let live_print = lab.prints(start)[&old].clone();
    assert!(live_print["pathKey"].is_string());

    lab.rebind(0xbbbb_bbbb, SECOND_HOUR, 200);
    let rebind = lab.pass(start + 10 * MINUTE);
    assert!(rebind.complete, "the rebind pass completes");
    assert_eq!(
        lab.inputs(),
        [100, 200, 0, 50],
        "the old session stays counted once beside the new one"
    );
    let saved = lab.prints(start + 10 * MINUTE);
    assert_eq!(rebound_keys(&saved), std::slice::from_ref(&old));
    assert_eq!(saved.len(), 3);
    for binding in ["pathKey", "changeStamp", "readThrough", "appendState"] {
        assert!(
            saved[&old].get(binding).is_none(),
            "the old session keeps no {binding}"
        );
    }
    for kept in [
        "size",
        "mtimeMs",
        "head",
        "tail",
        "fileIdentity",
        "newestUsageMs",
    ] {
        assert_eq!(saved[&old][kept], live_print[kept], "{kept}");
    }
    assert_eq!(saved[&new]["pathKey"], live_print["pathKey"]);

    let quiet = lab.pass(start + 20 * MINUTE);
    assert!(quiet.complete, "a quiet follow-up stays complete");
    assert_eq!(quiet.answer["rows"], json!([]));
    assert_eq!(quiet.answer["srows"], json!([]));
    assert_eq!(
        lab.inputs(),
        [100, 200, 0, 50],
        "a quiet scan neither drops nor doubles"
    );
    let after_quiet = lab.prints(start + 20 * MINUTE);
    assert_eq!(after_quiet.len(), 3);
    assert_eq!(
        kept_sessions(&after_quiet),
        kept_sessions(&saved),
        "the kept session's print does not change on a quiet scan"
    );

    let inside = at("2026-12-31T09:30:00.000Z");
    assert!(lab.pass(inside).complete);
    assert_eq!(lab.inputs(), [100, 200, 0, 50]);
    assert_eq!(
        rebound_keys(&lab.prints(inside)),
        std::slice::from_ref(&old),
        "the old session stays while its usage is inside the scan window"
    );

    let outside = at("2027-01-01T12:30:00.000Z");
    let aged = lab.pass(outside);
    assert!(aged.complete);
    let after = lab.prints(outside);
    assert!(
        !after.contains_key(&old),
        "the old session's print leaves once its usage has left the scan window"
    );
    assert_eq!(after.len(), 2);
    assert_eq!(
        lab.inputs(),
        [100, 200, 0, 50],
        "the hours that left the window stay in the Store"
    );
}

#[test]
fn r77_codexscan_a_deleted_rollout_keeps_its_hours_in_a_tombstone() {
    let mut lab = Lab::new();
    let start = at("2026-12-04T00:00:00.000Z");
    assert!(lab.pass(start).complete);
    assert_eq!(lab.inputs(), [100, 0, 0, 50]);

    std::fs::remove_file(&lab.rebound).expect("delete the rollout");
    let gone = lab.pass(start + 10 * MINUTE);
    assert!(gone.complete);
    let saved = lab.prints(start + 10 * MINUTE);
    assert_eq!(
        saved.len(),
        2,
        "the deleted rollout's print becomes its tombstone"
    );
    assert_eq!(tombstones(&saved), 1);
    assert!(rebound_keys(&saved).is_empty());
    assert_eq!(
        lab.inputs(),
        [100, 0, 0, 50],
        "a deleted rollout's hours stay while they are in the window"
    );
    assert!(lab.pass(start + 20 * MINUTE).complete);
    assert_eq!(lab.inputs(), [100, 0, 0, 50]);
}

#[test]
fn r77_codexscan_a_second_rebind_adds_one_kept_session_and_no_more() {
    let mut lab = Lab::new();
    let start = at("2026-12-04T00:00:00.000Z");
    assert!(lab.pass(start).complete);
    lab.rebind(0xbbbb_bbbb, SECOND_HOUR, 200);
    assert!(lab.pass(start + 10 * MINUTE).complete);
    lab.rebind(0xcccc_cccc, THIRD_HOUR, 300);
    assert!(lab.pass(start + 20 * MINUTE).complete);
    assert_eq!(lab.inputs(), [100, 200, 300, 50]);
    let mut kept = vec![file_key(0xaaaa_aaaa), file_key(0xbbbb_bbbb)];
    kept.sort();
    let saved = lab.prints(start + 20 * MINUTE);
    assert_eq!(rebound_keys(&saved), kept);
    assert_eq!(saved.len(), 4);

    for minutes in [30, 40, 50] {
        let quiet = lab.pass(start + minutes * MINUTE);
        assert!(quiet.complete);
        assert_eq!(quiet.answer["rows"], json!([]));
        assert_eq!(lab.inputs(), [100, 200, 300, 50]);
        let after_quiet = lab.prints(start + minutes * MINUTE);
        assert_eq!(after_quiet.len(), 4);
        assert_eq!(
            kept_sessions(&after_quiet),
            kept_sessions(&saved),
            "the kept sessions neither grow nor change on a quiet scan"
        );
    }

    lab.rebind(0xaaaa_aaaa, FIRST_HOUR, 100);
    assert!(lab.pass(start + 60 * MINUTE).complete);
    assert_eq!(
        lab.inputs(),
        [100, 200, 300, 50],
        "a session restored to its rollout is read again and counted once"
    );
    let mut kept = vec![file_key(0xbbbb_bbbb), file_key(0xcccc_cccc)];
    kept.sort();
    let restored = lab.prints(start + 60 * MINUTE);
    assert_eq!(rebound_keys(&restored), kept);
    assert_eq!(restored.len(), 4);
}

#[test]
fn r77_codexscan_a_kept_session_lasts_while_the_agent_confirms_it() {
    let mut lab = Lab::new();
    let start = at("2026-12-04T00:00:00.000Z");
    assert!(lab.pass(start).complete);
    let old = file_key(0xaaaa_aaaa);
    let mut kept = lab.prints(start)[&old].clone();
    for binding in ["pathKey", "changeStamp", "appendState"] {
        kept.as_object_mut().expect("print").remove(binding);
    }
    kept["sessionRebound"] = json!(true);

    lab.rebind(0xbbbb_bbbb, SECOND_HOUR, 200);
    let (packed, bytes) = lab.scan(start + 10 * MINUTE);
    let mut reply: Value = serde_json::from_slice(&bytes).expect("answer json");
    let prints = reply["kinds"]["codex"]["fingerprints"]
        .as_object_mut()
        .expect("prints");
    if let Some(sent) = prints.get(&old) {
        assert_eq!(
            sent, &kept,
            "the agent sends the saved print without its binding"
        );
    }
    prints.insert(old.clone(), kept.clone());
    let handed = lab.merge(
        start + 10 * MINUTE,
        packed,
        serde_json::to_vec(&reply).expect("reply"),
    );
    assert!(handed.complete);
    assert_eq!(
        lab.inputs(),
        [100, 200, 0, 50],
        "the dashboard keeps the old session it was handed"
    );
    assert_eq!(lab.prints(start + 10 * MINUTE)[&old], kept);

    let (packed, bytes) = lab.scan(start + 20 * MINUTE);
    let reply: Value = serde_json::from_slice(&bytes).expect("answer json");
    assert_eq!(reply["rows"], json!([]), "the kept session is never read");
    let confirmed = reply["kinds"]["codex"]["fingerprints"].get(&old).cloned();
    assert!(lab.merge(start + 20 * MINUTE, packed, bytes).complete);
    let saved = lab.prints(start + 20 * MINUTE);
    match confirmed {
        Some(sent) => {
            assert_eq!(sent, kept, "the agent confirms the kept session unchanged");
            assert_eq!(lab.inputs(), [100, 200, 0, 50]);
            assert_eq!(saved[&old], kept);
        }
        None => {
            assert_eq!(
                lab.inputs(),
                [0, 200, 0, 50],
                "an agent that never confirms the kept session drops it once and doubles nothing"
            );
            assert!(!saved.contains_key(&old));
        }
    }
    assert_eq!(saved.len(), if saved.contains_key(&old) { 3 } else { 2 });
}

#[test]
fn r77_codexscan_a_rollout_that_matches_a_kept_print_is_read_again() {
    let mut lab = Lab::new();
    let start = at("2026-12-04T00:00:00.000Z");
    assert!(lab.pass(start).complete);
    let first_written = std::fs::metadata(&lab.rebound)
        .and_then(|rollout| rollout.modified())
        .expect("rollout mtime");
    let (old, new) = (file_key(0xaaaa_aaaa), file_key(0xbbbb_bbbb));

    lab.rebind(0xbbbb_bbbb, SECOND_HOUR, 200);
    assert!(lab.pass(start + 10 * MINUTE).complete);
    let kept = lab.prints(start + 10 * MINUTE)[&old].clone();
    assert_eq!(kept["sessionRebound"], true);

    lab.rebind(0xaaaa_aaaa, FIRST_HOUR, 100);
    std::fs::File::options()
        .write(true)
        .open(&lab.rebound)
        .and_then(|rollout| rollout.set_modified(first_written))
        .expect("restore the first mtime");
    let returned = lab.pass(start + 20 * MINUTE);
    assert!(returned.complete);
    let saved = lab.prints(start + 20 * MINUTE);
    for same in ["size", "mtimeMs", "head", "tail", "fileIdentity"] {
        assert_eq!(
            saved[&old][same], kept[same],
            "the returned rollout matches the kept print's {same}"
        );
    }
    assert_ne!(
        returned.answer["rows"],
        json!([]),
        "the returned rollout is read, never confirmed from the kept print"
    );
    assert!(
        saved[&old]["pathKey"].is_string(),
        "the session is bound to its rollout again"
    );
    assert!(saved[&old].get("sessionRebound").is_none());
    assert_eq!(rebound_keys(&saved), [new]);
    assert_eq!(saved.len(), 3);
    assert_eq!(lab.inputs(), [100, 200, 0, 50]);
}

#[test]
fn r77_codexscan_compact_confirmations_make_room_for_a_stamp_removal() {
    let mut lab = Lab::new();
    lab.quiet_rollouts(40);
    let settle = std::time::Duration::from_millis(60);
    std::thread::sleep(settle);
    let start = at("2026-12-04T00:00:00.000Z");
    assert!(lab.pass(start).complete);
    assert!(lab.pass(start + 10 * MINUTE).complete);
    let old = file_key(0xaaaa_aaaa);
    assert!(
        lab.prints(start + 10 * MINUTE)[&old]["changeStamp"].is_string(),
        "the fixture needs a stamped saved print"
    );
    assert_eq!(lab.hour_input(QUIET_HOUR), 400);
    let first_written = std::fs::metadata(&lab.rebound)
        .and_then(|rollout| rollout.modified())
        .expect("rollout mtime");

    let (text, _) = lab.packed_request(start + 20 * MINUTE, |_| {});
    let whole = lab.scan_text(&text, REPLY_CAP);
    let compact = lab.scan_text(&text, whole.len() - 1);
    let quiet: Value = serde_json::from_slice(&compact).expect("quiet answer");
    assert_ne!(
        quiet["kinds"]["codex"]["partial"], true,
        "the quiet inventory confirms compactly"
    );
    assert_eq!(
        quiet["kinds"]["codex"]["fingerprints"][&old],
        json!({"settledConfirmed": true})
    );
    let cap = compact.len();

    lab.rebind(0xbbbb_bbbb, SECOND_HOUR, 200);
    std::fs::File::options()
        .write(true)
        .open(&lab.rebound)
        .and_then(|rollout| rollout.set_modified(first_written))
        .expect("restore the first mtime");
    std::thread::sleep(settle);
    let coarse = aac_usage::fsx::identity_and_change_stamp(
        &lab.rebound,
        &std::fs::metadata(&lab.rebound).expect("rollout metadata"),
    )
    .expect("change stamp")
    .1
    .to_string();
    let removal_at = start + 30 * MINUTE;
    let (text, packed) = lab.packed_request(removal_at, |prints| {
        prints[&old]["changeStamp"] = json!(coarse);
    });
    let bytes = lab.scan_text(&text, cap);
    assert!(bytes.len() <= cap, "{} > {cap}", bytes.len());
    let reply: Value = serde_json::from_slice(&bytes).expect("capped answer");
    let sent = &reply["kinds"]["codex"]["fingerprints"][&old];
    assert!(
        sent["size"].is_u64(),
        "the reply at cap {cap} carries the changed print: {reply}"
    );
    assert!(sent.get("changeStamp").is_none(), "{reply}");
    assert!(!lab.merge(removal_at, packed, bytes).complete);
    let saved = lab.prints(removal_at);
    assert!(
        saved[&old].get("changeStamp").is_none(),
        "the dashboard drops the stale stamp"
    );
    assert_eq!(saved.len(), 42, "the omitted confirmations stay cached");
    assert_eq!(lab.inputs(), [100, 0, 0, 50]);
    assert_eq!(lab.hour_input(QUIET_HOUR), 400);

    let roomier = cap + 200;
    let mut finished = None;
    for step in 1..=8 {
        let now = removal_at + step * 10 * MINUTE;
        let (text, packed) = lab.packed_request(now, |_| {});
        let bytes = lab.scan_text(&text, roomier);
        assert!(bytes.len() <= roomier, "{} > {roomier}", bytes.len());
        if lab.merge(now, packed, bytes).complete {
            finished = Some(now);
            break;
        }
    }
    let finished = finished.expect("the inventory completes within eight passes");
    assert_eq!(
        lab.inputs(),
        [100, 200, 0, 50],
        "the restored rollout is read once and the old session stays"
    );
    assert_eq!(
        lab.hour_input(QUIET_HOUR),
        400,
        "the omitted confirmations cost no rows"
    );
    assert_eq!(lab.prints(finished).len(), 43);
}

#[test]
fn r77_codexscan_compact_confirmations_make_room_for_the_first_row() {
    let mut lab = Lab::new();
    lab.messages = false;
    lab.quiet_rollouts(40);
    std::thread::sleep(std::time::Duration::from_millis(60));
    let start = at("2026-12-04T00:00:00.000Z");
    assert!(lab.pass(start).complete);
    assert!(lab.pass(start + 10 * MINUTE).complete);
    assert_eq!(lab.hour_input(QUIET_HOUR), 400);
    let confirmed = file_key(0xaaaa_aaaa);
    let grown = file_key(0x5555_5555);
    let grown_path = day_rollout(&lab, "11-00-00", 0x5555_5555);
    let mut body = std::fs::read_to_string(&grown_path).expect("bystander rollout");
    body.push_str(&format!(
        "{}\n",
        json!({"timestamp": QUIET_HOUR.replace(".000Z", "Z"), "type": "event_msg", "payload": {"type": "token_count",
            "info": {"total_token_usage": {"input_tokens": 80, "output_tokens": 2}}}})
    ));
    std::fs::write(&grown_path, body).expect("grow the bystander");

    let paged_at = start + 20 * MINUTE;
    let (text, packed) = lab.packed_request(paged_at, |_| {});
    let carried_rows = |reply: &Value| {
        reply["rows"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|row| row["f"] == grown.as_str()))
    };
    let confirms = |reply: &Value| !reply["kinds"]["codex"]["fingerprints"][&confirmed].is_null();
    let read_at = |cap: usize| {
        let bytes = lab.scan_text(&text, cap);
        let reply: Value = serde_json::from_slice(&bytes).expect("capped answer");
        (bytes, reply)
    };
    let (whole, reply) = read_at(REPLY_CAP);
    assert!(carried_rows(&reply) && confirms(&reply), "{reply}");
    let (mut too_small, mut roomy) = (0, whole.len());
    while roomy - too_small > 1 {
        let cap = too_small + (roomy - too_small) / 2;
        let (bytes, reply) = read_at(cap);
        if bytes.len() <= cap && carried_rows(&reply) && confirms(&reply) {
            roomy = cap;
        } else {
            too_small = cap;
        }
    }

    let cap = roomy - 1;
    let (bytes, reply) = read_at(cap);
    assert!(bytes.len() <= cap, "{} > {cap}", bytes.len());
    assert!(
        carried_rows(&reply),
        "one byte under the room for rows and confirmations together, the rows still travel: {reply}"
    );
    assert!(!confirms(&reply), "{reply}");
    assert_eq!(reply["truncated"], true, "{reply}");
    assert_eq!(reply["kinds"]["codex"]["partial"], true, "{reply}");
    assert!(!lab.merge(paged_at, packed, bytes).complete);
    assert_eq!(
        lab.prints(paged_at).len(),
        42,
        "the omitted confirmations stay cached"
    );

    let mut finished = None;
    for step in 1..=8 {
        let now = paged_at + step * 10 * MINUTE;
        if lab.pass(now).complete {
            finished = Some(now);
            break;
        }
    }
    let finished = finished.expect("the inventory completes within eight passes");
    assert_eq!(lab.inputs(), [100, 0, 0, 50]);
    assert_eq!(
        lab.hour_input(QUIET_HOUR),
        430,
        "the grown rollout adds its 30 once and the omitted confirmations cost no rows"
    );
    assert_eq!(lab.prints(finished).len(), 42);
}

fn day_rollout(lab: &Lab, clock: &str, tag: u32) -> PathBuf {
    lab.rebound.parent().expect("rollout dir").join(format!(
        "rollout-2026-12-01T{clock}-{}.jsonl",
        session_id(tag)
    ))
}

#[test]
fn r77_codexscan_an_interrupted_rebind_chain_keeps_every_earlier_session() {
    let mut lab = Lab::new();
    let unstable = day_rollout(&lab, "13-00-00", 0x7777_0001);
    std::fs::write(&unstable, rollout_body(0x7777_0001, QUIET_HOUR, 10)).expect("unstable rollout");
    let start = at("2026-12-04T00:00:00.000Z");
    assert!(lab.pass(start).complete);
    assert_eq!(lab.inputs(), [100, 0, 0, 50]);

    lab.rebind(0xbbbb_bbbb, SECOND_HOUR, 200);
    std::fs::write(&unstable, rollout_body(0x7777_0001, QUIET_HOUR, 11)).expect("changed rollout");
    let rotated = unstable.clone();
    aac_usage::read::codex::seam::after_next_peek(&unstable, move || {
        std::fs::write(&rotated, rollout_body(0x7777_0002, QUIET_HOUR, 20)).expect("rotate");
    });
    let interrupted = lab.pass(start + 10 * MINUTE);
    assert!(
        !interrupted.complete,
        "the first rebind lands on a partial pass"
    );
    let (first, second) = (file_key(0xaaaa_aaaa), file_key(0xbbbb_bbbb));
    let saved = lab.prints(start + 10 * MINUTE);
    assert!(saved[&first]["pathKey"].is_string());
    assert_eq!(
        saved[&first]["pathKey"], saved[&second]["pathKey"],
        "the partial pass leaves two saved sessions on one path"
    );

    lab.rebind(0xcccc_cccc, THIRD_HOUR, 300);
    let longer = format!(
        "{}{}\n",
        rollout_body(0xcccc_cccc, THIRD_HOUR, 300),
        json!({"type": "turn_context", "payload": {"model": "gpt-6.1-sol"}})
    );
    std::fs::write(day_rollout(&lab, "14-00-00", 0xcccc_cccc), longer).expect("longer copy");
    let mut finished = None;
    for step in 2..=6 {
        let now = start + step * 10 * MINUTE;
        if lab.pass(now).complete {
            finished = Some(now);
            break;
        }
    }
    let finished = finished.expect("a complete pass follows the second rebind");
    assert_eq!(
        lab.inputs(),
        [100, 200, 300, 50],
        "both earlier sessions of the rollout stay counted once"
    );
    let kept = rebound_keys(&lab.prints(finished));
    assert!(kept.contains(&first) && kept.contains(&second), "{kept:?}");
    assert!(lab.pass(finished + 10 * MINUTE).complete);
    assert_eq!(lab.inputs(), [100, 200, 300, 50]);
}

#[test]
fn r77_codexscan_deleting_one_of_a_plain_and_compressed_pair_keeps_its_usage_once() {
    let mut lab = Lab::new();
    let plain = day_rollout(&lab, "13-00-00", 0xdddd_0001);
    std::fs::write(&plain, rollout_body(0xdddd_0001, THIRD_HOUR, 70)).expect("plain rollout");
    let mut compressed = plain.clone().into_os_string();
    compressed.push(".zst");
    std::fs::write(
        &compressed,
        zstd::bulk::compress(rollout_body(0xdddd_0002, QUIET_HOUR, 30).as_bytes(), 3)
            .expect("compress"),
    )
    .expect("compressed rollout");
    let start = at("2026-12-04T00:00:00.000Z");
    assert!(lab.pass(start).complete);
    assert_eq!(lab.inputs(), [100, 0, 70, 50]);
    assert_eq!(lab.hour_input(QUIET_HOUR), 30);
    let saved = lab.prints(start);
    assert_eq!(
        saved[&file_key(0xdddd_0001)]["pathKey"],
        saved[&file_key(0xdddd_0002)]["pathKey"],
        "the pair shares one path key"
    );

    std::fs::remove_file(&plain).expect("delete the plain rollout");
    for minutes in [10, 20] {
        let now = start + minutes * MINUTE;
        assert!(lab.pass(now).complete);
        assert_eq!(
            lab.inputs(),
            [100, 0, 70, 50],
            "the deleted rollout's usage stays in its tombstone, once"
        );
        assert_eq!(lab.hour_input(QUIET_HOUR), 30);
        let after = lab.prints(now);
        assert!(rebound_keys(&after).is_empty());
        assert_eq!(
            after.len(),
            4,
            "the deleted rollout's print becomes its tombstone"
        );
        assert_eq!(tombstones(&after), 1);
    }
}

#[cfg(unix)]
#[test]
fn r77_codexscan_an_aged_kept_session_from_an_optional_root_lets_the_scan_complete() {
    use std::os::unix::fs::PermissionsExt;
    let mut lab = Lab::new();
    let root = lab.home.path().join("work/codex/sessions");
    std::fs::create_dir_all(&root).expect("optional root");
    let optional = root.join(format!(
        "rollout-2026-12-02T15-00-00-{}.jsonl",
        session_id(0xeeee_0001)
    ));
    std::fs::write(&optional, rollout_body(0xeeee_0001, THIRD_HOUR, 70)).expect("optional rollout");
    let locked = lab.home.path().join("work/locked");
    std::fs::create_dir_all(&locked).expect("locked folder");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).expect("lock");
    let unlock = || {
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).expect("unlock");
    };
    if std::fs::read_dir(&locked).is_ok() {
        unlock();
        return;
    }

    let start = at("2026-12-04T00:00:00.000Z");
    let cold = lab.pass(start);
    let old = file_key(0xeeee_0001);
    let saved = lab.prints(start);
    let limited = cold.answer["kinds"]["codex"]["optionalSearchLimited"] == true;
    let optional_print = saved[&old]["optionalRoot"] == true;
    let cold_inputs = lab.inputs();

    std::fs::write(&optional, rollout_body(0xeeee_0002, QUIET_HOUR, 30)).expect("rebind");
    let rebind_at = start + 10 * MINUTE;
    let (packed, bytes) = lab.scan(rebind_at);
    let mut reply: Value = serde_json::from_slice(&bytes).expect("answer json");
    let marked = reply["kinds"]["codex"]["fingerprints"][&old]["sessionRebound"] == true;
    if marked {
        reply["kinds"]["codex"]["fingerprints"][&old]["optionalRoot"] = json!(true);
    }
    let rebound = lab.merge(
        rebind_at,
        packed,
        serde_json::to_vec(&reply).expect("reply"),
    );
    let rebound_inputs = lab.inputs();
    let kept = lab.prints(rebind_at)[&old].clone();

    let outside = at("2027-01-03T00:00:00.000Z");
    let aged = lab.pass(outside);
    let after = lab.prints(outside);
    let again = lab.pass(outside + 10 * MINUTE);
    unlock();

    let mut shown = cold.answer.clone();
    shown["kinds"]["codex"]["fingerprints"] = json!({});
    assert!(
        cold.complete && limited && optional_print,
        "{} {limited} {optional_print} {shown}",
        cold.complete
    );
    assert_eq!(cold_inputs, [100, 0, 70, 50]);
    assert!(rebound.complete && marked);
    assert_eq!(rebound_inputs, [100, 0, 70, 50]);
    assert_eq!(kept["sessionRebound"], true);
    assert_eq!(
        kept["optionalRoot"], true,
        "the saved marker carries the optional-root flag"
    );
    assert!(
        aged.complete,
        "an aged marker is not an unconfirmed live file: {}",
        aged.answer["kinds"]["codex"]
    );
    assert!(
        aged.answer["kinds"]["codex"]
            .get("unconfirmedFiles")
            .is_none()
    );
    assert!(
        !after.contains_key(&old),
        "the aged marker leaves the checkpoint"
    );
    assert!(again.complete);
    assert_eq!(
        lab.inputs(),
        [100, 0, 70, 50],
        "hours outside the window stay in the Store"
    );
    assert_eq!(lab.hour_input(QUIET_HOUR), 30);
}

fn four_complete_passes(lab: &mut Lab, start: i64, expected: [u64; 4]) -> i64 {
    let (mut complete, mut now) = (0, start);
    for step in 0..12 {
        now = start + step * 10 * MINUTE;
        let pass = lab.pass(now);
        assert!(
            lab.hour_input(SECOND_HOUR) <= expected[1],
            "pass {step} never counts the replacement twice: {:?}",
            lab.inputs()
        );
        if pass.complete {
            complete += 1;
            assert_eq!(lab.inputs(), expected, "complete pass {complete}");
            if complete == 4 {
                break;
            }
        }
    }
    assert_eq!(complete, 4, "four complete passes inside twelve");
    now
}

#[test]
fn r77_astra_a_rollout_replaced_after_its_second_header_read_counts_once() {
    let mut lab = Lab::new();
    let replaced = day_rollout(&lab, "16-00-00", 0x9999_0001);
    std::fs::write(&replaced, rollout_body(0x9999_0001, THIRD_HOUR, 70)).expect("first session");
    let (grouped, second_read) = (replaced.clone(), replaced.clone());
    aac_usage::read::codex::seam::after_next_peek(&replaced, move || {
        let rewritten = second_read.clone();
        aac_usage::read::codex::seam::before_next_body_open(&second_read, move || {
            std::fs::write(&rewritten, rollout_body(0x9999_0002, SECOND_HOUR, 200))
                .expect("replace before opening the body");
        });
    });
    let last = four_complete_passes(&mut lab, at("2026-12-04T00:00:00.000Z"), [100, 200, 0, 50]);
    let saved = lab.prints(last);
    assert!(
        saved.get(&file_key(0x9999_0001)).is_none(),
        "the replaced session was never read, so nothing is saved for it"
    );
    assert!(rebound_keys(&saved).is_empty());
    assert!(saved[&file_key(0x9999_0002)]["pathKey"].is_string());
    assert!(grouped.exists());
}

#[test]
fn r77_astra_a_rollout_rewritten_while_its_body_is_read_counts_once() {
    let mut lab = Lab::new();
    let replaced = day_rollout(&lab, "17-00-00", 0x9999_0011);
    std::fs::write(&replaced, rollout_body(0x9999_0011, THIRD_HOUR, 70)).expect("first session");
    let grouped = replaced.clone();
    aac_usage::read::codex::seam::after_next_peek(&replaced, move || {
        let second_read = grouped.clone();
        aac_usage::read::codex::seam::before_next_body_open(&grouped, move || {
            let rewritten = second_read.clone();
            aac_usage::read::codex::seam::after_next_peek(&second_read, move || {
                std::fs::write(&rewritten, rollout_body(0x9999_0012, SECOND_HOUR, 200))
                    .expect("rewrite once the body is open");
            });
        });
    });
    let last = four_complete_passes(&mut lab, at("2026-12-04T00:00:00.000Z"), [100, 200, 0, 50]);
    let saved = lab.prints(last);
    assert!(saved.get(&file_key(0x9999_0011)).is_none());
    assert!(rebound_keys(&saved).is_empty());
    assert!(saved[&file_key(0x9999_0012)]["pathKey"].is_string());
}

fn complete_pass_from(lab: &mut Lab, start: i64) -> i64 {
    (0..6)
        .map(|step| start + step * 10 * MINUTE)
        .find(|now| lab.pass(*now).complete)
        .expect("a complete pass inside six")
}

#[test]
fn r77_astra_a_live_rollout_swapped_back_after_a_header_read_is_counted_once_past_its_deletion() {
    let mut lab = Lab::new();
    let path = day_rollout(&lab, "18-00-00", 0x8888_0001);
    std::fs::write(&path, rollout_body(0x8888_0001, THIRD_HOUR, 70)).expect("live session");
    let start = at("2026-12-04T00:00:00.000Z");
    assert!(lab.pass(start).complete);
    assert_eq!(lab.inputs(), [100, 0, 70, 50]);

    let aside = lab.home.path().join("moved-aside.jsonl");
    std::fs::rename(&path, &aside).expect("move the live session aside");
    std::fs::write(&path, rollout_body(0x8888_0002, SECOND_HOUR, 200))
        .expect("another file at the path");
    let longer = format!(
        "{}{}\n",
        rollout_body(0x8888_0002, SECOND_HOUR, 200),
        json!({"type": "turn_context", "payload": {"model": "gpt-6.1-sol"}})
    );
    std::fs::write(day_rollout(&lab, "19-00-00", 0x8888_0002), longer).expect("longer copy");
    let restored = path.clone();
    aac_usage::read::codex::seam::after_next_peek(&path, move || {
        std::fs::rename(&aside, &restored).expect("the live session returns to its path");
    });
    let swapped = complete_pass_from(&mut lab, start + 10 * MINUTE);
    assert_eq!(lab.inputs(), [100, 200, 70, 50]);

    std::fs::remove_file(&path).expect("delete the live session");
    let deleted = complete_pass_from(&mut lab, swapped + 10 * MINUTE);
    assert_eq!(
        lab.inputs(),
        [100, 200, 70, 50],
        "a deleted rollout's hours stay, counted once"
    );
    let saved = lab.prints(deleted);
    assert!(rebound_keys(&saved).is_empty());
    assert_eq!(tombstones(&saved), 1);
    assert!(
        saved[&file_key(0x8888_0001)]["head"]
            .as_str()
            .is_some_and(|head| head.starts_with("aac-gone-v1:")),
        "the deleted session is held only by its tombstone"
    );
}

#[test]
fn r77_astra_a_session_restored_in_place_before_the_pass_ends_is_never_kept_as_an_old_one() {
    let mut lab = Lab::new();
    let path = day_rollout(&lab, "20-00-00", 0x6666_0001);
    std::fs::write(&path, rollout_body(0x6666_0001, THIRD_HOUR, 70)).expect("live session");
    let start = at("2026-12-04T00:00:00.000Z");
    assert!(lab.pass(start).complete);
    assert_eq!(lab.inputs(), [100, 0, 70, 50]);

    std::fs::write(&path, rollout_body(0x6666_0002, SECOND_HOUR, 200)).expect("rebind in place");
    let longer = format!(
        "{}{}\n",
        rollout_body(0x6666_0002, SECOND_HOUR, 200),
        json!({"type": "turn_context", "payload": {"model": "gpt-6.1-sol"}})
    );
    std::fs::write(day_rollout(&lab, "21-00-00", 0x6666_0002), longer).expect("longer copy");
    let walked_later = day_rollout(&lab, "22-00-00", 0x6666_0003);
    std::fs::write(&walked_later, rollout_body(0x6666_0003, QUIET_HOUR, 10))
        .expect("later rollout");
    let restored = path.clone();
    aac_usage::read::codex::seam::after_next_peek(&walked_later, move || {
        std::fs::write(&restored, rollout_body(0x6666_0001, THIRD_HOUR, 70))
            .expect("restore in place");
    });
    let mut finished = false;
    for step in 1..=6 {
        let now = start + step * 10 * MINUTE;
        finished = lab.pass(now).complete;
        assert!(
            rebound_keys(&lab.prints(now)).is_empty(),
            "pass {step}: a session that is live at its path is never kept as an old one"
        );
        if finished {
            break;
        }
    }
    assert!(finished, "a complete pass inside six");
    assert_eq!(lab.inputs(), [100, 200, 70, 50]);
    assert_eq!(lab.hour_input(QUIET_HOUR), 10);
}

#[test]
fn r77_astra_a_rollout_swapped_away_and_back_around_the_body_open_counts_once() {
    let mut lab = Lab::new();
    let path = day_rollout(&lab, "23-00-00", 0x4444_0001);
    std::fs::write(&path, rollout_body(0x4444_0001, THIRD_HOUR, 70)).expect("first session");
    std::fs::write(
        day_rollout(&lab, "23-30-00", 0x4444_0002),
        rollout_body(0x4444_0002, SECOND_HOUR, 200),
    )
    .expect("other session copy");
    let other = lab.home.path().join("other.jsonl");
    std::fs::write(&other, rollout_body(0x4444_0002, SECOND_HOUR, 200)).expect("other file");
    let aside = lab.home.path().join("aside.jsonl");
    let (grouped, second_read) = (path.clone(), path.clone());
    aac_usage::read::codex::seam::after_next_peek(&path, move || {
        let body_opened = grouped.clone();
        aac_usage::read::codex::seam::before_next_body_open(&grouped, move || {
            std::fs::rename(&second_read, &aside).expect("first file aside");
            std::fs::rename(&other, &second_read).expect("other file in");
            let swapped = second_read.clone();
            aac_usage::read::codex::seam::after_next_peek(&body_opened, move || {
                std::fs::rename(&swapped, &other).expect("other file out");
                std::fs::rename(&aside, &swapped).expect("first file back");
            });
        });
    });
    four_complete_passes(&mut lab, at("2026-12-04T00:00:00.000Z"), [100, 200, 70, 50]);
}

fn corrected_codex_append_replaces_usage(messages: bool, move_day: bool, grows_during_read: bool) {
    use std::io::Write;

    let mut lab = Lab::new();
    lab.messages = messages;
    if grows_during_read {
        let distinct = lab.rebound.with_file_name(format!(
            "rollout-2026-12-01T10-00-01-{}.jsonl",
            session_id(0xaaaa_aaaa)
        ));
        std::fs::rename(&lab.rebound, &distinct).expect("isolated rollout for the body hook");
        lab.rebound = distinct;
    }
    let middle = |hour, input| {
        let rollout = rollout_body(0xaaaa_aaaa, hour, input);
        let (header, rest) = rollout.split_once('\n').expect("header line");
        let pad = format!(
            "{{\"type\":\"padding\",\"payload\":\"{}\"}}\n",
            "x".repeat(512)
        );
        format!("{header}\n{pad}{rest}{pad}")
    };
    let corrected_hour = if move_day { SECOND_HOUR } else { FIRST_HOUR };
    let original = middle(FIRST_HOUR, 100);
    let corrected = middle(corrected_hour, 900);
    assert_eq!(original.len(), corrected.len());
    assert_eq!(original[..256], corrected[..256]);
    assert_eq!(
        original[original.len() - 256..],
        corrected[corrected.len() - 256..]
    );

    std::fs::write(&lab.rebound, &original).expect("original rollout");
    let now = at("2026-12-04T00:00:00.000Z");
    assert!(lab.pass(now).complete);
    assert_eq!(lab.hour_input(FIRST_HOUR), 100);

    std::fs::write(&lab.rebound, &corrected).expect("interior correction");
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&lab.rebound)
        .expect("append");
    writeln!(
        file,
        "{}",
        json!({"type":"turn_context", "payload":{"model":"gpt-6.1-sol"}})
    )
    .expect("ordinary append");
    drop(file);

    let appended_during_read = Arc::new(std::sync::atomic::AtomicBool::new(false));
    if grows_during_read {
        let path = lab.rebound.clone();
        let recorded = Arc::clone(&appended_during_read);
        aac_usage::read::codex::seam::before_next_body_open(&lab.rebound, move || {
            let writer_path = path.clone();
            aac_usage::read::codex::seam::after_next_peek(&path, move || {
                let mut file = std::fs::OpenOptions::new()
                    .append(true)
                    .open(writer_path)
                    .expect("live append");
                writeln!(
                    file,
                    "{}",
                    json!({"type":"turn_context", "payload":{"model":"gpt-6.1-sol"}})
                )
                .expect("append on the open body handle");
                recorded.store(true, std::sync::atomic::Ordering::Relaxed);
            });
        });
    }
    let pass = lab.pass(now + MINUTE);
    assert_eq!(
        appended_during_read.load(std::sync::atomic::Ordering::Relaxed),
        grows_during_read
    );
    assert!(pass.complete, "correction must complete");
    let key = file_key(0xaaaa_aaaa);
    assert!(
        pass.answer["kinds"]["codex"]["fingerprints"][&key]["readFrom"].is_null(),
        "the corrected session must replace its old rows"
    );
    assert!(lab.pass(now + 2 * MINUTE).complete);
    let mut cold = Lab::new();
    cold.messages = messages;
    std::fs::copy(&lab.rebound, &cold.rebound).expect("cold scan of the same bytes");
    assert!(cold.pass(now + 2 * MINUTE).complete);
    for hour in [FIRST_HOUR, SECOND_HOUR, BYSTANDER_HOUR] {
        assert_eq!(
            lab.hour_input(hour),
            cold.hour_input(hour),
            "incremental hour {hour}"
        );
    }
    assert_eq!(lab.hour_input(corrected_hour), 900);
}

#[test]
fn r79_corrected_codex_append_replaces_usage_without_messages() {
    corrected_codex_append_replaces_usage(false, false, false);
}

#[test]
fn r79_corrected_codex_append_replaces_usage_with_messages() {
    corrected_codex_append_replaces_usage(true, false, false);
}

#[test]
fn r79_corrected_codex_append_replaces_the_old_day() {
    corrected_codex_append_replaces_usage(true, true, false);
}

#[test]
fn r79_corrected_codex_append_moves_days_even_when_the_body_grows() {
    corrected_codex_append_replaces_usage(true, true, true);
}

fn old_codex_checkpoint_repairs_once(messages: bool, settled: bool) {
    let mut lab = Lab::new();
    lab.messages = messages;
    let mut cold = Lab::new();
    cold.messages = messages;
    let now = at("2026-12-04T00:00:00.000Z");
    let hour = if settled {
        "2026-11-18T10:00:00.000Z"
    } else {
        FIRST_HOUR
    };
    std::fs::write(&lab.rebound, rollout_body(0xaaaa_aaaa, hour, 100)).expect("old rollout");
    let (packed, bytes) = lab.scan(now);
    let mut old: Value = serde_json::from_slice(&bytes).expect("old scanner reply");

    std::fs::write(&lab.rebound, rollout_body(0xaaaa_aaaa, hour, 900)).expect("corrected rollout");
    if settled {
        let old_mtime = std::time::UNIX_EPOCH + Duration::from_millis(at(hour) as u64);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&lab.rebound)
            .expect("rollout")
            .set_modified(old_mtime)
            .expect("settled rollout mtime");
    }
    let key = file_key(0xaaaa_aaaa);
    let (_, bytes) = lab.scan(now);
    let current: Value = serde_json::from_slice(&bytes).expect("current fingerprint");
    let mut legacy = current["kinds"]["codex"]["fingerprints"][&key].clone();
    let parser = legacy["appendState"]["parser"]
        .as_object_mut()
        .expect("append parser");
    assert!(
        parser
            .insert("prefixHash".to_owned(), Value::Null)
            .is_some()
    );
    parser.insert("previous".to_owned(), json!([100.0, 1.0, 0.0, 0.0]));
    old["kinds"]["codex"]["fingerprints"][&key] = legacy;
    assert!(
        lab.merge(now, packed, serde_json::to_vec(&old).expect("legacy reply"))
            .complete
    );
    assert_eq!(
        lab.hour_input(hour),
        100,
        "the legacy Store has the stale total"
    );

    std::fs::copy(&lab.rebound, &cold.rebound).expect("cold fixture");
    assert!(cold.pass(now + MINUTE).complete);
    let repaired = if settled {
        let (request, packed) = lab.packed_request(now + MINUTE, |_| {});
        let bytes = lab.scan_text(&request, REPLY_CAP);
        lab.merge(now + MINUTE, packed, bytes)
    } else {
        lab.pass(now + MINUTE)
    };
    assert!(repaired.complete);
    assert_eq!(
        lab.cached_hour_input(hour, now + MINUTE),
        cold.hour_input(hour)
    );
    assert_eq!(lab.cached_hour_input(hour, now + MINUTE), 900);
    let expected_store_total = if settled { 100 } else { 900 };
    assert_eq!(lab.hour_input(hour), expected_store_total);
    assert_eq!(lab.hour_input(BYSTANDER_HOUR), 50);
    let print = &repaired.answer["kinds"]["codex"]["fingerprints"][&key];
    assert!(print["appendState"]["parser"]["prefixHash"].is_string());

    let quiet = lab.pass(now + 2 * MINUTE);
    assert!(quiet.complete);
    assert_eq!(
        quiet.answer["rows"],
        json!([]),
        "the upgraded print must be quiet"
    );
    assert_eq!(lab.cached_hour_input(hour, now + 2 * MINUTE), 900);
    assert_eq!(lab.hour_input(hour), expected_store_total);
}

#[test]
fn r77_codexscan_old_quiet_active_checkpoint_repairs_once() {
    old_codex_checkpoint_repairs_once(false, false);
    old_codex_checkpoint_repairs_once(true, false);
}

#[test]
fn r77_codexscan_old_quiet_settled_checkpoint_repairs_once() {
    old_codex_checkpoint_repairs_once(false, true);
}

fn paged_upgrade_preserves_fell_out_rows_and_message_cursors(tight: bool) {
    let mut lab = Lab::new();
    lab.quiet_rollouts(19);
    std::thread::sleep(Duration::from_millis(75));
    let now = at("2026-12-04T00:00:00.000Z");
    let (packed, bytes) = lab.scan(now);
    let mut old: Value = serde_json::from_slice(&bytes).expect("first scanner reply");
    assert_eq!(
        old["messages"]
            .as_array()
            .expect("delivered messages")
            .len(),
        21
    );
    let prints = old["kinds"]["codex"]["fingerprints"]
        .as_object_mut()
        .expect("cold prints");
    assert_eq!(prints.len(), 21);
    for print in prints.values_mut() {
        let parser = print["appendState"]["parser"]
            .as_object_mut()
            .expect("parser");
        assert!(parser.remove("prefixHash").is_some());
        assert!(
            print["msgThrough"]
                .as_u64()
                .is_some_and(|through| through > 0)
        );
        assert!(print["msgHead"].is_string());
    }
    assert!(
        lab.merge(
            now,
            packed,
            serde_json::to_vec(&old).expect("release 78 reply")
        )
        .complete
    );
    let legacy = lab.prints(now);
    let hour = |lab: &Lab, hour, now| {
        assert_eq!(lab.cached_hour_input(hour, now), lab.hour_input(hour));
        lab.hour_input(hour)
    };
    let expected = [FIRST_HOUR, BYSTANDER_HOUR, QUIET_HOUR];
    assert_eq!(expected.map(|key| hour(&lab, key, now)), [100, 50, 190]);

    let step = now + MINUTE;
    let (_, full) = lab.scan(step);
    let full: Value = serde_json::from_slice(&full).expect("full reply");
    let cap = if tight {
        2_200
    } else {
        serde_json::to_vec(&full).expect("full reply").len() / 2
    };
    let mut seen = HashSet::new();
    for page_no in 0..legacy.len() {
        let time = step + page_no as i64 * MINUTE;
        let (text, packed) = lab.request(time);
        let bytes = lab.scan_text(&text, cap);
        assert!(bytes.len() <= cap);
        let page = lab.merge(time, packed, bytes);
        let kind = &page.answer["kinds"]["codex"];
        if page_no == 0 {
            assert!(!page.complete, "first page must be capped");
        }
        assert!(
            page.answer["messages"].as_array().is_none_or(Vec::is_empty),
            "page {page_no} replayed a delivered message"
        );
        assert_eq!(expected.map(|key| hour(&lab, key, time)), [100, 50, 190]);
        let saved = lab.prints(time);
        assert_eq!(saved.len(), legacy.len());
        let before = seen.len();
        if let Some(keys) = kind["replacedFiles"].as_array() {
            for key in keys {
                assert!(seen.insert(key.as_str().expect("replacement key").to_owned()));
            }
        }
        assert!(
            seen.len() > before,
            "page {page_no} made no progress at cap {cap}"
        );
        if tight {
            assert_eq!(seen.len(), before + 1, "tight cap {cap}");
        }
        for (key, prior) in &legacy {
            let current = &saved[key];
            if seen.contains(key) {
                assert!(current["appendState"]["parser"]["prefixHash"].is_string());
                assert_eq!(current["msgThrough"], prior["msgThrough"]);
                assert_eq!(current["msgHead"], prior["msgHead"]);
            } else {
                assert_eq!(current, prior, "page {page_no} changed an omitted rollout");
            }
        }
        if seen.len() == legacy.len() {
            let quiet = lab.pass(time + MINUTE);
            assert!(quiet.complete);
            assert_eq!(quiet.answer["rows"], json!([]));
            assert!(
                quiet.answer["messages"]
                    .as_array()
                    .is_none_or(Vec::is_empty)
            );
            return;
        }
    }
    panic!("upgrade did not finish within one capped pass per rollout");
}

#[test]
fn r79_paged_upgrade_preserves_fell_out_rows_and_message_cursors() {
    paged_upgrade_preserves_fell_out_rows_and_message_cursors(false);
}

#[test]
fn r79_tightly_paged_upgrade_finishes_one_file_at_a_time() {
    paged_upgrade_preserves_fell_out_rows_and_message_cursors(true);
}

#[cfg(unix)]
fn codex_interior_correction_with_restored_mtime(messages: bool) {
    let mut lab = Lab::new();
    lab.messages = messages;
    let now = at("2026-12-04T00:00:00.000Z");
    let body = |input| {
        let rollout = rollout_body(0xaaaa_aaaa, FIRST_HOUR, input);
        let (header, rest) = rollout.split_once('\n').expect("session header");
        let pad = json!({"type":"padding","payload":"x".repeat(512)});
        format!("{header}\n{pad}\n{rest}{pad}\n")
    };
    std::fs::write(&lab.rebound, body(100)).expect("original rollout");
    std::thread::sleep(Duration::from_millis(75));
    assert!(lab.pass(now).complete);
    assert_eq!(lab.hour_input(FIRST_HOUR), 100);
    let original = aac_usage::util::fingerprint(&lab.rebound).expect("original edges");
    let key = file_key(0xaaaa_aaaa);
    let prior = lab.prints(now)[&key].clone();
    let mtime = std::fs::metadata(&lab.rebound)
        .expect("metadata")
        .modified()
        .expect("mtime");
    std::fs::write(&lab.rebound, body(900)).expect("interior correction");
    std::fs::OpenOptions::new()
        .write(true)
        .open(&lab.rebound)
        .expect("rollout")
        .set_modified(mtime)
        .expect("restore mtime");
    std::thread::sleep(Duration::from_millis(75));
    assert_eq!(
        aac_usage::util::fingerprint(&lab.rebound).expect("same edges"),
        original
    );
    let time = now + MINUTE;
    let result = lab.pass(time);
    assert!(result.complete);
    let saved = lab.prints(time);
    assert!(prior["changeStamp"].is_string());
    assert_ne!(saved[&key]["changeStamp"], prior["changeStamp"]);
    let mut cold = Lab::new();
    cold.messages = messages;
    std::fs::copy(&lab.rebound, &cold.rebound).expect("corrected fixture");
    assert!(cold.pass(time).complete);
    assert_eq!(cold.hour_input(FIRST_HOUR), 900);
    assert_eq!(lab.hour_input(FIRST_HOUR), cold.hour_input(FIRST_HOUR));
    assert_eq!(
        lab.cached_hour_input(FIRST_HOUR, time),
        cold.hour_input(FIRST_HOUR)
    );
    assert_eq!(
        saved[&key]["appendState"]["parser"]["prefixHash"],
        cold.prints(time)[&key]["appendState"]["parser"]["prefixHash"]
    );
}

#[cfg(unix)]
#[test]
fn r79_codex_interior_edit_with_restored_mtime_repairs_usage_without_messages() {
    codex_interior_correction_with_restored_mtime(false);
}

#[cfg(unix)]
#[test]
fn r79_codex_interior_edit_with_restored_mtime_repairs_usage_with_messages() {
    codex_interior_correction_with_restored_mtime(true);
}

const LONG_HOUR: &str = "2026-12-02T20:00:00.000Z";

fn long_rollout(lab: &Lab, tag: u32, turns: u64) -> String {
    let path = lab.rebound.with_file_name(format!(
        "rollout-2026-12-02T20-00-00-{}.jsonl",
        session_id(tag)
    ));
    let when = LONG_HOUR.replace(".000Z", "Z");
    let mut body = [
        json!({"type": "session_meta", "payload": {"id": session_id(tag), "originator": "codex_cli_rs", "cli_version": "1"}}),
        json!({"type": "turn_context", "payload": {"model": "gpt-6.1-sol"}}),
    ]
    .iter()
    .map(|line| format!("{line}\n"))
    .collect::<String>();
    for turn in 1..=turns {
        body.push_str(&format!(
            "{}\n",
            json!({"timestamp": when, "type": "event_msg", "payload": {"type": "token_count",
                "info": {"total_token_usage": {"input_tokens": turn * 100, "output_tokens": turn}}}})
        ));
    }
    std::fs::write(&path, body).expect("long rollout");
    file_key(tag)
}

fn pass_with_lines(
    lab: &mut Lab,
    now: i64,
    lines: Option<u64>,
    edit: impl FnOnce(&mut Map<String, Value>),
) -> Pass {
    pass_capped(lab, now, lines, REPLY_CAP, edit)
}

fn pass_capped(
    lab: &mut Lab,
    now: i64,
    lines: Option<u64>,
    cap: usize,
    edit: impl FnOnce(&mut Map<String, Value>),
) -> Pass {
    let (text, packed) = lab.request(now);
    let mut frame: Value = serde_json::from_str(&text).expect("request json");
    edit(
        frame["fingerprints"]["codex"]
            .as_object_mut()
            .expect("codex prints"),
    );
    let mut request =
        aac_usage::protocol::parse_request(frame.to_string().as_bytes()).expect("agent request");
    request.line_budget = lines;
    let bytes = aac_usage::protocol::scan_persistent_bounded_bytes(
        request,
        lab.home.path(),
        &lab.env(),
        cap,
    );
    lab.merge(now, packed, bytes)
}

fn stamp_older_classifier(prints: &mut Map<String, Value>, key: &str) {
    let print = prints.get_mut(key).expect("long print");
    print["usageSkipped"] = json!(true);
    print
        .as_object_mut()
        .expect("print object")
        .remove("codexOversizedChecked");
}

fn sent_messages(pass: &Pass) -> usize {
    pass.answer["messages"].as_array().map_or(0, Vec::len)
}

const MESSAGE_FRAME_BYTES: usize = 2753;

#[test]
fn r81_a_cut_legacy_reread_under_a_bounded_frame_keeps_its_progress_and_finishes() {
    let mut lab = Lab::new();
    let key = long_rollout(&lab, 0x7777_0003, 10);
    std::thread::sleep(Duration::from_millis(75));
    let start = at("2026-12-04T00:00:00.000Z");
    assert!(lab.pass(start).complete);
    assert_eq!(lab.hour_input(LONG_HOUR), 1000);

    let mut cached = Vec::new();
    let mut sent = Vec::new();
    for pass in 1..=6 {
        let now = start + pass * MINUTE;
        let step = pass_capped(&mut lab, now, Some(4), MESSAGE_FRAME_BYTES, |prints| {
            if pass == 1 {
                stamp_older_classifier(prints, &key);
            }
        });
        cached.push(lab.cached_hour_input(LONG_HOUR, now));
        let print = &step.answer["kinds"]["codex"]["fingerprints"][&key];
        println!(
            "pass {pass}: cached {:?} messages {} replaced {} truncated {} readFrom {} readThrough {} msgThrough {}",
            cached.last(),
            sent_messages(&step),
            step.answer["kinds"]["codex"]["replacedFiles"],
            step.answer["truncated"],
            print["readFrom"],
            print["readThrough"],
            print["msgThrough"]
        );
        sent.push(sent_messages(&step));
    }
    assert_eq!(cached, [200, 600, 1000, 1000, 1000, 1000]);
    assert_eq!(sent, [0; 6]);
    let settled = lab.pass(start + 7 * MINUTE);
    assert!(settled.complete, "{}", settled.answer);
    assert!(
        settled.answer["kinds"]["codex"]
            .get("replacedFiles")
            .is_none()
    );
    assert_eq!(sent_messages(&settled), 0);
    assert_eq!(lab.hour_input(LONG_HOUR), 1000);
}

const PRE_WINDOW_CLOCK: &str = "2026-10-01T05:00:00.000Z";
const EDGE_HOUR: &str = "2026-11-03T00:00:00.000Z";
const EDGE_CLOCK: &str = "2026-11-03T00:45:00.000Z";
const HOUR: i64 = 3_600_000;

fn timed_rollout(lab: &Lab, tag: u32, clocks: &[&str]) -> (PathBuf, String) {
    let path = lab.rebound.with_file_name(format!(
        "rollout-2026-10-01T05-00-00-{}.jsonl",
        session_id(tag)
    ));
    let mut body = [
        json!({"type": "session_meta", "payload": {"id": session_id(tag), "originator": "codex_cli_rs", "cli_version": "1"}}),
        json!({"type": "turn_context", "payload": {"model": "gpt-6.1-sol"}}),
    ]
    .iter()
    .map(|line| format!("{line}\n"))
    .collect::<String>();
    for (index, clock) in clocks.iter().enumerate() {
        let turn = index as u64 + 1;
        body.push_str(&format!(
            "{}\n",
            json!({"timestamp": clock.replace(".000Z", "Z"), "type": "event_msg", "payload": {"type": "token_count",
                "info": {"total_token_usage": {"input_tokens": turn * 100, "output_tokens": turn}}}})
        ));
    }
    std::fs::write(&path, body).expect("timed rollout");
    (path, file_key(tag))
}

#[derive(Clone, Copy, Debug)]
enum Ending {
    DeletedBeforeCatchUp,
    EdgeHourLeavesBeforeCatchUp,
}

fn history_after(restart: bool, ending: Ending) -> [u64; 3] {
    let mut lab = Lab::new();
    let mut clocks = vec![PRE_WINDOW_CLOCK; 2];
    clocks.extend([EDGE_CLOCK; 4]);
    clocks.extend([LONG_HOUR; 4]);
    let (path, key) = timed_rollout(&lab, 0x7777_0004, &clocks);
    let start = at("2026-12-04T00:30:00.000Z");
    assert!(lab.pass(start).complete);
    let held = [EDGE_HOUR, LONG_HOUR, FIRST_HOUR].map(|hour| lab.hour_input(hour));
    assert_eq!(held, [400, 400, 100]);

    let lagging = start + MINUTE;
    if restart {
        let cut = pass_with_lines(&mut lab, lagging, Some(4), |prints| {
            let print = prints.get_mut(&key).expect("timed print");
            print["msgThrough"] = json!(0);
            print
                .as_object_mut()
                .expect("print object")
                .remove("msgHead");
        });
        assert_eq!(cut.answer["kinds"]["codex"]["replacedFiles"], json!([key]));
        assert!(!cut.complete);
    } else {
        assert!(lab.pass(lagging).complete);
    }
    let amber = [EDGE_HOUR, LONG_HOUR, FIRST_HOUR].map(|hour| lab.hour_input(hour));
    let later = start + 2 * HOUR;
    match ending {
        Ending::DeletedBeforeCatchUp => {
            std::fs::remove_file(&path).expect("delete the rollout");
            assert!(lab.pass(start + 2 * MINUTE).complete);
            assert!(lab.pass(later).complete);
        }
        Ending::EdgeHourLeavesBeforeCatchUp => {
            for step in 0..4 {
                if lab.pass(later + step * MINUTE).complete {
                    break;
                }
            }
            assert!(lab.pass(later + 5 * MINUTE).complete);
        }
    }
    let kept = [EDGE_HOUR, LONG_HOUR, FIRST_HOUR].map(|hour| lab.hour_input(hour));
    println!("restart {restart} {ending:?}: held {held:?} amber {amber:?} kept {kept:?}");
    kept
}

#[test]
fn r81_a_restart_cut_then_deleted_keeps_what_a_deletion_without_the_restart_keeps() {
    assert_eq!(
        history_after(true, Ending::DeletedBeforeCatchUp),
        history_after(false, Ending::DeletedBeforeCatchUp)
    );
}

#[test]
fn r81_a_restart_cut_while_its_oldest_hour_leaves_the_window_keeps_that_hour() {
    assert_eq!(
        history_after(true, Ending::EdgeHourLeavesBeforeCatchUp),
        history_after(false, Ending::EdgeHourLeavesBeforeCatchUp)
    );
}

#[test]
fn r80_a_cut_reread_counts_each_row_once_and_finishes() {
    let mut lab = Lab::new();
    let key = long_rollout(&lab, 0x7777_0001, 6);
    std::thread::sleep(Duration::from_millis(75));
    let start = at("2026-12-04T00:00:00.000Z");
    assert!(lab.pass(start).complete);
    assert_eq!(lab.hour_input(LONG_HOUR), 600);

    let reread = pass_with_lines(&mut lab, start + MINUTE, Some(4), |prints| {
        let print = prints.get_mut(&key).expect("long print");
        print["usageSkipped"] = json!(true);
        print
            .as_object_mut()
            .expect("print object")
            .remove("codexOversizedChecked");
    });
    assert_eq!(
        reread.answer["kinds"]["codex"]["replacedFiles"],
        json!([key])
    );
    assert_eq!(lab.cached_hour_input(LONG_HOUR, start + MINUTE), 200);

    let resumed = pass_with_lines(&mut lab, start + 2 * MINUTE, Some(2), |_| {});
    assert!(!resumed.complete);
    assert_eq!(lab.cached_hour_input(LONG_HOUR, start + 2 * MINUTE), 400);

    let finished = pass_with_lines(&mut lab, start + 3 * MINUTE, None, |_| {});
    assert!(finished.complete);
    assert_eq!(lab.cached_hour_input(LONG_HOUR, start + 3 * MINUTE), 600);
    assert_eq!(lab.hour_input(LONG_HOUR), 600);
    assert_eq!(lab.hour_input(FIRST_HOUR), 100);
    assert_eq!(lab.hour_input(BYSTANDER_HOUR), 50);
}

#[test]
fn r80_a_restart_cut_before_its_first_row_counts_each_row_once() {
    let mut lab = Lab::new();
    let start = at("2026-12-04T00:00:00.000Z");
    assert!(lab.pass(start).complete);
    let key = long_rollout(&lab, 0x7777_0002, 6);
    std::thread::sleep(Duration::from_millis(75));
    let first = pass_with_lines(&mut lab, start + MINUTE, Some(4), |_| {});
    assert!(!first.complete);
    assert_eq!(lab.cached_hour_input(LONG_HOUR, start + MINUTE), 200);

    let restarted = pass_with_lines(&mut lab, start + 2 * MINUTE, Some(2), |prints| {
        let print = prints.get_mut(&key).expect("long print");
        print["msgThrough"] = json!(0);
        print
            .as_object_mut()
            .expect("print object")
            .remove("msgHead");
    });
    assert!(!restarted.complete);

    let finished = pass_with_lines(&mut lab, start + 3 * MINUTE, None, |_| {});
    assert!(finished.complete);
    assert_eq!(lab.cached_hour_input(LONG_HOUR, start + 3 * MINUTE), 600);
    assert_eq!(lab.hour_input(LONG_HOUR), 600);
}

const PAGES_PAST_THE_REQUEST: usize = 4;
const PRINTS_PER_PAGE: usize = 10_000;
const PRINT_NOISE_BYTES: usize = 400;

fn incompressible_hex(bytes: usize) -> String {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut text = String::with_capacity(bytes);
    while text.len() < bytes {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        text.push_str(&format!("{state:016x}"));
    }
    text
}

fn codex_cell(lab: &Lab, now: i64, range: &str) -> Value {
    let live = crate::analytics_live::Live::default();
    let payload = crate::analytics_route::compose(
        Arc::clone(&lab.engine),
        lab.ccs.path(),
        None,
        &live,
        Some(&format!("platform=windows&range={range}&tz=UTC")),
        now,
    )
    .expect("compose");
    let record: Value = serde_json::from_str(
        &std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/spec/views/analytics/cases.json"),
        )
        .expect("cases.json"),
    )
    .expect("cases json");
    let offsets: Vec<[i64; 2]> = record["zone"]["offsets"]
        .as_array()
        .expect("offsets")
        .iter()
        .map(|row| {
            [
                row[0].as_i64().expect("start"),
                row[1].as_i64().expect("minutes"),
            ]
        })
        .collect();
    let zone = aac_num::intl::Zone::proven(
        record["zone"]["from"].as_i64().expect("from"),
        record["zone"]["to"].as_i64().expect("to"),
        &offsets,
    )
    .expect("zone");
    let probe: Vec<String> = record["probe"]
        .as_array()
        .expect("probe")
        .iter()
        .map(|word| word.as_str().expect("probe word").to_owned())
        .collect();
    let style = aac_num::intl::proven_style(&probe).expect("style");
    let included = aac_views::analytics_usage_included::included_view(&payload, now, &zone, style)
        .expect("included view");
    let row = included["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|row| row["tool"] == "Codex")
        .cloned()
        .unwrap_or_else(|| panic!("the Codex row: {included}"));
    row["cells"]
        .as_array()
        .expect("cells")
        .iter()
        .find(|cell| cell["id"] == HOST)
        .cloned()
        .unwrap_or_else(|| panic!("the {HOST} cell: {row}"))
}

fn codex_state(states: &[Value]) -> &Value {
    states
        .iter()
        .find(|state| state["tool"] == "codex")
        .expect("a codex source state")
}

#[test]
fn r80_a_tool_past_either_frame_limit_is_never_ok_and_keeps_its_usage() {
    let mut lab = Lab::new();
    lab.quiet_rollouts(40);
    let start = at("2026-12-04T00:00:00.000Z");
    assert!(lab.pass(start).complete);
    assert!(lab.pass(start + MINUTE).complete);
    let held = (lab.inputs(), lab.hour_input(QUIET_HOUR));
    assert_eq!(held, ([100, 0, 0, 50], 400));
    let read = lab.source(start + MINUTE);
    assert_eq!(read["state"], "ok", "{read}");
    let last_complete = read["lastCompleteMs"].clone();

    let answer_at = start + 2 * MINUTE;
    let (text, packed) = lab.packed_request(answer_at, |_| {});
    let whole = lab.scan_text(&text, REPLY_CAP);
    let compact = lab.scan_text(&text, whole.len() - 1);
    let cut = lab.scan_text(&text, compact.len() / 2);
    let answer_cliff = lab.merge(answer_at, packed, cut);
    assert!(!answer_cliff.complete, "{}", answer_cliff.answer);
    let state = codex_state(&answer_cliff.states);
    assert_eq!(state["state"], "scanning", "{state}");
    let shown = lab.source(answer_at);
    assert_eq!(shown["state"], "partial", "{shown}");
    assert_eq!(shown["cause"], Value::Null, "{shown}");
    assert_eq!(shown["lastCompleteMs"], last_complete, "{shown}");
    assert_eq!((lab.inputs(), lab.hour_input(QUIET_HOUR)), held);
    let cell = codex_cell(&lab, answer_at, "7d");
    assert_eq!(cell["tone"], "cached", "{cell}");
    assert!(
        cell["text"].as_str().expect("text").starts_with("Cached"),
        "{cell}"
    );

    let noise = incompressible_hex(PAGES_PAST_THE_REQUEST * PRINTS_PER_PAGE * PRINT_NOISE_BYTES);
    let mut index = 0usize;
    for page in 0..PAGES_PAST_THE_REQUEST {
        let mut grown: Value = serde_json::from_slice(&whole).expect("answer json");
        grown["kinds"]["codex"]["partial"] = json!(true);
        let prints = grown["kinds"]["codex"]["fingerprints"]
            .as_object_mut()
            .expect("answer prints");
        for _ in 0..PRINTS_PER_PAGE {
            let key = format!("{:064x}", 0xfeed_0000_0000_u64 + index as u64);
            let extra = &noise[index * PRINT_NOISE_BYTES..(index + 1) * PRINT_NOISE_BYTES];
            prints.insert(
                key.clone(),
                json!({"pathKey": key, "size": 1, "mtimeMs": 1, "extra": extra}),
            );
            index += 1;
        }
        let grown = serde_json::to_vec(&grown).expect("grown answer");
        assert!(grown.len() <= aac_protocol::MAX_SCAN_FRAME_BYTES);
        let grown_at = start + (3 + page as i64) * MINUTE;
        let packed = HashSet::from(["codex".to_owned()]);
        assert!(!lab.merge(grown_at, packed, grown).complete);
    }
    let request_at = start + (3 + PAGES_PAST_THE_REQUEST as i64) * MINUTE;
    assert!(
        lab.scan_args(request_at).is_none(),
        "prints that do not fit the request frame get no request"
    );
    let (states, complete) = lab.apply(request_at, Call::Skipped);
    assert!(!complete);
    let state = codex_state(&states);
    assert_eq!(state["state"], "unreadable", "{state}");
    assert_eq!(state["cause"], "source_limit", "{state}");
    let shown = lab.source(request_at);
    assert_eq!(shown["state"], "unreadable", "{shown}");
    assert_eq!(shown["cause"], "source_limit", "{shown}");
    assert_eq!(shown["lastCompleteMs"], last_complete, "{shown}");
    assert_eq!((lab.inputs(), lab.hour_input(QUIET_HOUR)), held);
    let cell = codex_cell(&lab, request_at, "7d");
    assert_eq!(cell["text"], "Read, partial", "{cell}");
    assert_eq!(cell["tone"], "cached", "{cell}");
    let tip = cell["tip"].as_str().expect("tip");
    assert!(
        tip.starts_with("Some usage log sources exceeded the scan limit."),
        "{cell}"
    );
    assert!(tip.contains("Last full read"), "{cell}");
    let empty = codex_cell(&lab, request_at + 10 * DAY, "24h");
    assert_eq!(empty["text"], "Can't read", "{empty}");
    assert_eq!(empty["tone"], "unavailable", "{empty}");
}

const R83_BURST: u32 = 9_000;
const R83_FITS: u32 = 2_500;

impl Lab {
    fn r83_burst_rollouts(&self, count: u32) {
        let day = self.rebound.parent().expect("rollout dir");
        for index in 0..count {
            let tag = 0x2000_0000 + index;
            std::fs::write(
                day.join(format!(
                    "rollout-2026-12-01T12-00-00-{}.jsonl",
                    session_id(tag)
                )),
                rollout_body(tag, QUIET_HOUR, 10),
            )
            .expect("burst session");
        }
    }

    fn r83_framed_pass(&mut self, now: i64) -> (usize, Pass) {
        let args = self.scan_args(now).expect("the request fits");
        let request =
            aac_usage::protocol::parse_request(args.text.get().as_bytes()).expect("agent request");
        let bytes = aac_usage::with_fixture_clock(|| {
            aac_usage::protocol::scan_persistent_bounded_bytes(
                request,
                self.home.path(),
                &self.env(),
                aac_protocol::MAX_SCAN_FRAME_BYTES,
            )
        });
        (bytes.len(), self.merge(now, args.packed, bytes))
    }
}

fn r83_burst_passes(count: u32) -> Vec<(usize, usize, usize, u64, bool)> {
    let mut lab = Lab::new();
    let start = at("2026-12-04T00:00:00.000Z");
    assert!(lab.pass(start).complete);
    assert!(lab.pass(start + MINUTE).complete);
    let held = lab.inputs();
    lab.r83_burst_rollouts(count);
    let mut passes = Vec::new();
    let mut now = start + MINUTE;
    loop {
        now += MINUTE;
        let (bytes, pass) = lab.r83_framed_pass(now);
        let codex = &pass.answer["kinds"]["codex"];
        assert_ne!(
            codex["messagePageOnly"],
            true,
            "pass {}: one message and no rows ({bytes} B)",
            passes.len() + 1
        );
        assert!(bytes <= aac_protocol::MAX_SCAN_FRAME_BYTES);
        assert_eq!(lab.inputs(), held, "earlier usage is kept");
        passes.push((
            bytes,
            pass.answer["rows"].as_array().map_or(0, Vec::len),
            pass.answer["messages"].as_array().map_or(0, Vec::len),
            lab.hour_input(QUIET_HOUR),
            pass.complete,
        ));
        println!(
            "r83 burst {count} pass {}: {:?}",
            passes.len(),
            passes.last()
        );
        if pass.complete || passes.len() >= 12 {
            break;
        }
    }
    passes
}

#[test]
fn r83_a_codex_burst_past_the_answer_frame_keeps_rows_and_messages_flowing() {
    let passes = r83_burst_passes(R83_BURST);
    let mut delivered = 0;
    for (index, (_, rows, messages, quiet, _)) in passes.iter().enumerate() {
        if index + 1 < passes.len() {
            assert!(
                *rows > 1 && *messages > 1,
                "pass {}: {rows} rows, {messages} messages",
                index + 1
            );
        }
        assert!(*quiet >= delivered, "pass {}: usage went back", index + 1);
        if *rows > 0 {
            assert!(
                *quiet > delivered,
                "pass {}: rows stalled at {quiet}",
                index + 1
            );
        }
        delivered = *quiet;
    }
    let last = passes.last().expect("a pass");
    assert!(last.4, "the burst completes: {passes:?}");
    assert!(
        passes.len() > 1,
        "the burst needs more than one page: {passes:?}"
    );
    assert_eq!(delivered, u64::from(R83_BURST) * 10);
}

#[test]
fn r83_a_codex_burst_that_fits_the_frame_completes_in_one_pass() {
    let passes = r83_burst_passes(R83_FITS);
    assert_eq!(passes.len(), 1, "{passes:?}");
    assert!(passes[0].4);
    assert_eq!(passes[0].3, u64::from(R83_FITS) * 10);
    assert_eq!(passes[0].2, R83_FITS as usize);
}

#[test]
fn r83_a_codex_burst_cut_by_deadline_reports_partial_and_resumes() {
    const COUNT: u32 = 120;
    let mut lab = Lab::new();
    let start = at("2026-12-04T00:00:00.000Z");
    assert!(lab.pass(start).complete);
    assert!(lab.pass(start + MINUTE).complete);
    let held = lab.inputs();
    let day = lab.rebound.parent().expect("rollout dir");
    let base_time = std::time::UNIX_EPOCH + std::time::Duration::from_millis(start as u64);
    let mut paths = Vec::with_capacity(COUNT as usize);
    for index in 0..COUNT {
        let tag = 0x2100_0000 + index;
        let path = day.join(format!(
            "rollout-2026-12-01T12-00-00-{}.jsonl",
            session_id(tag)
        ));
        std::fs::write(&path, rollout_body(tag, QUIET_HOUR, 10)).expect("deadline burst session");
        std::fs::File::options()
            .write(true)
            .open(&path)
            .expect("open burst session")
            .set_modified(base_time - std::time::Duration::from_secs(u64::from(COUNT - index)))
            .expect("mtime");
        paths.push(path);
    }
    let cut_at = paths[60].clone();
    aac_usage::read::codex::seam::before_next_body_open(&cut_at, move || {
        aac_usage::advance_fixture_clock(std::time::Duration::from_millis(
            super::SCANNER_BUDGET_MS + 1_000,
        ));
    });

    let (bytes1, pass1) = lab.r83_framed_pass(start + 2 * MINUTE);
    assert!(bytes1 <= aac_protocol::MAX_SCAN_FRAME_BYTES);
    assert_eq!(pass1.answer["truncated"], true, "{}", pass1.answer);
    assert_eq!(
        pass1.answer["kinds"]["codex"]["partial"], true,
        "{}",
        pass1.answer
    );
    assert!(!pass1.complete, "deadline cut pass must remain incomplete");
    let rows1 = pass1.answer["rows"].as_array().map_or(0, Vec::len);
    assert!(
        rows1 > 0 && rows1 < COUNT as usize,
        "deadline cut must deliver a strict subset: rows={rows1}"
    );
    assert_eq!(lab.inputs(), held, "earlier usage is kept on deadline cut");

    let (bytes2, pass2) = lab.r83_framed_pass(start + 3 * MINUTE);
    assert!(bytes2 <= aac_protocol::MAX_SCAN_FRAME_BYTES);
    assert_eq!(pass2.answer["truncated"], false, "{}", pass2.answer);
    assert!(
        pass2.answer["kinds"]["codex"].get("partial").is_none(),
        "{}",
        pass2.answer
    );
    assert!(pass2.complete, "resume pass must complete cleanly");
    assert_eq!(lab.inputs(), held, "earlier usage is kept after resume");
    assert_eq!(lab.hour_input(QUIET_HOUR), u64::from(COUNT) * 10);
    let total_messages = pass1.answer["messages"].as_array().map_or(0, Vec::len)
        + pass2.answer["messages"].as_array().map_or(0, Vec::len);
    assert_eq!(total_messages, COUNT as usize);
}

const R84_SETTLED_HOUR: &str = "2026-11-19T10:00:00.000Z";
const R84_NOW: &str = "2026-12-04T10:00:00.000Z";
const R84_FILES: u32 = 600;

fn r84_without_ledger(text: &str) -> String {
    let mut frame: Value = serde_json::from_str(text).expect("request json");
    if let Some(store) = frame["fingerprints"]["_store"].as_object_mut() {
        store.shift_remove("settledLedger");
    }
    frame.to_string()
}

fn r84_prints(cache: &scan_state::Cache) -> Value {
    let mut prints = cache
        .fingerprints
        .get("codex")
        .or_else(|| cache.fingerprints.get("omp"))
        .map(scan_print::Prints::to_value)
        .unwrap_or_default();
    for print in prints
        .as_object_mut()
        .into_iter()
        .flat_map(|map| map.values_mut())
    {
        if let Some(print) = print.as_object_mut() {
            print.shift_remove("settledCheckedSlot");
        }
    }
    prints
}

struct R84Pass {
    pass: Pass,
    request: usize,
    answer: usize,
}

impl Lab {
    fn r84_settled_rollouts(&self, count: u32) -> Vec<PathBuf> {
        let day = self.home.path().join(".codex/sessions/2026/11/19");
        std::fs::create_dir_all(&day).expect("settled day");
        let paths: Vec<PathBuf> = (0..count)
            .map(|index| {
                let tag = 0x3000_0000 + index;
                let path = day.join(format!(
                    "rollout-2026-11-19T10-00-00-{}.jsonl",
                    session_id(tag)
                ));
                std::fs::write(&path, rollout_body(tag, R84_SETTLED_HOUR, 10))
                    .expect("settled session");
                std::fs::File::options()
                    .write(true)
                    .open(&path)
                    .expect("settled file")
                    .set_modified(
                        std::time::UNIX_EPOCH
                            + std::time::Duration::from_millis(at(R84_SETTLED_HOUR) as u64),
                    )
                    .expect("settled mtime");
                path
            })
            .collect();
        let_the_prints_settle();
        paths
    }

    fn r84_pass(&mut self, now: i64, agent_ledger: bool) -> R84Pass {
        self.r84_pass_capped(now, agent_ledger, aac_protocol::MAX_SCAN_FRAME_BYTES)
    }

    fn r84_pass_capped(&mut self, now: i64, agent_ledger: bool, cap: usize) -> R84Pass {
        let scan_args = self.scan_args(now).expect("request fits");
        let mut text = scan_args.text.get().to_owned();
        let mut ledger = scan_args.ledger.clone();
        if self.old_central {
            text = r84_without_ledger(&text);
            ledger.clear();
        }
        let agent_text = if agent_ledger {
            text.clone()
        } else {
            r84_without_ledger(&text)
        };
        let bytes = self.scan_text(&agent_text, cap);
        assert!(bytes.len() <= cap, "{} > {cap}", bytes.len());
        let (request, answer) = (text.len(), bytes.len());
        let parsed: Value = serde_json::from_slice(&bytes).expect("answer json");
        let call = Call::Answered {
            packed: scan_args.packed,
            ledger,
            answer: Ok(scan_answer::Held::plain(bytes)),
        };
        let (states, complete) = self.apply(now, call);
        R84Pass {
            pass: Pass {
                answer: parsed,
                complete,
                states,
            },
            request,
            answer,
        }
    }

    fn r84_cache(&self) -> scan_state::Cache {
        scan_state::Cache::load(&self.engine, HOST).expect("load checkpoint")
    }

    fn r84_ack(&self) -> Value {
        self.r84_cache().kind_state(self.kind)["settledLedger"].clone()
    }
}

fn r84_labs() -> (Lab, Lab, Vec<PathBuf>) {
    let mut ledger = Lab::new();
    ledger.messages = false;
    ledger.per_kind = true;
    let files = ledger.r84_settled_rollouts(R84_FILES);
    let mut today = ledger.beside();
    today.messages = false;
    today.per_kind = true;
    today.old_central = true;
    (ledger, today, files)
}

fn r84_same_store(ledger: &Lab, today: &Lab, now: i64, label: &str) {
    assert_eq!(
        ledger.hour_input(R84_SETTLED_HOUR),
        today.hour_input(R84_SETTLED_HOUR),
        "{label}: the settled hour"
    );
    assert_eq!(
        ledger.hour_input(FIRST_HOUR),
        today.hour_input(FIRST_HOUR),
        "{label}: the first hour"
    );
    assert_eq!(
        ledger.source(now)["state"],
        today.source(now)["state"],
        "{label}"
    );
    let (ledger, today) = (
        r84_prints(&ledger.r84_cache()),
        r84_prints(&today.r84_cache()),
    );
    let empty = serde_json::Map::new();
    let (ledger, today) = (
        ledger.as_object().unwrap_or(&empty),
        today.as_object().unwrap_or(&empty),
    );
    let differing: Vec<_> = ledger
        .keys()
        .chain(today.keys())
        .filter(|key| ledger.get(*key) != today.get(*key))
        .collect();
    assert!(
        differing.is_empty(),
        "{label}: {} of {} and {} prints differ apart from their checked slots, first {:?}",
        differing.len(),
        ledger.len(),
        today.len(),
        differing
            .iter()
            .take(2)
            .map(|key| (key, ledger.get(*key), today.get(*key)))
            .collect::<Vec<_>>()
    );
}

#[test]
fn r84_a_ledger_source_keeps_todays_store_while_the_wire_shrinks() {
    let now = at(R84_NOW);
    let (mut ledger, mut today, _) = r84_labs();
    let mut sizes = Vec::new();
    for step in 0..5 {
        let new = ledger.r84_pass(now + step * MINUTE, true);
        let old = today.r84_pass(now + step * MINUTE, true);
        assert!(new.pass.complete && old.pass.complete, "pass {step}");
        r84_same_store(&ledger, &today, now, &format!("pass {step}"));
        sizes.push((new.request, old.request, new.answer, old.answer));
    }
    println!(
        "r84 {R84_FILES} settled rollouts (ledger request, today request, ledger answer, today answer): {sizes:?}"
    );
    let last = &ledger.r84_pass(now + 6 * MINUTE, true);
    assert_eq!(
        last.pass.answer["kinds"]["codex"]["confirmedUnlisted"],
        true
    );
    assert!(
        last.pass.answer["kinds"]["codex"]["fingerprints"]
            .as_object()
            .expect("prints")
            .is_empty()
    );
    let (new_request, old_request, new_answer, old_answer) = sizes[4];
    assert!(new_request * 10 < old_request, "{sizes:?}");
    assert!(new_answer * 10 < old_answer, "{sizes:?}");
    assert_eq!(
        ledger.hour_input(R84_SETTLED_HOUR),
        u64::from(R84_FILES) * 10
    );
    let state = ledger.r84_cache().kind_state("codex");
    assert!(state.get("confirmedUnlisted").is_none());
    assert!(state.get("gone").is_none());
}

#[test]
fn r84_a_removed_settled_rollout_leaves_the_store_as_todays_absence_does() {
    let now = at(R84_NOW);
    let (mut ledger, mut today, files) = r84_labs();
    for step in 0..4 {
        ledger.r84_pass(now + step * MINUTE, true);
        today.r84_pass(now + step * MINUTE, true);
    }
    let held = ledger.r84_cache().fingerprints["codex"].len();
    std::fs::remove_file(&files[5]).expect("remove");
    let new = ledger.r84_pass(now + 5 * MINUTE, true);
    let old = today.r84_pass(now + 5 * MINUTE, true);
    assert!(new.pass.complete && old.pass.complete);
    let codex = &new.pass.answer["kinds"]["codex"];
    assert!(codex.get("gone").is_none(), "{codex}");
    assert_eq!(r84_tombstones(&new.pass.answer), 1, "{codex}");
    r84_same_store(&ledger, &today, now, "after the removal");
    assert_eq!(ledger.r84_cache().fingerprints["codex"].len(), held);

    for lab in [&ledger, &today] {
        std::fs::remove_dir_all(lab.ccs.path().join("analytics-records-v1"))
            .expect("lose the record index");
    }
    std::fs::remove_file(&files[6]).expect("remove");
    let settled_hour = ledger.hour_input(R84_SETTLED_HOUR);
    for step in 6..9 {
        let new = ledger.r84_pass(now + step * MINUTE, true);
        let old = today.r84_pass(now + step * MINUTE, true);
        let codex = &new.pass.answer["kinds"]["codex"];
        assert!(
            !new.pass.complete && !old.pass.complete,
            "pass {step}: the lost index held both removals, so both stay withheld: {codex}"
        );
        assert_eq!(codex["partial"], true, "pass {step}: {codex}");
        assert!(codex.get("gone").is_none(), "pass {step}: {codex}");
        assert_eq!(r84_tombstones(&new.pass.answer), 0, "pass {step}: {codex}");
        r84_same_store(
            &ledger,
            &today,
            now,
            "while a lost record index withholds the removals",
        );
        assert_eq!(ledger.hour_input(R84_SETTLED_HOUR), settled_hour);
        assert_eq!(ledger.r84_cache().fingerprints["codex"].len(), held);
    }

    let past_window = at(R84_SETTLED_HOUR) + 31 * DAY + HOUR;
    let mut gone = 0;
    let mut step = 0;
    loop {
        let new = ledger.r84_pass(past_window + step * MINUTE, true);
        let old = today.r84_pass(past_window + step * MINUTE, true);
        gone += new.pass.answer["kinds"]["codex"]["gone"]
            .as_array()
            .map_or(0, Vec::len);
        if new.pass.complete && old.pass.complete && gone > 0 {
            break;
        }
        step += 1;
        assert!(
            step < 3,
            "the removals land within three passes once their hours leave the window"
        );
    }
    assert_eq!(
        gone, 2,
        "the tombstone and the second removal are each sent once"
    );
    r84_same_store(
        &ledger,
        &today,
        past_window,
        "after the withheld removals leave the window",
    );
    assert_eq!(ledger.hour_input(R84_SETTLED_HOUR), settled_hour);
    assert_eq!(ledger.r84_cache().fingerprints["codex"].len(), held - 2);
}

fn r84_tombstones(answer: &Value) -> usize {
    answer["kinds"]["codex"]["fingerprints"]
        .as_object()
        .map_or(0, |prints| {
            prints
                .values()
                .filter(|print| {
                    print["head"]
                        .as_str()
                        .is_some_and(|head| head.starts_with("aac-gone-v1:"))
                })
                .count()
        })
}

fn let_the_prints_settle() {
    std::thread::sleep(std::time::Duration::from_millis(60));
}

fn change_time_body(tag: u32, hour: &str, grown: bool) -> String {
    let mut body = rollout_body(tag, hour, 10);
    if grown {
        body.push_str(&format!(
            "{}\n",
            json!({"type": "turn_context", "payload": {"model": "gpt-6.2-sol",
                "note": "this rollout has a longer tail than it had before"}})
        ));
    }
    body
}

fn change_time_rollout(day: &Path, clock: &str, tag: u32, hour: &str) -> PathBuf {
    std::fs::create_dir_all(day).expect("settled day");
    let path = day.join(format!(
        "rollout-2026-11-19T{clock}-{}.jsonl",
        session_id(tag)
    ));
    change_time_write(&path, tag, hour, false);
    path
}

fn change_time_packed(day: &Path, clock: &str, tag: u32, hour: &str) -> PathBuf {
    std::fs::create_dir_all(day).expect("settled day");
    let path = day.join(format!(
        "rollout-2026-11-19T{clock}-{}.jsonl.zst",
        session_id(tag)
    ));
    change_time_pack(&path, tag, hour, false);
    path
}

fn change_time_write(path: &Path, tag: u32, hour: &str, grown: bool) {
    std::fs::write(path, change_time_body(tag, hour, grown)).expect("rollout");
    change_time_old_mtime(path, hour);
}

fn change_time_pack(path: &Path, tag: u32, hour: &str, grown: bool) {
    let body =
        zstd::bulk::compress(change_time_body(tag, hour, grown).as_bytes(), 3).expect("compress");
    std::fs::write(path, body).expect("packed rollout");
    change_time_old_mtime(path, hour);
}

fn change_time_old_mtime(path: &Path, hour: &str) {
    std::fs::File::options()
        .write(true)
        .open(path)
        .expect("rollout file")
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_millis(at(hour) as u64))
        .expect("old mtime");
}

fn change_time_peeks(path: &Path, peeks: &std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    let seen = path.to_path_buf();
    let again = seen.clone();
    let tally = std::sync::Arc::clone(peeks);
    aac_usage::read::codex::seam::after_next_peek(&seen, move || {
        tally.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        change_time_peeks(&again, &tally);
    });
}

fn change_time_opens(path: &Path, opens: &std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    let seen = path.to_path_buf();
    let again = seen.clone();
    let tally = std::sync::Arc::clone(opens);
    aac_usage::read::codex::seam::before_next_body_open(&seen, move || {
        tally.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        change_time_opens(&again, &tally);
    });
}

struct ChangeTimeWatch {
    peeks: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    opens: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl ChangeTimeWatch {
    fn of(path: &Path) -> Self {
        let watch = ChangeTimeWatch {
            peeks: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            opens: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        };
        change_time_peeks(path, &watch.peeks);
        change_time_opens(path, &watch.opens);
        watch
    }

    fn counted(&self) -> (usize, usize) {
        (
            self.peeks.load(std::sync::atomic::Ordering::SeqCst),
            self.opens.load(std::sync::atomic::Ordering::SeqCst),
        )
    }
}

fn change_time_drop(prints: &mut Map<String, Value>, keys: &[String]) {
    for key in keys {
        if let Some(print) = prints.get_mut(key).and_then(Value::as_object_mut) {
            print.shift_remove("changeStamp");
        }
    }
}

#[test]
fn r84_a_settled_ledger_keeps_prints_without_a_change_time_unread() {
    let mut lab = Lab::new();
    lab.messages = false;
    let day = lab.home.path().join(".codex/sessions/2026/11/19");
    let kept_plain = change_time_rollout(&day, "10-00-00", 0x6000_0011, R84_SETTLED_HOUR);
    let kept_packed = change_time_packed(&day, "10-01-00", 0x6000_0012, R84_SETTLED_HOUR);
    let kept_stamped = change_time_rollout(&day, "10-02-00", 0x6000_0015, R84_SETTLED_HOUR);
    let grown_plain = change_time_rollout(&day, "10-03-00", 0x6000_0013, R84_SETTLED_HOUR);
    let grown_packed = change_time_packed(&day, "10-04-00", 0x6000_0014, R84_SETTLED_HOUR);
    let_the_prints_settle();
    let start = at(R84_NOW);
    assert!(lab.pass(start).complete, "the first pass completes");
    let first = r84_prints(&lab.r84_cache());
    let kept_plain_key = file_key(0x6000_0011);
    let kept_packed_key = file_key(0x6000_0012);
    let kept_stamped_key = file_key(0x6000_0015);
    let grown_plain_key = file_key(0x6000_0013);
    let grown_packed_key = file_key(0x6000_0014);
    for key in [
        &kept_plain_key,
        &kept_packed_key,
        &kept_stamped_key,
        &grown_plain_key,
        &grown_packed_key,
    ] {
        assert!(
            first[key]["changeStamp"].is_string(),
            "{key}: a log that settled before the pass is saved with its change time: {:?}",
            first[key]
        );
    }
    assert_eq!(
        lab.hour_input(R84_SETTLED_HOUR),
        50,
        "every rollout is counted once"
    );

    let without_change_time = [
        kept_plain_key.clone(),
        kept_packed_key.clone(),
        grown_plain_key.clone(),
        grown_packed_key.clone(),
    ];
    let mut old_ledger = first.clone();
    change_time_drop(
        old_ledger.as_object_mut().expect("prints object"),
        &without_change_time,
    );

    let kept_plain_watch = ChangeTimeWatch::of(&kept_plain);
    let kept_packed_watch = ChangeTimeWatch::of(&kept_packed);
    let kept_stamped_watch = ChangeTimeWatch::of(&kept_stamped);
    let grown_plain_watch = ChangeTimeWatch::of(&grown_plain);
    let grown_packed_watch = ChangeTimeWatch::of(&grown_packed);
    change_time_write(&grown_plain, 0x6000_0013, R84_SETTLED_HOUR, true);
    change_time_pack(&grown_packed, 0x6000_0014, R84_SETTLED_HOUR, true);
    let_the_prints_settle();
    let second_at = start + 10 * MINUTE;
    let (text, packed) = lab.packed_request(second_at, |prints| {
        change_time_drop(prints, &without_change_time)
    });
    let bytes = lab.scan_text(&text, aac_protocol::MAX_SCAN_FRAME_BYTES);
    assert!(
        lab.merge(second_at, packed, bytes).complete,
        "the second pass over a ledger from before the change time completes"
    );
    let second = r84_prints(&lab.r84_cache());
    assert_eq!(
        kept_plain_watch.counted(),
        (1, 0),
        "a log without a saved change time costs one look at its header and never its body: {:?}",
        second[&kept_plain_key]
    );
    assert_eq!(
        second[&kept_plain_key], old_ledger[&kept_plain_key],
        "its print stays as the old ledger has it"
    );
    assert_eq!(
        kept_packed_watch.counted(),
        (1, 0),
        "a log without a saved change time costs one look at its header and never its body: {:?}",
        second[&kept_packed_key]
    );
    assert_eq!(
        second[&kept_packed_key], old_ledger[&kept_packed_key],
        "the kept packed print stays as the old ledger has it"
    );
    assert_eq!(
        kept_stamped_watch.counted(),
        (0, 0),
        "a log with one is not looked at: {:?}",
        second[&kept_stamped_key]
    );
    assert_eq!(
        second[&kept_stamped_key], first[&kept_stamped_key],
        "its print stays as it was, change time and all"
    );
    for key in [&kept_plain_key, &kept_packed_key] {
        assert!(
            second[key].get("changeStamp").is_none(),
            "{key}: nothing hands a change time to a print the pass did not read: {:?}",
            second[key]
        );
    }
    assert_ne!(
        grown_plain_watch.counted(),
        (0, 0),
        "the grown plain log is looked at, so the counters are live"
    );
    assert_ne!(
        second[&grown_plain_key], old_ledger[&grown_plain_key],
        "and its print moves with it"
    );
    assert_ne!(
        grown_packed_watch.counted(),
        (0, 0),
        "the grown packed log is looked at too, so the packed counts mean something"
    );
    assert_ne!(
        second[&grown_packed_key], old_ledger[&grown_packed_key],
        "and its print moves with it"
    );
    for key in [&grown_plain_key, &grown_packed_key] {
        assert!(
            second[key]["changeStamp"].is_string(),
            "{key}: a log the pass reads is saved with its change time again: {:?}",
            second[key]
        );
    }
    assert_eq!(
        lab.hour_input(R84_SETTLED_HOUR),
        50,
        "the hour counts neither double nor lose what the pass re-read"
    );
}

#[test]
fn r84_an_old_agent_answering_a_ledger_request_falls_back_to_todays_request() {
    let now = at(R84_NOW);
    let (mut ledger, mut today, _) = r84_labs();
    for step in 0..4 {
        ledger.r84_pass(now + step * MINUTE, true);
        today.r84_pass(now + step * MINUTE, true);
    }
    assert!(ledger.r84_ack().is_object(), "the ledger is acknowledged");
    let old_agent = ledger.r84_pass(now + 4 * MINUTE, false);
    assert!(
        old_agent.pass.answer["kinds"]["codex"]
            .get("settledLedger")
            .is_none()
    );
    assert!(
        ledger.r84_ack().is_null(),
        "an old agent's answer clears the acknowledgement"
    );
    assert!(
        !old_agent.pass.complete,
        "the incompatible answer is applied as partial"
    );
    today.r84_pass(now + 4 * MINUTE, true);
    for hour in [R84_SETTLED_HOUR, FIRST_HOUR] {
        assert_eq!(ledger.hour_input(hour), today.hour_input(hour), "{hour}");
    }
    let next = ledger.r84_pass(now + 5 * MINUTE, false);
    let frame: Value = serde_json::from_str(
        ledger
            .scan_args(now + 6 * MINUTE)
            .expect("request")
            .text
            .get(),
    )
    .expect("request json");
    assert!(frame["fingerprints"]["_store"]["settledPacked"]["codex"].is_string());
    assert!(
        frame["fingerprints"]["_store"]["settledLedger"]["codex"]
            .get("sent")
            .is_none(),
        "without an acknowledgement the central asks in today's form"
    );
    assert!(next.pass.complete, "{}", next.pass.answer["kinds"]["codex"]);
    today.r84_pass(now + 5 * MINUTE, true);
    r84_same_store(&ledger, &today, now, "an old agent on today's request");
}

#[test]
fn r84_an_old_central_reads_the_store_a_ledger_central_wrote() {
    let now = at(R84_NOW);
    let (mut ledger, mut today, _) = r84_labs();
    for step in 0..4 {
        ledger.r84_pass(now + step * MINUTE, true);
        today.r84_pass(now + step * MINUTE, true);
    }
    assert!(ledger.r84_ack().is_object());
    ledger.old_central = true;
    for step in 4..6 {
        let rolled_back = ledger.r84_pass(now + step * MINUTE, true);
        today.r84_pass(now + step * MINUTE, true);
        assert!(rolled_back.pass.complete, "pass {step}");
        assert!(
            rolled_back.pass.answer["kinds"]["codex"]
                .get("settledLedger")
                .is_none()
        );
        r84_same_store(&ledger, &today, now, &format!("old central pass {step}"));
    }
    ledger.old_central = false;
    for step in 6..9 {
        let forward = ledger.r84_pass(now + step * MINUTE, true);
        today.r84_pass(now + step * MINUTE, true);
        assert!(forward.pass.complete, "pass {step}");
        r84_same_store(&ledger, &today, now, &format!("rolled forward pass {step}"));
    }
    assert!(ledger.r84_ack().is_object(), "the ledger is held again");
}

#[cfg(target_os = "linux")]
fn r84_peak_kib() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .expect("status")
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))
        .and_then(|rest| rest.split_whitespace().next()?.parse().ok())
        .expect("VmHWM")
}

#[cfg(target_os = "linux")]
fn r84_reset_peak() {
    crate::allocator::reclaim_after_pass();
    std::fs::write("/proc/self/clear_refs", "5").expect("reset the peak");
}

#[cfg(target_os = "linux")]
struct R84Measure {
    request: usize,
    request_kib: u64,
    answer: usize,
    scanner_kib: u64,
    apply_kib: u64,
    apply_phases: [u64; 5],
    apply_secs: f64,
}

#[cfg(target_os = "linux")]
impl std::fmt::Display for R84Measure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "request {} B (build peak {} KiB), answer {} B (in-process scanner peak {} KiB), apply peak {} KiB (load {}, change and save {}, report build {}, trim {}, ingest {}) in {:.2} s",
            self.request,
            self.request_kib,
            self.answer,
            self.scanner_kib,
            self.apply_kib,
            self.apply_phases[0],
            self.apply_phases[1],
            self.apply_phases[2],
            self.apply_phases[3],
            self.apply_phases[4],
            self.apply_secs
        )
    }
}

#[cfg(target_os = "linux")]
impl Lab {
    fn r84_phased(&mut self, now: i64, cap: usize) -> (R84Measure, bool, bool) {
        r84_reset_peak();
        let scan_args = self.scan_args(now).expect("request fits");
        let request_kib = r84_peak_kib();
        let text = scan_args.text.get().to_owned();
        r84_reset_peak();
        let bytes = self.scan_text(&text, cap);
        let scanner_kib = r84_peak_kib();
        let answer = bytes.len();
        let unlisted = serde_json::from_slice::<Value>(&bytes).expect("answer json")["kinds"]
            [self.kind]["confirmedUnlisted"]
            == true;
        let call = Call::Answered {
            packed: scan_args.packed,
            ledger: scan_args.ledger,
            answer: Ok(scan_answer::Held::plain(bytes)),
        };
        let started = std::time::Instant::now();
        r84_reset_peak();
        let mut checkpoint = Checkpoint::load(&self.engine, HOST).expect("load checkpoint");
        checkpoint.note_settled(&self.settled(now));
        let load_kib = r84_peak_kib();
        r84_reset_peak();
        let (states, remote) = self.apply_change(checkpoint, now, call);
        let change_kib = r84_peak_kib();
        r84_reset_peak();
        let mut report_kib = Vec::with_capacity(3);
        let complete = self.apply_report_marked(now, &states, remote, &mut || {
            report_kib.push(r84_peak_kib());
            r84_reset_peak();
        });
        report_kib.push(r84_peak_kib());
        let apply_phases = [
            load_kib,
            change_kib,
            report_kib[0],
            report_kib[1],
            report_kib[2],
        ];
        let measure = R84Measure {
            request: text.len(),
            request_kib,
            answer,
            scanner_kib,
            apply_kib: apply_phases.into_iter().max().unwrap_or(0),
            apply_phases,
            apply_secs: started.elapsed().as_secs_f64(),
        };
        (measure, complete, unlisted)
    }

    fn r84_measure(&mut self, now: i64, count: u32) -> R84Measure {
        let (measure, complete, _) = self.r84_phased(now, aac_protocol::MAX_SCAN_FRAME_BYTES);
        assert!(complete, "{count}");
        assert_eq!(self.hour_input(R84_SETTLED_HOUR), u64::from(count) * 10);
        measure
    }
}

const R1_SETTLED: u32 = 2_000;
const R1_BURST: u32 = 200;

#[derive(Debug)]
struct R1Seen {
    answer: usize,
    rows: usize,
    messages: usize,
    confirmations: usize,
    gone: usize,
    buried: usize,
    complete: bool,
}

impl Lab {
    fn r1_pass(&mut self, now: i64, cap: usize) -> (R1Seen, Value) {
        let pass = self.r84_pass_capped(now, true, cap);
        let codex = &pass.pass.answer["kinds"]["codex"];
        assert_ne!(
            codex["messagePageOnly"], true,
            "one message and no rows: {}",
            pass.answer
        );
        let confirmations = codex["fingerprints"].as_object().map_or(0, |prints| {
            prints
                .values()
                .filter(|print| print["settledConfirmed"] == true)
                .count()
        });
        let seen = R1Seen {
            answer: pass.answer,
            rows: pass.pass.answer["rows"].as_array().map_or(0, Vec::len),
            messages: pass.pass.answer["messages"].as_array().map_or(0, Vec::len),
            confirmations,
            gone: codex["gone"].as_array().map_or(0, Vec::len),
            buried: r84_tombstones(&pass.pass.answer),
            complete: pass.pass.complete,
        };
        (seen, pass.pass.answer)
    }

    fn r1_settle(&mut self, now: &mut i64, cap: usize, label: &str) -> (Vec<R1Seen>, Value) {
        let mut passes = Vec::new();
        loop {
            let (seen, answer) = self.r1_pass(*now, cap);
            *now += MINUTE;
            let complete = seen.complete;
            passes.push(seen);
            let held = self.old_central
                || serde_json::from_str::<Value>(
                    self.scan_args(*now).expect("request fits").text.get(),
                )
                .expect("request json")["fingerprints"]["_store"]["settledLedger"]["codex"]
                    .get("packed")
                    .is_none();
            if complete && held {
                return (passes, answer);
            }
            assert!(
                passes.len() < 12,
                "{label}: no complete answer in 12 passes: {passes:?}; last codex reading {}",
                answer["kinds"]["codex"]
                    .as_object()
                    .map(|reading| reading
                        .iter()
                        .filter(|(key, _)| key.as_str() != "fingerprints")
                        .map(|(key, value)| format!(
                            "{key}={}",
                            value.to_string().chars().take(200).collect::<String>()
                        ))
                        .collect::<Vec<_>>()
                        .join(" "))
                    .unwrap_or_default()
            );
        }
    }
}

fn r1_burst_beside_settled_converges(old_central: bool) {
    let label = if old_central {
        "old central"
    } else {
        "ledger central"
    };
    let mut lab = Lab::new();
    lab.per_kind = true;
    lab.old_central = old_central;
    let files = lab.r84_settled_rollouts(R1_SETTLED);
    let mut dry = lab.beside();
    dry.per_kind = true;
    dry.old_central = old_central;
    let mut now = at(R84_NOW);
    let frame = aac_protocol::MAX_SCAN_FRAME_BYTES;
    lab.r1_settle(&mut now, frame, label);
    let mut dry_now = now;
    dry.r1_settle(&mut dry_now, frame, label);
    lab.r83_burst_rollouts(R1_BURST);
    let gone = files[5].clone();
    std::fs::remove_file(&gone).expect("remove a settled rollout");
    let (burst_passes, _) = dry.r1_settle(&mut dry_now, frame, label);
    let burst = burst_passes
        .iter()
        .map(|pass| pass.answer)
        .max()
        .expect("dry burst pass");
    let (drained_passes, drained) = dry.r1_settle(&mut dry_now, frame, label);
    let drained_seen = drained_passes.last().expect("dry steady pass");
    let answer_len = |answer: &Value| serde_json::to_vec(answer).expect("answer").len();
    let steady = answer_len(&drained);
    let cap = if old_central {
        steady + 512
    } else {
        steady + burst.saturating_sub(steady) / 4
    };
    let (passes, _) = lab.r1_settle(&mut now, cap, label);
    let (after, last) = lab.r1_pass(now, cap);
    now += MINUTE;
    let summary: Vec<_> = passes
        .iter()
        .chain([&after])
        .map(|pass| {
            (
                pass.answer,
                pass.rows,
                pass.messages,
                pass.confirmations,
                pass.gone,
                pass.complete,
            )
        })
        .collect();
    println!(
        "{label}: steady {steady} B, burst {burst} B, cap {cap}, passes then the next scan (answer B, rows, messages, confirmations, gone, complete) {summary:?}"
    );
    assert!(after.complete && after.rows == 0, "{label}: {summary:?}");
    assert_eq!(
        (after.confirmations, after.gone),
        (drained_seen.confirmations, drained_seen.gone),
        "{label}: the scan after the burst matches a home that never paged: {summary:?}"
    );
    assert!(
        passes.len() > 1,
        "{label}: the burst needs more than one page: {summary:?}"
    );
    assert!(
        passes[..passes.len() - 1]
            .iter()
            .all(|pass| pass.rows > 1 && pass.messages > 1),
        "{label}: rows and messages keep flowing: {summary:?}"
    );
    assert_eq!(
        lab.hour_input(QUIET_HOUR),
        u64::from(R1_BURST) * 10,
        "{label}"
    );
    assert_eq!(
        lab.hour_input(QUIET_HOUR),
        dry.hour_input(QUIET_HOUR),
        "{label}"
    );
    assert_eq!(
        lab.hour_input(R84_SETTLED_HOUR),
        dry.hour_input(R84_SETTLED_HOUR),
        "{label}"
    );
    let codex = &last["kinds"]["codex"];
    let slot = (now - MINUTE) as u64 / aac_usage::collector::SETTLED_CHECK_MS;
    let keys = |lab: &Lab| -> Vec<String> {
        r84_prints(&lab.r84_cache())
            .as_object()
            .map(|prints| prints.keys().cloned().collect())
            .unwrap_or_default()
    };
    assert_eq!(
        keys(&lab),
        keys(&dry),
        "{label}: the stores hold the same files after the burst"
    );
    if old_central {
        assert_eq!(codex["partial"], Value::Null, "{label}: {codex}");
        let stale = lab
            .r84_cache()
            .fingerprints
            .get("codex")
            .expect("codex prints")
            .iter()
            .filter(|(_, print)| {
                print
                    .fields()
                    .settled_checked_slot
                    .is_some_and(|value| value.get() != slot.to_string())
            })
            .count();
        assert_eq!(
            stale, 0,
            "{label}: every confirmation advanced the checked slot"
        );
    } else {
        assert_eq!(codex["confirmedUnlisted"], true, "{label}: {codex}");
        assert_eq!(
            passes
                .iter()
                .map(|pass| pass.gone + pass.buried)
                .sum::<usize>(),
            1,
            "{label}: the removed rollout is sent once: {summary:?}"
        );
        let ack = lab.r84_ack();
        let index = lab.ccs.path().join("analytics-scan-index-v1");
        let checked =
            aac_usage::ledger::Store::open(&index, ack["id"].as_str().expect("id"), "codex")
                .expect("ledger store")
                .checked();
        let held = aac_usage::ledger::Buckets::from_wire(ack["held"].as_str().expect("held"))
            .expect("held");
        let behind = held
            .iter()
            .filter(|bucket| checked[*bucket] != slot)
            .count();
        assert_eq!(
            behind, 0,
            "{label}: every held bucket advanced to slot {slot}"
        );
    }
}

#[test]
fn r1_a_burst_beside_settled_confirmations_converges_under_the_ledger_central() {
    r1_burst_beside_settled_converges(false);
}

#[test]
fn r1_a_burst_beside_settled_confirmations_converges_under_an_old_central() {
    r1_burst_beside_settled_converges(true);
}

#[cfg(target_os = "linux")]
const R84_CENTRAL_PEAK_KIB: u64 = 335 << 10;

#[cfg(target_os = "linux")]
impl Lab {
    fn r84_real_size_sessions(&self, count: u32) {
        let sessions = self.home.path().join(".omp/agent/sessions");
        let hour = at(R84_SETTLED_HOUR);
        for index in 0..count {
            let (name, id, spread) = r84_real_session(index);
            let used = hour + ((spread >> 8) % 3_600_000) as i64;
            let usage = json!({"type":"message","timestamp":used,"message":{"role":"assistant",
                "model":"fixture-model","provider":"fixture-provider",
                "usage":{"input":10,"output":1,"cacheRead":0,"cacheWrite":0}}});
            let cwd = format!(
                "/home/fixture/projects/session-{index:06}/{}",
                "w".repeat((spread % 120) as usize)
            );
            let header = json!({"type":"session","id":id,"cwd":cwd});
            let path = sessions.join(name);
            std::fs::create_dir_all(path.parent().expect("session folder"))
                .expect("omp project folder");
            std::fs::write(&path, format!("{header}\n{usage}\n")).expect("omp session");
            let mtime = used as u64 + (spread >> 40) % 36_000_000;
            std::fs::File::options()
                .write(true)
                .open(&path)
                .expect("omp file")
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_millis(mtime))
                .expect("omp mtime");
        }
    }

    fn r84_packed_prints(&self) -> (f64, f64, usize) {
        let prints = r84_prints(&self.r84_cache());
        let prints = prints.as_object().expect("prints");
        let raw = Value::Object(prints.clone()).to_string().len();
        let packed = aac_usage::protocol::pack_settled(prints)
            .expect("pack")
            .len();
        let count = prints.len() as f64;
        (raw as f64 / count, packed as f64 / count, packed)
    }

    fn r84_fill(&mut self, now: &mut i64, cap: usize, label: &str) -> Vec<(R84Measure, bool)> {
        let mut passes = Vec::new();
        loop {
            let (measure, complete, unlisted) = self.r84_phased(*now, cap);
            *now += MINUTE;
            assert!(
                measure.request <= scan_state::REQUEST_BYTES,
                "{label}: request {} B",
                measure.request
            );
            passes.push((measure, complete));
            if complete && unlisted {
                let next: Value =
                    serde_json::from_str(self.scan_args(*now).expect("request fits").text.get())
                        .expect("request json");
                if next["fingerprints"]["_store"]["settledLedger"][self.kind]
                    .get("packed")
                    .is_none()
                {
                    return passes;
                }
            }
            assert!(passes.len() < 80, "{label}: {} passes", passes.len());
        }
    }
}

#[cfg(target_os = "linux")]
fn r84_real_session(index: u32) -> (String, String, u64) {
    let mut state = (u64::from(index) + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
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
        "-home-fixture-projects-session-{:04}/2026-11-19T10-{:02}-{:02}-{:03}Z_{id}.jsonl",
        index / 40,
        index / 60 % 60,
        index % 60,
        index % 1_000
    );
    (name, id, spread)
}

#[cfg(target_os = "linux")]
fn r84_real_size_check(count: u32) {
    let mut now = at(R84_NOW);
    let mut lab = Lab::new();
    lab.kind = "omp";
    lab.per_kind = true;
    lab.line_from_store = true;
    lab.r84_real_size_sessions(count);
    let first_contact = std::time::Instant::now();
    let seeded = lab.r84_fill(
        &mut now,
        aac_protocol::MAX_SCAN_FRAME_BYTES,
        &format!("{count} from first contact"),
    );
    let first_secs = first_contact.elapsed().as_secs_f64();
    let first_text: Vec<String> = seeded
        .iter()
        .map(|(pass, complete)| {
            format!(
                "({}, {}, {}, {:?}, {})",
                pass.request, pass.answer, pass.apply_kib, pass.apply_phases, complete
            )
        })
        .collect();
    println!(
        "r84 central {count} first contact: {} passes in {first_secs:.1} s, (request B, answer B, apply peak KiB, [load, change and save, report build, trim, ingest] KiB, complete) {}",
        seeded.len(),
        first_text.join(" ")
    );
    assert_eq!(
        lab.hour_input(R84_SETTLED_HOUR),
        u64::from(count) * 10,
        "{count}"
    );
    let (raw, packed, todays_packed) = lab.r84_packed_prints();
    assert!(
        (180.0..=200.0).contains(&packed),
        "{count}: prints pack to {packed:.1} B, not the live Store's ~190 B"
    );
    let old_agent_completed = lab.r84_pass(now, false).pass.complete;
    now += MINUTE;
    assert!(
        !old_agent_completed,
        "{count}: an old agent's answer is partial"
    );
    assert!(
        lab.r84_ack().is_null(),
        "{count}: the old agent's answer clears the acknowledgement"
    );
    let started = std::time::Instant::now();
    let refill = lab.r84_fill(
        &mut now,
        aac_protocol::MAX_SCAN_FRAME_BYTES,
        &format!("{count} after the acknowledgement is lost"),
    );
    let refill_secs = started.elapsed().as_secs_f64();
    assert_eq!(
        lab.hour_input(R84_SETTLED_HOUR),
        u64::from(count) * 10,
        "{count}"
    );
    let steady = lab.r84_measure(now, count);
    let on_disk = r84_folder_bytes(&lab.ccs.path().join("analytics-settled-ledger-v1"));
    let refill_text: Vec<String> = refill
        .iter()
        .map(|(pass, complete)| format!("[{pass}, complete {complete}]"))
        .collect();
    println!(
        "r84 central {count} real-size omp files ({raw:.0} B raw, {packed:.1} B packed per print), first contact fills the Store and the ledger in {} passes; today's settledPacked alone is {todays_packed} B against the {} B request cap; after the acknowledgement is lost the ledger refills in {} passes in {refill_secs:.1} s: {}; steady {steady}; ledger on disk {on_disk} B",
        seeded.len(),
        scan_state::REQUEST_BYTES,
        refill.len(),
        refill_text.join(" ")
    );
    assert!(steady.request < 16 * 1024, "{count}: {steady}");
    assert!(steady.answer < 16 * 1024, "{count}: {steady}");
    for measure in refill.iter().map(|(pass, _)| pass).chain([&steady]) {
        for peak in [measure.request_kib, measure.scanner_kib, measure.apply_kib] {
            assert!(peak <= R84_CENTRAL_PEAK_KIB, "{count}: {measure}");
        }
    }
}

#[cfg(target_os = "linux")]
fn r84_folder_bytes(path: &std::path::Path) -> u64 {
    std::fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => r84_folder_bytes(&entry.path()),
            _ => entry.metadata().map_or(0, |meta| meta.len()),
        })
        .sum()
}

#[cfg(target_os = "linux")]
fn r84_real_size_alone(test: &str, count: u32) {
    const CHILD: &str = "AAC_R84_REAL_SIZE_CHILD";
    if let Some(evidence) = std::env::var_os(CHILD) {
        r84_real_size_check(count);
        std::fs::write(evidence, b"passed").expect("record the completed real-size child");
        return;
    }
    super::isolated_child::run_alone(
        test,
        CHILD,
        super::isolated_child::Caps {
            cpu_seconds: 2_700,
            idle: std::time::Duration::from_secs(180),
            wall: std::time::Duration::from_secs(2_400),
        },
    );
}

#[cfg(target_os = "linux")]
#[test]
fn r84_settled_omp_at_67k_real_sizes_through_the_central() {
    r84_real_size_alone(
        concat!(
            module_path!(),
            "::r84_settled_omp_at_67k_real_sizes_through_the_central"
        ),
        67_500,
    );
}

#[test]
fn a_tool_without_a_complete_read_settles_by_the_clock_and_one_with_it_by_the_store() {
    let mut lab = Lab::new();
    lab.line_from_store = true;
    let now = at(R84_NOW);
    let by_clock = at("2026-12-01T10:00:00.000Z") as u64;
    assert_eq!(lab.settled(now + MINUTE)["codex"], by_clock);
    let first = lab.pass(now);
    assert!(first.complete, "{}", first.answer);
    assert_eq!(
        lab.settled(now + DAY)["codex"],
        by_clock,
        "a day without a complete read leaves the line where the last one put it"
    );
}
