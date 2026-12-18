#![cfg(test)]
use super::scan_state::Checkpoint;
use super::*;

const HOST: &str = "ubuntu";
const SETTLED_BEFORE: &str = "2026-11-20T00:00:00.000Z";
const NOW: &str = "2026-12-04T12:00:00.000Z";
const RECENT: &str = "2026-12-02T12:00:00.000Z";
const BEFORE_SETTLE: &str = "2026-11-10T12:00:00.000Z";
const REPLY_CAP: usize = 64 * 1024 * 1024;
const FRAME_UNDER_QUIET_SET: usize = 10_000;
const FRAME_OVER_QUIET_SET: usize = 20_000;
const MINUTE: i64 = 60_000;
const QUIET_SESSIONS: usize = 120;

fn at(text: &str) -> i64 {
    aac_store::contract::parse_iso(text).expect("fixture time") as i64
}

fn write_at(path: &Path, text: &str, mtime_ms: i64) {
    std::fs::create_dir_all(path.parent().expect("parent")).expect("session dir");
    std::fs::write(path, text).expect("session file");
    std::fs::File::options()
        .write(true)
        .open(path)
        .expect("open session")
        .set_modified(std::time::UNIX_EPOCH + Duration::from_millis(mtime_ms as u64))
        .expect("set mtime");
}

fn omp_line(when: &str, input: Option<u64>) -> String {
    let message = match input {
        Some(input) => json!({"role": "assistant", "model": "gpt-6.1-sol", "provider": "openai",
            "usage": {"input": input, "output": 10, "cacheRead": 0, "cacheWrite": 0}}),
        None => json!({"role": "user", "content": "a session that never called a model"}),
    };
    format!(
        "{}\n",
        json!({"type": "message", "timestamp": when, "message": message})
    )
}

fn session_id(tag: u32) -> String {
    format!("{tag:08x}-7777-4777-8777-000000000082")
}

struct Lab {
    home: tempfile::TempDir,
    ccs: tempfile::TempDir,
    _store: tempfile::TempDir,
    engine: Arc<aac_store::engine::Engine>,
    pricing: ResolverPricing,
    ingestor: Ingestor,
    kinds: Vec<String>,
}

struct Pass {
    answer: Value,
    complete: HashMap<String, bool>,
}

impl Lab {
    fn new(kinds: &[&str]) -> Self {
        let home = tempfile::tempdir().expect("home");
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
            kinds: kinds.iter().map(|kind| (*kind).to_owned()).collect(),
        }
    }

    fn omp_dir(&self) -> PathBuf {
        self.home.path().join(".omp/agent/sessions")
    }

    fn quiet_omp_sessions(&self, count: usize, mtime_ms: i64) {
        for n in 0..count {
            write_at(
                &self.omp_dir().join(format!(
                    "2026-11-10T{:02}-{:02}-00_quiet.jsonl",
                    10 + n / 60,
                    n % 60
                )),
                &omp_line("2026-11-10T12:00:00Z", None),
                mtime_ms,
            );
        }
    }

    fn codex_rollout_with_turns(&self, tag: u32, turns: u64) {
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
                json!({"timestamp": format!("2026-12-02T20:00:{turn:02}Z"), "type": "event_msg",
                    "payload": {"type": "token_count", "info": {"total_token_usage":
                        {"input_tokens": turn * 100, "output_tokens": turn}}}})
            ));
        }
        let path = self.home.path().join(format!(
            ".codex/sessions/2026/12/02/rollout-2026-12-02T20-00-00-{}.jsonl",
            session_id(tag)
        ));
        std::fs::create_dir_all(path.parent().expect("rollout dir")).expect("rollout dir");
        std::fs::write(path, body).expect("rollout");
        std::thread::sleep(Duration::from_millis(75));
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

    fn pass(&mut self, now: i64, cap: usize) -> Pass {
        let args = scan_request(&self.kinds, now - 31 * DAY, json!({}), false, None, true);
        let settled: HashMap<String, u64> = self
            .kinds
            .iter()
            .map(|kind| (kind.clone(), at(SETTLED_BEFORE) as u64))
            .collect();
        let mut checkpoint = Checkpoint::load(&self.engine, HOST).expect("load checkpoint");
        let requests = checkpoint
            .requests(&self.engine, HOST, args, &self.kinds, &settled, now)
            .expect("requests");
        assert_eq!(requests.batches, vec![self.kinds.clone()], "one batch");
        let scan_args = checkpoint
            .args(&self.engine, HOST, &requests, &self.kinds)
            .expect("args")
            .expect("the request fits");
        let request =
            aac_usage::protocol::parse_request(scan_args.text.get().as_bytes()).expect("request");
        let bytes = aac_usage::protocol::scan_persistent_bounded_bytes(
            request,
            self.home.path(),
            &self.env(),
            cap,
        );
        assert!(bytes.len() <= cap, "{} > {cap}", bytes.len());
        let answer: Value = serde_json::from_slice(&bytes).expect("answer json");
        let call = Call::Answered {
            packed: scan_args.packed,
            ledger: scan_args.ledger,
            answer: Ok(scan_answer::Held::plain(bytes)),
        };
        let mut states = Vec::new();
        let mut checkpoint = Checkpoint::load(&self.engine, HOST).expect("load checkpoint");
        let (applied, saved) = apply_calls(
            &mut checkpoint,
            &self.engine,
            HOST,
            (now, now - 31 * DAY),
            vec![(self.kinds.clone(), call)],
            &|_| (false, false),
            &self.pricing,
            &mut states,
        )
        .expect("apply calls");
        saved
            .expect("an answered call saves")
            .expect("saved checkpoint");
        let scanner_owned: HashSet<String> = self.kinds.iter().cloned().collect();
        let no_local = HashSet::new();
        let frame = ReportFrame {
            window_from_ms: now - 31 * DAY,
            now,
            local_complete: &no_local,
            scanner_owned: &scanner_owned,
        };
        let mut shaped = Shaped::default();
        let indices: Vec<usize> = (0..states.len()).collect();
        shaped.keep(
            &self.ingestor,
            Shaped::build(&frame, &states, indices, HashMap::new(), applied.remote),
        );
        let (typed, remember) = shaped.finish().expect("shaped live report");
        let complete = typed
            .iter()
            .map(|report| (report.tool.clone(), report.complete))
            .collect();
        let result = ingest_live_reports(&self.engine, typed).expect("ingest live report");
        assert!(result.refused.is_empty(), "{:?}", result.refused);
        self.ingestor.accept(remember, &result);
        Pass { answer, complete }
    }

    fn public_input(&self, tool: &str, now: i64) -> u64 {
        let range = aac_store::ops::call(
            &self.engine,
            "activityRange",
            &json!({"fromMs": now - 31 * DAY, "toMs": now + DAY, "byComputer": true}).to_string(),
        )
        .expect("activity range");
        let Some(index) = range["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .position(|name| name == tool)
        else {
            return 0;
        };
        range["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .filter(|row| row[2].as_u64() == Some(index as u64))
            .map(|row| row[5].as_u64().expect("input"))
            .sum()
    }

    fn held_prints(&self, tool: &str, now: i64) -> usize {
        let args = scan_request(
            &[tool.to_owned()],
            now - 31 * DAY,
            json!({}),
            false,
            None,
            false,
        );
        let mut checkpoint = Checkpoint::load(&self.engine, HOST).expect("load checkpoint");
        let requests = checkpoint
            .requests(
                &self.engine,
                HOST,
                args,
                &[tool.to_owned()],
                &HashMap::new(),
                now,
            )
            .expect("requests");
        let scan_args = checkpoint
            .args(&self.engine, HOST, &requests, &[tool.to_owned()])
            .expect("args")
            .expect("the request fits");
        let frame: Value = serde_json::from_str(scan_args.text.get()).expect("request json");
        frame["fingerprints"][tool].as_object().map_or(0, Map::len)
    }
}

fn messages(pass: &Pass) -> usize {
    pass.answer["messages"].as_array().map_or(0, Vec::len)
}

fn quiet_omp_beside_new_codex_turns(cap: usize) -> (Lab, Pass) {
    let now = at(NOW);
    let mut lab = Lab::new(&["omp", "codex"]);
    lab.quiet_omp_sessions(QUIET_SESSIONS, at(RECENT));
    let first = lab.pass(now, REPLY_CAP);
    assert_eq!(first.complete.get("omp"), Some(&true), "{}", first.answer);
    assert_eq!(lab.held_prints("omp", now), QUIET_SESSIONS);
    lab.codex_rollout_with_turns(0x8200_0001, 8);
    let pass = lab.pass(now + MINUTE, cap);
    (lab, pass)
}

#[test]
fn r82_quiet_omp_confirmations_make_room_for_waiting_codex_turns() {
    let now = at(NOW);
    let (lab, pass) = quiet_omp_beside_new_codex_turns(FRAME_UNDER_QUIET_SET);
    assert_ne!(
        pass.answer["kinds"]["codex"]["messagePageOnly"], true,
        "one turn per pass instead of the waiting turns: {}",
        pass.answer
    );
    assert_eq!(messages(&pass), 8, "{}", pass.answer);
    assert_eq!(pass.complete.get("codex"), Some(&true), "{}", pass.answer);
    assert_eq!(lab.public_input("codex", now), 800);
    assert_eq!(pass.answer["kinds"]["omp"]["partial"], true);
    assert_eq!(
        lab.held_prints("omp", now + MINUTE),
        QUIET_SESSIONS,
        "the central keeps the quiet prints a partial answer left out"
    );
}

#[test]
fn r82_quiet_omp_confirmations_stay_when_the_frame_holds_them_and_the_turns() {
    let now = at(NOW);
    let (lab, pass) = quiet_omp_beside_new_codex_turns(FRAME_OVER_QUIET_SET);
    assert_eq!(messages(&pass), 8, "{}", pass.answer);
    assert_eq!(pass.complete.get("codex"), Some(&true), "{}", pass.answer);
    assert_eq!(pass.complete.get("omp"), Some(&true), "{}", pass.answer);
    let confirmed = pass.answer["kinds"]["omp"]["fingerprints"]
        .as_object()
        .expect("omp prints");
    assert_eq!(confirmed.len(), QUIET_SESSIONS);
    assert!(
        confirmed
            .values()
            .all(|print| print == &json!({"settledConfirmed": true}))
    );
    assert_eq!(lab.public_input("codex", now), 800);
}

#[test]
fn r82_omp_past_its_answer_cliff_still_delivers_a_new_sessions_turns() {
    let now = at(NOW);
    let mut lab = Lab::new(&["omp"]);
    lab.quiet_omp_sessions(QUIET_SESSIONS, at(RECENT));
    assert_eq!(lab.pass(now, REPLY_CAP).complete.get("omp"), Some(&true));
    let active: String = (1..=6)
        .map(|turn| omp_line(&format!("2026-12-02T15:00:{turn:02}Z"), Some(100)))
        .collect();
    write_at(
        &lab.omp_dir().join("2026-12-02T15-00-00_active.jsonl"),
        &active,
        at(RECENT) + MINUTE,
    );
    let pass = lab.pass(now + MINUTE, FRAME_UNDER_QUIET_SET);
    assert_ne!(
        pass.answer["kinds"]["omp"]["messagePageOnly"], true,
        "{}",
        pass.answer
    );
    assert_eq!(messages(&pass), 6, "{}", pass.answer);
    assert_eq!(lab.public_input("omp", now), 600);
    assert_eq!(lab.held_prints("omp", now + MINUTE), QUIET_SESSIONS + 1);
}

fn omp_sessions_written_at(mtime_ms: i64) -> (Lab, Pass) {
    let now = at(NOW);
    let mut lab = Lab::new(&["omp"]);
    lab.quiet_omp_sessions(30, mtime_ms);
    write_at(
        &lab.omp_dir().join("2026-12-02T12-00-00_used.jsonl"),
        &omp_line("2026-12-02T12:00:00Z", Some(200)),
        at(RECENT),
    );
    assert_eq!(lab.pass(now, REPLY_CAP).complete.get("omp"), Some(&true));
    let pass = lab.pass(now + MINUTE, 8_000);
    (lab, pass)
}

#[test]
fn r82_settled_omp_sessions_finish_an_overflowing_pass_like_unsettled_ones() {
    let now = at(NOW);
    for (label, mtime, settled) in [
        ("day 13, unsettled", at(RECENT), 0),
        ("day 15, settled", at(BEFORE_SETTLE), 30),
    ] {
        let (lab, pass) = omp_sessions_written_at(mtime);
        assert_eq!(
            pass.complete.get("omp"),
            Some(&true),
            "{label}: {}",
            pass.answer
        );
        let prints = pass.answer["kinds"]["omp"]["fingerprints"]
            .as_object()
            .expect("omp prints");
        assert_eq!(prints.len(), 31, "{label}");
        assert!(
            prints
                .values()
                .all(|print| print["settledConfirmed"] == true),
            "{label}: every unchanged session confirms compactly: {}",
            pass.answer
        );
        assert_eq!(
            prints
                .values()
                .filter(|print| print["settledCheckedSlot"].is_u64())
                .count(),
            settled,
            "{label}"
        );
        assert_eq!(lab.public_input("omp", now), 200, "{label}");
        assert_eq!(lab.held_prints("omp", now + MINUTE), 31, "{label}");
    }
}
