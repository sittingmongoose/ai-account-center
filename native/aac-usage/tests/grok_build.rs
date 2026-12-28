use aac_usage::discover::Env;
use aac_usage::protocol::{self, Request};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

const WORK: &str = if cfg!(windows) {
    r"C:\Users\u\work"
} else {
    "/home/u/work"
};
const AT: &str = "2026-12-04T18:11:34.495053052+00:00";
const LATER: &str = "2026-12-04T19:05:00.000000001+00:00";
const PARENT: &str = "78eef469-7f05-41ae-a0c8-8289db557342";
const FORK: &str = "5b79a1ec-6c7a-4f6a-bd1c-325403eef94a";

#[cfg(unix)]
struct Denied {
    path: PathBuf,
    mode: u32,
}

#[cfg(unix)]
impl Denied {
    fn arrange(path: &Path, mode: u32, still_open: impl Fn() -> bool) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let before = fs::metadata(path).expect("the path to deny").permissions().mode() & 0o7777;
        let guard = Denied {
            path: path.to_path_buf(),
            mode: before,
        };
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("deny the path");
        assert!(
            !still_open(),
            "cannot arrange a denial on {}: this runner reads it anyway; run the tests unprivileged",
            path.display()
        );
        guard
    }

    fn read(file: &Path) -> Self {
        Self::arrange(file, 0o000, || fs::read(file).is_ok())
    }
}

#[cfg(unix)]
impl Drop for Denied {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&self.path, fs::Permissions::from_mode(self.mode));
    }
}

#[cfg(unix)]
#[test]
fn unix_permissions_a_denial_that_cannot_be_arranged_fails_loudly_and_every_denial_is_undone_on_panic() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("usage.json");
    fs::write(&file, "{}").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
    let mode = || fs::metadata(&file).unwrap().permissions().mode() & 0o7777;
    let setup = std::panic::catch_unwind(|| Denied::arrange(&file, 0o000, || true));
    let message = setup
        .err()
        .and_then(|panic| panic.downcast_ref::<String>().cloned())
        .expect("a setup that cannot deny the read fails loudly");
    assert!(message.contains("cannot arrange a denial"), "{message}");
    assert_eq!(mode(), 0o640, "the failed setup put the mode back");
    let failing = std::panic::catch_unwind(|| {
        let _denied = Denied::arrange(&file, 0o000, || false);
        assert_eq!(mode(), 0o000);
        panic!("an assertion fails while the file is denied");
    });
    assert!(failing.is_err());
    assert_eq!(mode(), 0o640, "the panic put the mode back");
}

fn env(home: &Path) -> Env {
    Env::from([
        ("HOME".to_string(), home.to_string_lossy().into_owned()),
        ("PATH".to_string(), String::new()),
    ])
}

fn ask(kinds: &[&str], fingerprints: Option<&Value>) -> Request {
    let mut body = json!({"kinds": kinds, "minDateMs": 1_790_000_000_000u64, "deadlineMs": 60_000,
        "messages": true, "cwd": true});
    if let Some(prior) = fingerprints {
        let mut map = serde_json::Map::new();
        for kind in kinds {
            map.insert(kind.to_string(), prior["kinds"][kind]["fingerprints"].clone());
        }
        body["fingerprints"] = Value::Object(map);
    }
    protocol::parse_request(body.to_string().as_bytes()).unwrap()
}

fn scan(home: &Path, kinds: &[&str]) -> Value {
    protocol::scan(&ask(kinds, None), home, &env(home))
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn counts(input: u64, output: u64, read: u64, write: u64) -> Value {
    json!({"inputTokens": input, "outputTokens": output, "cachedReadTokens": read,
        "cacheCreationTokens": write, "reasoningTokens": 0, "totalTokens": input + output, "modelCalls": 1})
}

fn turn(number: u64, id: &str, at: &str, models: &[(&str, Value)]) -> Value {
    let mut row = counts(0, 0, 0, 0);
    let mut usage = serde_json::Map::new();
    for (model, value) in models {
        for key in [
            "inputTokens",
            "outputTokens",
            "cachedReadTokens",
            "cacheCreationTokens",
            "totalTokens",
        ] {
            row[key] = json!(row[key].as_u64().unwrap() + value[key].as_u64().unwrap_or(0));
        }
        usage.insert(model.to_string(), value.clone());
    }
    row["turnNumber"] = json!(number);
    row["turnId"] = json!(id);
    row["endedAt"] = json!(at);
    row["turnCount"] = json!(1);
    if let Some((model, _)) = models.first() {
        row["primaryModelId"] = json!(model);
    }
    row["modelUsage"] = Value::Object(usage);
    row
}

fn usage_file(session: &str, turns: &[Value]) -> String {
    json!({"sessionId": session, "updatedAt": AT, "session": counts(0, 0, 0, 0), "turns": turns}).to_string()
}

fn host_session(grok: &Path, id: &str, turns: &[Value]) -> PathBuf {
    let dir = grok.join("agent-host/sessions").join(id);
    write(&dir.join("usage.json"), &usage_file(id, turns));
    write(
        &dir.join("meta.json"),
        &json!({"schemaVersion": 1, "sessionId": id, "origin": "host-native", "createdAtMs": 1_796_407_893_786u64,
            "updatedAtMs": 1_796_407_894_511u64, "title": "t", "isArchived": false,
            "workspacePaths": [WORK]})
        .to_string(),
    );
    write(&dir.join("grok-session-model"), "grok-4.6");
    dir
}

fn rows<'a>(answer: &'a Value, kind: &str) -> Vec<&'a Value> {
    answer["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .filter(|row| row["k"].as_str() == Some(kind))
        .collect()
}

fn messages<'a>(answer: &'a Value, kind: &str) -> Vec<&'a Value> {
    answer["messages"]
        .as_array()
        .map(|list| list.iter().filter(|m| m["k"].as_str() == Some(kind)).collect())
        .unwrap_or_default()
}

fn sums(answer: &Value, kind: &str) -> [u64; 4] {
    let mut out = [0; 4];
    for row in rows(answer, kind) {
        for (i, key) in ["i", "o", "cr", "cw"].iter().enumerate() {
            out[i] += row[*key].as_u64().unwrap();
        }
    }
    out
}

fn cost(answer: &Value, kind: &str) -> f64 {
    rows(answer, kind).iter().map(|row| row["c"].as_f64().unwrap()).sum()
}

fn cursor_store(home: &Path) {
    let db = home.join(".cursor/projects/home-u-work/sdk-agent-store/a1b2c3/index.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let connection = Connection::open(&db).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE agents (agent_id TEXT PRIMARY KEY, workspace_ref TEXT, status TEXT, name TEXT,
               metadata_json TEXT, created_at TEXT, updated_at TEXT);
             CREATE TABLE runs (run_id TEXT PRIMARY KEY, request_id TEXT, agent_id TEXT, turn_number INTEGER,
               status TEXT, model TEXT, model_params_json TEXT, usage_json TEXT, usage_ref TEXT, error_code TEXT,
               created_at TEXT, started_at TEXT, finished_at TEXT, cancelled_at TEXT, expired_at TEXT);
             CREATE TABLE run_events (run_id TEXT, payload TEXT);
             INSERT INTO agents VALUES ('agent-1', '/home/u/work', 'idle', 'n', '{}',
               '2026-12-04T10:00:00Z', '2026-12-04T10:00:00Z');
             INSERT INTO runs (run_id, request_id, agent_id, turn_number, status, model, usage_json,
               created_at, started_at, finished_at) VALUES ('run-1', 'req-1', 'agent-1', 1, 'finished',
               'claude-opus-5-5', '{\"inputTokens\":900,\"outputTokens\":40,\"cacheReadTokens\":600,\"cacheWriteTokens\":0,\"totalTokens\":940}',
               '2026-12-04T10:00:00Z', '2026-12-04T10:00:00Z', '2026-12-04T10:00:05Z');",
        )
        .unwrap();
}

fn old_cursor_cli_chats(home: &Path) {
    write(&home.join(".cursor/chats/abc/def/store.db"), "not a usage store");
    write(&home.join(".config/cursor/auth.json"), "{}");
}

#[test]
fn a_grok_only_computer_counts_each_turn_with_its_model_tokens_and_hour() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    host_session(
        &h.join(".grok"),
        PARENT,
        &[
            turn(1, "t-1", AT, &[("grok-4.6", counts(1200, 30, 1000, 0))]),
            turn(2, "t-2", LATER, &[("grok-code-fast-1", counts(500, 70, 0, 0))]),
        ],
    );
    let answer = scan(h, &["grok"]);
    assert_eq!(answer["kinds"]["grok"]["state"], "ok", "{}", answer["kinds"]);
    let grok = rows(&answer, "grok");
    assert_eq!(grok.len(), 2, "{grok:?}");
    let first = grok.iter().find(|row| row["m"] == "grok-4.6").expect("grok-4.6 row");
    assert_eq!(first["h"], "2026-12-04 18:00");
    assert_eq!((first["i"].as_u64(), first["o"].as_u64()), (Some(200), Some(30)));
    assert_eq!((first["cr"].as_u64(), first["cw"].as_u64()), (Some(1000), Some(0)));
    let second = grok
        .iter()
        .find(|row| row["m"] == "grok-code-fast-1")
        .expect("second model");
    assert_eq!(second["h"], "2026-12-04 19:00");
    assert_eq!(second["i"], 500);
    assert!(
        grok.iter().all(|row| row.get("p").is_none()),
        "no invented provider: {grok:?}"
    );
    assert_eq!(messages(&answer, "grok").len(), 2);
    let session = answer["sessions"].as_object().expect("sessions");
    assert!(
        session.values().any(|entry| entry["cwd"]["path"] == WORK),
        "the session's folder comes from meta.json: {session:?}"
    );
}

#[test]
fn a_turn_on_several_models_is_a_row_per_model() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    host_session(
        &h.join(".grok"),
        PARENT,
        &[turn(
            1,
            "t-1",
            AT,
            &[
                ("grok-4.6", counts(1000, 10, 0, 0)),
                ("grok-code-fast-1", counts(300, 20, 100, 0)),
            ],
        )],
    );
    let answer = scan(h, &["grok"]);
    let models: HashSet<&str> = rows(&answer, "grok")
        .iter()
        .filter_map(|row| row["m"].as_str())
        .collect();
    assert_eq!(models, HashSet::from(["grok-4.6", "grok-code-fast-1"]));
    assert_eq!(sums(&answer, "grok"), [1200, 30, 100, 0]);
}

#[test]
fn a_stamped_complete_cost_is_kept_and_a_partial_one_is_left_to_pricing() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let mut stamped = counts(1200, 30, 1000, 0);
    stamped["costUsdTicks"] = json!(126_890_500u64);
    let mut partial = counts(100, 10, 0, 0);
    partial["costUsdTicks"] = json!(50_000_000u64);
    partial["costIsPartial"] = json!(true);
    let mut on_turn = turn(3, "t-3", AT, &[("grok-4.6", counts(10, 1, 0, 0))]);
    on_turn["costUsdTicks"] = json!(10_000_000u64);
    host_session(
        &h.join(".grok"),
        PARENT,
        &[
            turn(1, "t-1", AT, &[("grok-4.6", stamped)]),
            turn(2, "t-2", LATER, &[("grok-code-fast-1", partial)]),
            on_turn,
        ],
    );
    let answer = scan(h, &["grok"]);
    let total = cost(&answer, "grok");
    assert!(
        (total - 0.013_689_05).abs() < 1e-9,
        "only complete costs count: {total}"
    );
    let partial_row = rows(&answer, "grok")
        .into_iter()
        .find(|row| row["m"] == "grok-code-fast-1")
        .unwrap();
    assert_eq!(partial_row["c"].as_f64(), Some(0.0), "a partial cost is never a bill");
}

#[test]
fn a_fork_counts_only_its_own_turns_and_follows_its_parent() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let grok = h.join(".grok");
    let copied = turn(1, "t-1", AT, &[("grok-4.6", counts(1200, 30, 1000, 0))]);
    host_session(&grok, PARENT, std::slice::from_ref(&copied));
    let fork = host_session(
        &grok,
        FORK,
        &[
            copied.clone(),
            turn(2, "t-fork", LATER, &[("grok-4.6", counts(400, 40, 0, 0))]),
        ],
    );
    write(&fork.join("grok-fork"), PARENT);
    let answer = scan(h, &["grok"]);
    assert_eq!(sums(&answer, "grok"), [600, 70, 1000, 0], "{:?}", rows(&answer, "grok"));
    let keys: Vec<&str> = messages(&answer, "grok")
        .iter()
        .filter_map(|m| m["key"].as_str())
        .collect();
    assert_eq!(keys.len(), 2, "one message per turn: {keys:?}");

    let unchanged = protocol::scan(&ask(&["grok"], Some(&answer)), h, &env(h));
    assert!(
        rows(&unchanged, "grok").is_empty(),
        "unchanged files are not sent again"
    );

    fs::remove_dir_all(grok.join("agent-host/sessions").join(PARENT)).unwrap();
    let orphan = protocol::scan(&ask(&["grok"], Some(&answer)), h, &env(h));
    assert_eq!(
        sums(&orphan, "grok"),
        [600, 70, 1000, 0],
        "with its parent gone the fork's copy is the only record of the turn"
    );
}

#[test]
fn unfinished_turns_without_tokens_are_not_usage_and_malformed_ones_are_unread() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let mut unfinished = counts(0, 0, 0, 0);
    unfinished["turnNumber"] = json!(2);
    unfinished["turnId"] = json!("unfinished:7d6438c9");
    unfinished["endedAt"] = json!(LATER);
    host_session(
        &h.join(".grok"),
        PARENT,
        &[turn(1, "t-1", AT, &[("grok-4.6", counts(100, 10, 0, 0))]), unfinished],
    );
    let clean = scan(h, &["grok"]);
    assert_eq!(rows(&clean, "grok").len(), 1);
    assert_ne!(clean["kinds"]["grok"]["partial"], true, "{}", clean["kinds"]["grok"]);

    let mut undated = turn(3, "t-3", AT, &[("grok-4.6", counts(5, 5, 0, 0))]);
    undated.as_object_mut().unwrap().remove("endedAt");
    let mut negative = turn(4, "t-4", AT, &[("grok-4.6", counts(5, 5, 0, 0))]);
    negative["modelUsage"]["grok-4.6"]["outputTokens"] = json!(-3);
    host_session(
        &h.join(".grok"),
        FORK,
        &[
            turn(1, "t-ok", AT, &[("grok-4.6", counts(7, 7, 0, 0))]),
            undated,
            negative,
        ],
    );
    let marked = scan(h, &["grok"]);
    assert_eq!(sums(&marked, "grok"), [107, 17, 0, 0], "bad rows are never guessed");
    assert_eq!(marked["kinds"]["grok"]["partial"], true, "{}", marked["kinds"]["grok"]);
}

#[test]
fn a_computer_without_grok_build_reports_it_not_installed() {
    let home = tempfile::tempdir().unwrap();
    let answer = scan(home.path(), &["grok"]);
    assert_eq!(answer["kinds"]["grok"]["state"], "not_installed");
    assert!(rows(&answer, "grok").is_empty());
}

#[test]
fn a_signed_out_grok_home_has_no_usage_and_no_invented_zero_rows() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    write(&h.join(".grok/agent_id"), "00000000-0000-0000-0000-000000000000");
    let answer = scan(h, &["grok"]);
    assert_eq!(answer["kinds"]["grok"]["state"], "ok");
    assert!(rows(&answer, "grok").is_empty());
}

#[cfg(unix)]
#[test]
fn unix_permissions_a_locked_usage_file_is_a_read_failure_not_zero_usage() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let dir = host_session(
        &h.join(".grok"),
        PARENT,
        &[turn(1, "t-1", AT, &[("grok-4.6", counts(100, 10, 0, 0))])],
    );
    host_session(
        &h.join(".grok"),
        FORK,
        &[turn(1, "t-2", AT, &[("grok-4.6", counts(1, 1, 0, 0))])],
    );
    let denied = Denied::read(&dir.join("usage.json"));
    let answer = scan(h, &["grok"]);
    drop(denied);
    assert_eq!(sums(&answer, "grok"), [1, 1, 0, 0]);
    assert_eq!(answer["kinds"]["grok"]["partial"], true, "{}", answer["kinds"]["grok"]);
}

#[test]
fn the_shell_route_and_grok_home_are_read_too() {
    let home = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let h = home.path();
    let elsewhere = other.path().join("grok-home");
    write(
        &elsewhere
            .join("sessions/%2Fhome%2Fu%2Fwork")
            .join(PARENT)
            .join("usage.json"),
        &usage_file(PARENT, &[turn(1, "t-1", AT, &[("grok-4.6", counts(50, 5, 0, 0))])]),
    );
    host_session(
        &elsewhere,
        FORK,
        &[turn(1, "t-2", AT, &[("grok-4.6", counts(60, 6, 0, 0))])],
    );
    host_session(
        &h.join(".grok"),
        "ignored",
        &[turn(1, "t-3", AT, &[("grok-4.6", counts(9, 9, 0, 0))])],
    );
    let with_env = Env::from([
        ("HOME".to_string(), h.to_string_lossy().into_owned()),
        ("PATH".to_string(), String::new()),
        ("GROK_HOME".to_string(), elsewhere.to_string_lossy().into_owned()),
    ]);
    let answer = protocol::scan(&ask(&["grok"], None), h, &with_env);
    assert_eq!(sums(&answer, "grok"), [110, 11, 0, 0]);
}

#[test]
fn a_switched_computer_counts_cursor_runs_and_grok_turns_once_each_under_their_own_tool() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    cursor_store(h);
    old_cursor_cli_chats(h);
    host_session(
        &h.join(".grok"),
        PARENT,
        &[turn(1, "t-1", AT, &[("grok-4.6", counts(1200, 30, 1000, 0))])],
    );
    let answer = scan(h, &["cursor", "grok"]);
    assert_eq!(answer["kinds"]["cursor"]["state"], "ok", "{}", answer["kinds"]);
    assert_eq!(answer["kinds"]["grok"]["state"], "ok");
    assert_eq!(sums(&answer, "cursor"), [300, 40, 600, 0]);
    assert_eq!(sums(&answer, "grok"), [200, 30, 1000, 0]);
    assert!(rows(&answer, "cursor").iter().all(|row| row["m"] != "grok-4.6"));
    assert!(rows(&answer, "grok").iter().all(|row| row["m"] != "claude-opus-5-5"));
}

#[test]
fn a_cursor_only_computer_is_unchanged_by_the_grok_reader() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    cursor_store(h);
    old_cursor_cli_chats(h);
    let alone = scan(h, &["cursor"]);
    let both = scan(h, &["cursor", "grok"]);
    assert_eq!(sums(&alone, "cursor"), sums(&both, "cursor"));
    assert_eq!(sums(&alone, "cursor"), [300, 40, 600, 0]);
    assert_eq!(both["kinds"]["grok"]["state"], "not_installed");
}

#[test]
fn presence_lists_grok_build_once_as_a_reader_kind() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    host_session(
        &h.join(".grok"),
        PARENT,
        &[turn(1, "t-1", AT, &[("grok-4.6", counts(1, 1, 0, 0))])],
    );
    let body = json!({"kinds": ["grok"], "minDateMs": 1_790_000_000_000u64, "deadlineMs": 60_000, "presence": true});
    let answer = protocol::scan(
        &protocol::parse_request(body.to_string().as_bytes()).unwrap(),
        h,
        &env(h),
    );
    let tools = answer["discovery"]["tools"].as_object().cloned().unwrap_or_default();
    assert!(
        !tools.contains_key("grok"),
        "grok is a reader kind, not an unmeasured tool: {tools:?}"
    );
    assert!(
        answer["discovery"]["kinds"]["grok"].is_object(),
        "{}",
        answer["discovery"]
    );
}

#[test]
fn the_protocol_lists_grok_and_still_answers_a_request_without_it() {
    assert!(protocol::KINDS.contains(&"grok"));
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    host_session(
        &h.join(".grok"),
        PARENT,
        &[turn(1, "t-1", AT, &[("grok-4.6", counts(1, 1, 0, 0))])],
    );
    let older = scan(h, &["cursor", "devin"]);
    assert!(
        older["kinds"].get("grok").is_none(),
        "a kind not asked for is not answered"
    );
    assert!(rows(&older, "grok").is_empty());
}

const SIBLING: &str = "9c0d6e1f-2a3b-4c5d-8e9f-0a1b2c3d4e5f";

#[test]
fn two_surviving_forks_of_a_gone_parent_count_a_copied_turn_once_across_rescans() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let grok = h.join(".grok");
    let copied = turn(1, "t-1", AT, &[("grok-4.6", counts(1200, 30, 1000, 0))]);
    let first = host_session(
        &grok,
        FORK,
        &[
            copied.clone(),
            turn(2, "t-a", LATER, &[("grok-4.6", counts(400, 40, 0, 0))]),
        ],
    );
    write(&first.join("grok-fork"), PARENT);
    let second = host_session(
        &grok,
        SIBLING,
        &[
            copied.clone(),
            turn(2, "t-b", LATER, &[("grok-4.6", counts(70, 7, 0, 0))]),
        ],
    );
    write(&second.join("grok-fork"), PARENT);
    let answer = scan(h, &["grok"]);
    assert_eq!(
        sums(&answer, "grok"),
        [670, 77, 1000, 0],
        "the copied turn has one owner: {:?}",
        rows(&answer, "grok")
    );
    assert_eq!(messages(&answer, "grok").len(), 3, "one message per turn");

    let unchanged = protocol::scan(&ask(&["grok"], Some(&answer)), h, &env(h));
    assert!(rows(&unchanged, "grok").is_empty(), "nothing is sent again");

    fs::remove_dir_all(&first).unwrap();
    let rescan = protocol::scan(&ask(&["grok"], Some(&answer)), h, &env(h));
    assert_eq!(
        sums(&rescan, "grok"),
        [270, 37, 1000, 0],
        "the surviving fork now owns the copied turn"
    );
}

#[test]
fn a_turn_flagged_incomplete_keeps_its_counters_and_reads_partial_until_rewritten_complete() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let grok = h.join(".grok");
    let mut on_turn = turn(1, "t-1", AT, &[("grok-4.6", counts(100, 10, 0, 0))]);
    on_turn["usageIsIncomplete"] = json!(true);
    host_session(&grok, PARENT, &[on_turn]);
    let mut on_model = turn(1, "t-2", AT, &[("grok-4.6", counts(50, 5, 0, 0))]);
    on_model["modelUsage"]["grok-4.6"]["usageIsIncomplete"] = json!(true);
    host_session(&grok, FORK, &[on_model]);
    let answer = scan(h, &["grok"]);
    assert_eq!(sums(&answer, "grok"), [150, 15, 0, 0], "observed counters are kept");
    assert_eq!(
        answer["kinds"]["grok"]["partial"], true,
        "incomplete usage is a partial result: {}",
        answer["kinds"]["grok"]
    );

    host_session(
        &grok,
        PARENT,
        &[turn(1, "t-1", AT, &[("grok-4.6", counts(120, 12, 0, 0))])],
    );
    host_session(&grok, FORK, &[turn(1, "t-2", AT, &[("grok-4.6", counts(60, 6, 0, 0))])]);
    let rewritten = protocol::scan(&ask(&["grok"], Some(&answer)), h, &env(h));
    assert_eq!(sums(&rewritten, "grok"), [180, 18, 0, 0]);
    assert_ne!(
        rewritten["kinds"]["grok"]["partial"], true,
        "a complete rewrite clears it: {}",
        rewritten["kinds"]["grok"]
    );
}

#[test]
fn a_complete_turn_stamp_on_several_models_is_kept_once_with_the_split_left_unknown() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let mut both = turn(
        1,
        "t-1",
        AT,
        &[
            ("grok-4.6", counts(1000, 10, 0, 0)),
            ("grok-code-fast-1", counts(300, 20, 100, 0)),
        ],
    );
    both["costUsdTicks"] = json!(100_000_000u64);
    host_session(&h.join(".grok"), PARENT, &[both]);
    let answer = scan(h, &["grok"]);
    let total = cost(&answer, "grok");
    assert!(
        (total - 0.01).abs() < 1e-12,
        "the turn's USD 0.01 is kept once: {total}"
    );
    assert_eq!(sums(&answer, "grok"), [1200, 30, 100, 0]);
    let priced: Vec<&Value> = rows(&answer, "grok")
        .into_iter()
        .filter(|row| row["c"].as_f64().unwrap_or(0.0) > 0.0)
        .collect();
    assert_eq!(priced.len(), 1, "the stamp is not split between the models");
    assert_eq!(priced[0]["m"], aac_usage::read::grok::UNALLOCATED_MODEL);
    assert_eq!(
        (
            priced[0]["i"].as_u64(),
            priced[0]["o"].as_u64(),
            priced[0]["n"].as_u64()
        ),
        (Some(0), Some(0), Some(0)),
        "the unallocated spend carries no tokens and no event"
    );
    assert!(
        rows(&answer, "grok").iter().all(|row| row["costBasis"] == "stamped"),
        "no model row is left to estimated pricing beside the stamp: {:?}",
        rows(&answer, "grok")
    );
}

#[test]
fn a_model_flagged_incomplete_never_inherits_the_turn_stamp() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let mut flagged = turn(1, "t-1", AT, &[("grok-4.6", counts(100, 10, 0, 0))]);
    flagged["costUsdTicks"] = json!(100_000_000u64);
    flagged["modelUsage"]["grok-4.6"]["usageIsIncomplete"] = json!(true);
    let mut partial = turn(2, "t-2", LATER, &[("grok-code-fast-1", counts(100, 10, 0, 0))]);
    partial["costUsdTicks"] = json!(100_000_000u64);
    partial["modelUsage"]["grok-code-fast-1"]["costIsPartial"] = json!(true);
    host_session(&h.join(".grok"), PARENT, &[flagged, partial]);
    let answer = scan(h, &["grok"]);
    assert_eq!(cost(&answer, "grok"), 0.0, "{:?}", rows(&answer, "grok"));
}

fn vendor(input: u64, output: u64, read: u64, write: u64, reasoning: u64, total: u64) -> Value {
    json!({"inputTokens": input, "outputTokens": output, "cachedReadTokens": read,
        "cacheCreationTokens": write, "reasoningTokens": reasoning, "totalTokens": total, "modelCalls": 1})
}

fn vendor_turn(id: &str, usage: Value) -> Value {
    let mut row = usage.clone();
    row["turnNumber"] = json!(1);
    row["turnId"] = json!(id);
    row["endedAt"] = json!(AT);
    row["turnCount"] = json!(1);
    row["primaryModelId"] = json!("grok-4.7");
    row["modelUsage"] = json!({"grok-4.7": usage});
    row
}

#[test]
fn vendor_shaped_cache_creation_and_reasoning_add_up_to_the_vendor_total() {
    let cases = [
        (
            "observed 2.0.9: reads inside input, reasoning inside output",
            vendor(22839, 87, 6784, 0, 86, 22926),
            [16055, 87, 6784, 0],
        ),
        (
            "cache creation inside input",
            vendor(5000, 300, 1000, 2000, 120, 5300),
            [2000, 300, 1000, 2000],
        ),
        (
            "cache creation beside input",
            vendor(3000, 200, 1000, 500, 50, 3700),
            [2000, 200, 1000, 500],
        ),
        (
            "reasoning beside output",
            vendor(1000, 100, 0, 0, 40, 1140),
            [1000, 140, 0, 0],
        ),
    ];
    for (name, usage, expected) in cases {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let total = usage["totalTokens"].as_u64().unwrap();
        host_session(&h.join(".grok"), PARENT, &[vendor_turn("t-1", usage)]);
        let answer = scan(h, &["grok"]);
        let got = sums(&answer, "grok");
        assert_eq!(got, expected, "{name}");
        assert_eq!(
            got.iter().sum::<u64>(),
            total,
            "{name}: the four counters make the vendor total"
        );
        assert_ne!(answer["kinds"]["grok"]["partial"], true, "{name}");
    }
}

#[test]
fn counters_that_cannot_make_the_vendor_total_read_partial() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    host_session(
        &h.join(".grok"),
        PARENT,
        &[vendor_turn("t-1", vendor(1000, 100, 0, 0, 0, 5000))],
    );
    let answer = scan(h, &["grok"]);
    assert_eq!(sums(&answer, "grok"), [1000, 100, 0, 0], "observed counters are kept");
    assert_eq!(answer["kinds"]["grok"]["partial"], true, "{}", answer["kinds"]["grok"]);
}

#[cfg(unix)]
#[test]
fn unix_permissions_a_fork_is_not_promoted_over_a_parent_that_exists_but_cannot_be_read() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let grok = h.join(".grok");
    let copied = turn(1, "t-1", AT, &[("grok-4.6", counts(1200, 30, 1000, 0))]);
    let parent = host_session(&grok, PARENT, std::slice::from_ref(&copied));
    let fork = host_session(
        &grok,
        FORK,
        &[
            copied.clone(),
            turn(2, "t-fork", LATER, &[("grok-4.6", counts(400, 40, 0, 0))]),
        ],
    );
    write(&fork.join("grok-fork"), PARENT);
    host_session(
        &grok,
        SIBLING,
        &[turn(1, "t-other", AT, &[("grok-4.6", counts(5, 1, 0, 0))])],
    );
    let orphan = host_session(
        &grok,
        "0e0e0d0c-0b0a-4909-8807-060504030201",
        &[turn(1, "t-orphan", AT, &[("grok-4.6", counts(7, 2, 0, 0))])],
    );
    write(&orphan.join("grok-fork"), "0f0e0d0c-0b0a-4909-8807-060504030201");
    let clean = scan(h, &["grok"]);
    assert_eq!(sums(&clean, "grok"), [612, 73, 1000, 0], "{:?}", rows(&clean, "grok"));

    let usage = parent.join("usage.json");
    let denied = Denied::read(&usage);
    let locked = protocol::scan(&ask(&["grok"], Some(&clean)), h, &env(h));
    let cold = scan(h, &["grok"]);
    drop(denied);
    for answer in [&locked, &cold] {
        assert_eq!(
            sums(answer, "grok")[2],
            0,
            "the shared turn is not moved to the fork while its parent exists: {:?}",
            rows(answer, "grok")
        );
        assert_eq!(answer["kinds"]["grok"]["partial"], true, "{}", answer["kinds"]["grok"]);
    }
    assert_eq!(
        sums(&cold, "grok"),
        [5, 1, 0, 0],
        "an unrelated session is read while the locked group and a fork of a gone parent, which may hold its turns, wait: {:?}",
        rows(&cold, "grok")
    );

    let readable = scan(h, &["grok"]);
    assert_eq!(
        sums(&readable, "grok"),
        [612, 73, 1000, 0],
        "{:?}",
        rows(&readable, "grok")
    );
}

fn by_model(answer: &Value) -> std::collections::BTreeMap<String, [u64; 5]> {
    let mut out = std::collections::BTreeMap::new();
    for row in rows(answer, "grok") {
        let tokens: Vec<u64> = ["i", "o", "cr", "cw"]
            .iter()
            .map(|key| row[*key].as_u64().unwrap())
            .collect();
        if tokens.iter().all(|count| *count == 0) {
            continue;
        }
        let entry: &mut [u64; 5] = out.entry(row["m"].as_str().unwrap().to_owned()).or_default();
        for (slot, count) in entry.iter_mut().zip(tokens) {
            *slot += count;
        }
        entry[4] += row["n"].as_u64().unwrap();
    }
    out
}

fn events(answer: &Value) -> u64 {
    rows(answer, "grok").iter().map(|row| row["n"].as_u64().unwrap()).sum()
}

#[test]
fn a_turn_stamp_never_changes_the_turns_model_rows_or_events() {
    let answer = |ticks: Option<u64>| {
        let home = tempfile::tempdir().unwrap();
        let mut both = turn(
            1,
            "t-1",
            AT,
            &[
                ("grok-4.6", counts(1000, 10, 0, 0)),
                ("grok-code-fast-1", counts(300, 20, 100, 0)),
            ],
        );
        if let Some(ticks) = ticks {
            both["costUsdTicks"] = json!(ticks);
        }
        host_session(&home.path().join(".grok"), PARENT, &[both]);
        scan(home.path(), &["grok"])
    };
    let plain = answer(None);
    let stamped = answer(Some(100_000_000));
    assert_eq!(by_model(&stamped), by_model(&plain), "{:?}", rows(&stamped, "grok"));
    assert_eq!(
        by_model(&plain).keys().cloned().collect::<Vec<_>>(),
        vec!["grok-4.6".to_owned(), "grok-code-fast-1".to_owned()]
    );
    assert_eq!(events(&stamped), 2, "{:?}", rows(&stamped, "grok"));
    assert_eq!(events(&stamped), events(&plain));
    assert_eq!(messages(&stamped, "grok").len(), messages(&plain, "grok").len());
    assert!(
        (cost(&stamped, "grok") - 0.01).abs() < 1e-12,
        "{:?}",
        rows(&stamped, "grok")
    );
    assert_eq!(cost(&plain, "grok"), 0.0);
}

#[test]
fn a_session_with_more_turns_than_one_reply_carries_sends_the_rest_on_the_next_pass() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let turns: Vec<Value> = (0..20_001u64)
        .map(|n| turn(n + 1, &format!("t-{n}"), AT, &[("grok-4.6", counts(1, 0, 0, 0))]))
        .collect();
    host_session(&h.join(".grok"), PARENT, &turns);
    let first = scan(h, &["grok"]);
    let sent: std::collections::HashSet<&str> = messages(&first, "grok")
        .iter()
        .map(|message| message["key"].as_str().unwrap())
        .collect();
    assert_eq!(sent.len(), 20_000);
    assert_eq!(first["kinds"]["grok"]["partial"], true, "{}", first["kinds"]["grok"]);
    let second = protocol::scan(&ask(&["grok"], Some(&first)), h, &env(h));
    let rest = messages(&second, "grok");
    assert_eq!(rest.len(), 1, "the next pass resumes after the delivered turns");
    assert!(!sent.contains(rest[0]["key"].as_str().unwrap()));
    assert_ne!(second["kinds"]["grok"]["partial"], true, "{}", second["kinds"]["grok"]);
    let third = protocol::scan(&ask(&["grok"], Some(&second)), h, &env(h));
    assert!(
        messages(&third, "grok").is_empty(),
        "nothing is sent twice once delivered"
    );
    assert_ne!(third["kinds"]["grok"]["partial"], true);
}

#[test]
fn turn_totals_its_models_do_not_add_up_to_keep_the_measured_part_and_read_partial() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let mut short = turn(1, "t-1", AT, &[("grok-4.6", counts(40, 0, 0, 0))]);
    short["inputTokens"] = json!(100);
    short["totalTokens"] = json!(100);
    host_session(&h.join(".grok"), PARENT, &[short]);
    let answer = scan(h, &["grok"]);
    assert_eq!(
        sums(&answer, "grok"),
        [40, 0, 0, 0],
        "the missing 60 has no model and is not invented"
    );
    assert_eq!(answer["kinds"]["grok"]["partial"], true, "{}", answer["kinds"]["grok"]);
}

fn fingerprint_keys(answer: &Value) -> Vec<String> {
    answer["kinds"]["grok"]["fingerprints"]
        .as_object()
        .map(|prints| prints.keys().cloned().collect())
        .unwrap_or_default()
}

#[test]
fn a_present_fork_mark_that_names_no_parent_holds_the_copied_turn_until_it_does() {
    for (case, mark) in [
        ("empty", Vec::new()),
        ("blank", b"  \n".to_vec()),
        ("a path", b"../elsewhere".to_vec()),
        ("not text", vec![0xff, 0xfe, 0x00]),
        ("oversized", vec![b'a'; 64 * 1024 + 1]),
    ] {
        holds_the_copied_turn_until_the_mark_is_mended(case, &mark);
    }
}

#[test]
fn a_fork_mark_with_a_zero_byte_holds_the_copied_turn_until_it_is_mended() {
    let inside = format!("{}\0{}", &PARENT[..8], &PARENT[8..]);
    for (case, mark) in [
        ("trailing", format!("{PARENT}\0")),
        ("leading", format!("\0{PARENT}")),
        ("inside", inside),
        ("before the newline", format!("{PARENT}\0\n")),
    ] {
        holds_the_copied_turn_until_the_mark_is_mended(case, mark.as_bytes());
    }
}

fn holds_the_copied_turn_until_the_mark_is_mended(case: &str, mark: &[u8]) {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let grok = h.join(".grok");
    let copied = turn(1, "t-1", AT, &[("grok-4.6", counts(100, 0, 0, 0))]);
    host_session(&grok, PARENT, std::slice::from_ref(&copied));
    let fork = host_session(
        &grok,
        FORK,
        &[
            copied.clone(),
            turn(2, "t-fork", LATER, &[("grok-4.6", counts(40, 0, 0, 0))]),
        ],
    );
    write(&fork.join("grok-fork"), PARENT);
    let clean = scan(h, &["grok"]);
    assert_eq!(sums(&clean, "grok")[0], 140, "{case}");
    fs::write(fork.join("grok-fork"), mark).unwrap();
    let damaged = protocol::scan(&ask(&["grok"], Some(&clean)), h, &env(h));
    assert!(
        sums(&damaged, "grok")[0] <= 140 - 100,
        "{case}: the copied turn is never counted twice: {:?}",
        rows(&damaged, "grok")
    );
    assert!(
        fingerprint_keys(&damaged).is_empty(),
        "{case}: no contribution that shares the copied turn replaces the saved one: {}",
        damaged["kinds"]["grok"]
    );
    assert_eq!(
        damaged["kinds"]["grok"]["partial"], true,
        "{case}: {}",
        damaged["kinds"]["grok"]
    );
    write(&fork.join("grok-fork"), PARENT);
    let mended = scan(h, &["grok"]);
    assert_eq!(sums(&mended, "grok")[0], 140, "{case}");
    assert_ne!(mended["kinds"]["grok"]["partial"], true, "{case}");
}

#[test]
fn a_session_without_a_fork_mark_is_its_own_session() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let grok = h.join(".grok");
    host_session(
        &grok,
        PARENT,
        &[turn(1, "t-1", AT, &[("grok-4.6", counts(100, 0, 0, 0))])],
    );
    host_session(&grok, FORK, &[turn(1, "t-2", AT, &[("grok-4.6", counts(40, 0, 0, 0))])]);
    let answer = scan(h, &["grok"]);
    assert_eq!(sums(&answer, "grok")[0], 140);
    assert_ne!(answer["kinds"]["grok"]["partial"], true, "{}", answer["kinds"]["grok"]);
}

#[test]
fn a_turn_written_twice_in_one_session_counts_once() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let once = turn(1, "t-1", AT, &[("grok-4.6", counts(100, 0, 0, 0))]);
    host_session(&h.join(".grok"), PARENT, &[once.clone(), once.clone()]);
    let answer = scan(h, &["grok"]);
    assert_eq!(sums(&answer, "grok"), [100, 0, 0, 0], "{:?}", rows(&answer, "grok"));
    assert_eq!(events(&answer), 1);
    assert_eq!(messages(&answer, "grok").len(), 1);
    assert_ne!(
        answer["kinds"]["grok"]["partial"], true,
        "identical copies collapse quietly"
    );

    let later = turn(1, "t-1", AT, &[("grok-4.6", counts(120, 0, 0, 0))]);
    host_session(&h.join(".grok"), PARENT, &[once, later]);
    let revised = scan(h, &["grok"]);
    assert_eq!(
        sums(&revised, "grok"),
        [120, 0, 0, 0],
        "the later version of a turn is the one counted: {:?}",
        rows(&revised, "grok")
    );
    assert_eq!(messages(&revised, "grok").len(), 1);
    assert_eq!(
        revised["kinds"]["grok"]["partial"], true,
        "two different versions of one turn read partial: {}",
        revised["kinds"]["grok"]
    );
}

#[test]
fn a_turn_charge_no_model_can_take_is_kept_once_as_unallocated_spend() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let stamped = |input: u64| {
        let mut usage = counts(input, 0, 0, 0);
        usage["costUsdTicks"] = json!(50_000_000u64);
        usage
    };
    let mut both = turn(
        1,
        "t-1",
        AT,
        &[("grok-4.6", stamped(20)), ("grok-code-fast-1", stamped(30))],
    );
    both["costUsdTicks"] = json!(300_000_000u64);
    let mut bare = counts(0, 0, 0, 0);
    bare["turnNumber"] = json!(2);
    bare["turnId"] = json!("t-2");
    bare["endedAt"] = json!(LATER);
    bare["primaryModelId"] = json!("grok-4.6");
    bare["costUsdTicks"] = json!(312_500_000u64);
    host_session(&h.join(".grok"), PARENT, &[both, bare]);
    let answer = scan(h, &["grok"]);
    let total = cost(&answer, "grok");
    assert!(
        (total - 0.06125).abs() < 1e-12,
        "both turn charges are kept once: {total} {:?}",
        rows(&answer, "grok")
    );
    assert_eq!(sums(&answer, "grok"), [50, 0, 0, 0], "tokens are unchanged");
    assert_eq!(events(&answer), 2, "events are unchanged");
    let spare: Vec<&Value> = rows(&answer, "grok")
        .into_iter()
        .filter(|row| row["m"] == aac_usage::read::grok::UNALLOCATED_MODEL)
        .collect();
    let spare_cost: f64 = spare.iter().map(|row| row["c"].as_f64().unwrap()).sum();
    assert!(
        (spare_cost - 0.05125).abs() < 1e-12,
        "the remainder and the bare charge have no model: {spare:?}"
    );
    assert!(spare.iter().all(|row| row["n"] == 0 && row["i"] == 0));
}

#[test]
fn a_turn_whose_models_measured_nothing_keeps_the_saved_reading() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    host_session(
        &h.join(".grok"),
        PARENT,
        &[turn(1, "t-1", AT, &[("grok-4.6", counts(100, 0, 0, 0))])],
    );
    let clean = scan(h, &["grok"]);
    assert_eq!(sums(&clean, "grok")[0], 100);
    let mut hollow = turn(1, "t-1", AT, &[("grok-4.6", counts(0, 0, 0, 0))]);
    hollow["inputTokens"] = json!(100);
    hollow["totalTokens"] = json!(100);
    host_session(&h.join(".grok"), PARENT, &[hollow]);
    let next = protocol::scan(&ask(&["grok"], Some(&clean)), h, &env(h));
    assert!(rows(&next, "grok").is_empty(), "{:?}", rows(&next, "grok"));
    assert!(
        fingerprint_keys(&next).is_empty(),
        "nothing replaces the saved reading: {}",
        next["kinds"]["grok"]
    );
    assert_eq!(next["kinds"]["grok"]["partial"], true, "{}", next["kinds"]["grok"]);
    assert_eq!(next["kinds"]["grok"]["state"], "ok");

    let mut idle = counts(0, 0, 0, 0);
    idle["turnNumber"] = json!(2);
    idle["turnId"] = json!("unfinished:1");
    idle["endedAt"] = json!(LATER);
    idle["modelUsage"] = json!({"grok-4.6": counts(0, 0, 0, 0)});
    host_session(
        &h.join(".grok"),
        PARENT,
        &[turn(1, "t-1", AT, &[("grok-4.6", counts(100, 0, 0, 0))]), idle],
    );
    let quiet = scan(h, &["grok"]);
    assert_eq!(sums(&quiet, "grok")[0], 100);
    assert_ne!(
        quiet["kinds"]["grok"]["partial"], true,
        "an empty unfinished turn is not a gap"
    );
}

#[test]
fn a_fork_of_a_gone_parent_with_more_turns_than_one_reply_finishes_on_the_next_pass() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let turns: Vec<Value> = (0..20_001u64)
        .map(|n| turn(n + 1, &format!("t-{n}"), AT, &[("grok-4.6", counts(1, 0, 0, 0))]))
        .collect();
    let fork = host_session(&h.join(".grok"), FORK, &turns);
    write(&fork.join("grok-fork"), PARENT);
    let first = scan(h, &["grok"]);
    assert_eq!(
        sums(&first, "grok")[0],
        20_001,
        "the hourly usage is whole on the first pass"
    );
    assert_eq!(messages(&first, "grok").len(), 20_000);
    assert_eq!(first["kinds"]["grok"]["partial"], true);
    let second = protocol::scan(&ask(&["grok"], Some(&first)), h, &env(h));
    assert_eq!(
        messages(&second, "grok").len(),
        1,
        "the next pass resumes after the delivered turns"
    );
    assert_ne!(second["kinds"]["grok"]["partial"], true, "{}", second["kinds"]["grok"]);
}

fn without_model_usage(shape: &str) -> Value {
    let mut hollow = turn(1, "t-1", AT, &[("grok-4.6", counts(0, 0, 0, 0))]);
    hollow["totalTokens"] = json!(100);
    match shape {
        "omitted" => {
            hollow.as_object_mut().unwrap().remove("modelUsage");
        }
        _ => hollow["modelUsage"] = json!({}),
    }
    hollow
}

#[test]
fn a_turn_total_without_model_usage_or_counters_keeps_the_saved_reading() {
    for shape in ["omitted", "empty"] {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        host_session(
            &h.join(".grok"),
            PARENT,
            &[turn(1, "t-1", AT, &[("grok-4.6", counts(100, 0, 0, 0))])],
        );
        let clean = scan(h, &["grok"]);
        assert_eq!(sums(&clean, "grok")[0], 100, "{shape}");
        host_session(&h.join(".grok"), PARENT, &[without_model_usage(shape)]);
        let next = protocol::scan(&ask(&["grok"], Some(&clean)), h, &env(h));
        assert!(rows(&next, "grok").is_empty(), "{shape}: {:?}", rows(&next, "grok"));
        assert!(
            fingerprint_keys(&next).is_empty(),
            "{shape}: nothing replaces the saved reading: {}",
            next["kinds"]["grok"]
        );
        assert_eq!(
            next["kinds"]["grok"]["partial"], true,
            "{shape}: {}",
            next["kinds"]["grok"]
        );
    }
}

fn charged_without_tokens() -> Value {
    let mut usage = counts(0, 0, 0, 0);
    usage["costUsdTicks"] = json!(50_000_000u64);
    let mut row = turn(2, "t-2", LATER, &[("grok-4.6", usage)]);
    row["costUsdTicks"] = json!(50_000_000u64);
    row
}

#[test]
fn a_charged_turn_without_tokens_that_cannot_be_placed_or_is_incomplete_reads_partial() {
    let mut no_id = charged_without_tokens();
    no_id.as_object_mut().unwrap().remove("turnId");
    let mut no_end = charged_without_tokens();
    no_end.as_object_mut().unwrap().remove("endedAt");
    let mut incomplete = charged_without_tokens();
    incomplete["usageIsIncomplete"] = json!(true);
    let mut model_incomplete = charged_without_tokens();
    model_incomplete["modelUsage"]["grok-4.6"]["usageIsIncomplete"] = json!(true);
    let mut short = charged_without_tokens();
    short["modelUsage"]["grok-4.6"]["totalTokens"] = json!(5);
    for (case, charged) in [
        ("no turn id", no_id),
        ("no end time", no_end),
        ("turn incomplete", incomplete),
        ("model incomplete", model_incomplete),
        ("model counters short of its total", short),
    ] {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        host_session(
            &h.join(".grok"),
            PARENT,
            &[turn(1, "t-1", AT, &[("grok-4.6", counts(100, 0, 0, 0))]), charged],
        );
        let answer = scan(h, &["grok"]);
        assert_eq!(
            answer["kinds"]["grok"]["partial"], true,
            "{case}: {}",
            answer["kinds"]["grok"]
        );
    }
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    host_session(
        &h.join(".grok"),
        PARENT,
        &[
            turn(1, "t-1", AT, &[("grok-4.6", counts(100, 0, 0, 0))]),
            charged_without_tokens(),
        ],
    );
    let whole = scan(h, &["grok"]);
    assert_ne!(whole["kinds"]["grok"]["partial"], true, "{}", whole["kinds"]["grok"]);
    assert!(
        (cost(&whole, "grok") - 0.005).abs() < 1e-12,
        "{:?}",
        rows(&whole, "grok")
    );
}

#[test]
fn reasoning_larger_than_output_is_never_read_as_inside_output() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    host_session(
        &h.join(".grok"),
        PARENT,
        &[vendor_turn("t-1", vendor(1000, 100, 0, 0, 300, 1100))],
    );
    let answer = scan(h, &["grok"]);
    assert_eq!(sums(&answer, "grok"), [1000, 100, 0, 0], "observed counters are kept");
    assert_eq!(answer["kinds"]["grok"]["partial"], true, "{}", answer["kinds"]["grok"]);
}

const THIRD: &str = "c3d1f0a2-9b8e-4c7d-a6f5-e4d3c2b1a090";

#[test]
fn sessions_that_fork_each_other_wait_as_partial_until_the_loop_is_broken() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let grok = h.join(".grok");
    let copied = turn(1, "t-1", AT, &[("grok-4.6", counts(100, 0, 0, 0))]);
    let first = host_session(
        &grok,
        PARENT,
        &[
            copied.clone(),
            turn(2, "t-a", LATER, &[("grok-4.6", counts(40, 0, 0, 0))]),
        ],
    );
    let second = host_session(
        &grok,
        FORK,
        &[
            copied.clone(),
            turn(2, "t-b", LATER, &[("grok-4.6", counts(7, 0, 0, 0))]),
        ],
    );
    let third = host_session(
        &grok,
        THIRD,
        &[copied, turn(2, "t-c", LATER, &[("grok-4.6", counts(3, 0, 0, 0))])],
    );
    write(&first.join("grok-fork"), FORK);
    write(&second.join("grok-fork"), PARENT);
    write(&third.join("grok-fork"), PARENT);
    let looped = scan(h, &["grok"]);
    assert!(
        sums(&looped, "grok")[0] < 100 * 2,
        "the copied turn is never counted twice: {:?}",
        rows(&looped, "grok")
    );
    assert!(
        fingerprint_keys(&looped).is_empty(),
        "no contribution that shares the copied turn is saved: {}",
        looped["kinds"]["grok"]
    );
    assert_eq!(looped["kinds"]["grok"]["partial"], true, "{}", looped["kinds"]["grok"]);
    fs::remove_file(first.join("grok-fork")).unwrap();
    let broken = scan(h, &["grok"]);
    assert_eq!(sums(&broken, "grok")[0], 150);
    assert_ne!(broken["kinds"]["grok"]["partial"], true, "{}", broken["kinds"]["grok"]);
}

fn hide_the_middle(usage: &Path) {
    let modified = fs::metadata(usage).unwrap().modified().unwrap();
    let mut bytes = fs::read(usage).unwrap();
    let len = bytes.len();
    assert!(len > 1024, "the file has a middle to change: {len}");
    for byte in &mut bytes[300..len - 300] {
        *byte = b'#';
    }
    fs::write(usage, &bytes).unwrap();
    fs::File::options()
        .write(true)
        .open(usage)
        .unwrap()
        .set_modified(modified)
        .unwrap();
}

#[test]
fn warm_fingerprints_skip_unchanged_files_but_detect_a_restamped_middle_rewrite() {
    for dangling in [false, true] {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let turns: Vec<Value> = (0..20u64)
            .map(|n| {
                turn(
                    n + 1,
                    &format!("t-{n:02}"),
                    AT,
                    &[("grok-4.6", counts(10 + n, 1, 0, 0))],
                )
            })
            .collect();
        let mut files = vec![host_session(&h.join(".grok"), PARENT, &turns).join("usage.json")];
        if dangling {
            let copied: Vec<Value> = turns
                .iter()
                .cloned()
                .chain((20..30u64).map(|n| {
                    turn(
                        n + 1,
                        &format!("f-{n:02}"),
                        LATER,
                        &[("grok-4.6", counts(10 + n, 1, 0, 0))],
                    )
                }))
                .collect();
            let fork = host_session(&h.join(".grok"), THIRD, &copied);
            write(&fork.join("grok-fork"), FORK);
            files.push(fork.join("usage.json"));
        }
        let first = scan(h, &["grok"]);
        assert!(sums(&first, "grok")[0] > 0);
        assert_ne!(first["kinds"]["grok"]["partial"], true, "{}", first["kinds"]["grok"]);
        let warm = protocol::scan(&ask(&["grok"], Some(&first)), h, &env(h));
        assert!(
            rows(&warm, "grok").is_empty(),
            "nothing is sent again, dangling fork {dangling}: {:?}",
            rows(&warm, "grok")
        );
        assert_ne!(
            warm["kinds"]["grok"]["partial"], true,
            "the unchanged files are not parsed again, dangling fork {dangling}: {}",
            warm["kinds"]["grok"]
        );
        assert_eq!(warm["kinds"]["grok"]["state"], "ok");
        for usage in &files {
            hide_the_middle(usage);
        }
        let changed = protocol::scan(&ask(&["grok"], Some(&warm)), h, &env(h));
        assert!(rows(&changed, "grok").is_empty());
        assert!(fingerprint_keys(&changed).is_empty());
        assert_eq!(
            changed["kinds"]["grok"]["partial"], true,
            "the restamped rewrite is not a verified read"
        );
    }
}

#[test]
fn a_fork_chain_missing_its_middle_counts_each_copied_turn_once() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let grok = h.join(".grok");
    let root = turn(1, "t-1", AT, &[("grok-4.6", counts(100, 0, 0, 0))]);
    let middle = turn(2, "t-2", AT, &[("grok-4.6", counts(40, 0, 0, 0))]);
    let parent = host_session(&grok, PARENT, std::slice::from_ref(&root));
    let child = host_session(
        &grok,
        THIRD,
        &[
            root,
            middle,
            turn(3, "t-3", LATER, &[("grok-4.6", counts(60, 0, 0, 0))]),
        ],
    );
    write(&child.join("grok-fork"), FORK);
    let answer = scan(h, &["grok"]);
    assert_eq!(sums(&answer, "grok")[0], 200, "{:?}", rows(&answer, "grok"));
    assert_ne!(answer["kinds"]["grok"]["partial"], true, "{}", answer["kinds"]["grok"]);
    write(&parent.join("usage.json"), "{");
    let unknown = scan(h, &["grok"]);
    assert_eq!(
        sums(&unknown, "grok")[0],
        0,
        "with the owner unreadable the copy waits: {:?}",
        rows(&unknown, "grok")
    );
    assert!(fingerprint_keys(&unknown).is_empty(), "{}", unknown["kinds"]["grok"]);
    assert_eq!(unknown["kinds"]["grok"]["partial"], true);
}

#[test]
fn a_cost_only_turn_whose_charge_is_partial_reads_partial() {
    for level in ["turn", "model"] {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let mut flagged = charged_without_tokens();
        match level {
            "turn" => flagged["costIsPartial"] = json!(true),
            _ => flagged["modelUsage"]["grok-4.6"]["costIsPartial"] = json!(true),
        }
        host_session(
            &h.join(".grok"),
            PARENT,
            &[turn(1, "t-1", AT, &[("grok-4.6", counts(100, 0, 0, 0))]), flagged],
        );
        let answer = scan(h, &["grok"]);
        assert_eq!(
            answer["kinds"]["grok"]["partial"], true,
            "{level}: {}",
            answer["kinds"]["grok"]
        );
        assert!(
            fingerprint_keys(&answer).is_empty(),
            "{level}: {}",
            answer["kinds"]["grok"]
        );
    }
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let mut priced = turn(2, "t-2", LATER, &[("grok-4.6", counts(30, 0, 0, 0))]);
    priced["costUsdTicks"] = json!(50_000_000u64);
    priced["costIsPartial"] = json!(true);
    host_session(
        &h.join(".grok"),
        PARENT,
        &[turn(1, "t-1", AT, &[("grok-4.6", counts(100, 0, 0, 0))]), priced],
    );
    let measured = scan(h, &["grok"]);
    assert_eq!(sums(&measured, "grok")[0], 130);
    assert_ne!(
        measured["kinds"]["grok"]["partial"], true,
        "{}",
        measured["kinds"]["grok"]
    );
}

#[test]
fn a_turn_whose_only_total_is_in_its_model_usage_is_not_read_as_empty() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let hollow = json!({"turnId": "t-2", "endedAt": LATER,
        "modelUsage": {"grok-4.6": {"inputTokens": 0, "outputTokens": 0, "cachedReadTokens": 0,
            "cacheCreationTokens": 0, "reasoningTokens": 0, "totalTokens": 100}}});
    host_session(
        &h.join(".grok"),
        PARENT,
        &[turn(1, "t-1", AT, &[("grok-4.6", counts(100, 0, 0, 0))]), hollow],
    );
    let answer = scan(h, &["grok"]);
    assert!(fingerprint_keys(&answer).is_empty(), "{}", answer["kinds"]["grok"]);
    assert_eq!(answer["kinds"]["grok"]["partial"], true, "{}", answer["kinds"]["grok"]);
}

const EARLY_ROOT: &str = "1a2b3c4d-5e6f-4a7b-8c9d-0e1f2a3b4c5d";
const LATE_ROOT: &str = "2b3c4d5e-6f7a-4b8c-9d0e-1f2a3b4c5d6e";

fn two_orphans(grok: &Path) -> PathBuf {
    let first = turn(1, "t-1", AT, &[("grok-4.6", counts(100, 0, 0, 0))]);
    let second = turn(2, "t-2", AT, &[("grok-4.6", counts(40, 0, 0, 0))]);
    let early = host_session(grok, FORK, &[first.clone(), second.clone()]);
    write(&early.join("grok-fork"), EARLY_ROOT);
    let late = host_session(
        grok,
        THIRD,
        &[
            first,
            second,
            turn(3, "t-3", LATER, &[("grok-4.6", counts(60, 0, 0, 0))]),
        ],
    );
    write(&late.join("grok-fork"), LATE_ROOT);
    early
}

fn later_orphans_wait(h: &Path, clean: &Value, case: &str) {
    let warm = protocol::scan(&ask(&["grok"], Some(clean)), h, &env(h));
    let cold = scan(h, &["grok"]);
    for answer in [&warm, &cold] {
        assert_eq!(
            sums(answer, "grok")[0],
            0,
            "{case}: no copied turn is counted again while a session in the folder cannot be read: {:?}",
            rows(answer, "grok")
        );
        assert!(
            fingerprint_keys(answer).is_empty(),
            "{case}: {}",
            answer["kinds"]["grok"]
        );
        assert_eq!(
            answer["kinds"]["grok"]["partial"], true,
            "{case}: {}",
            answer["kinds"]["grok"]
        );
    }
}

#[test]
fn a_later_orphan_waits_while_an_earlier_one_is_malformed() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let early = two_orphans(&h.join(".grok"));
    let clean = scan(h, &["grok"]);
    assert_eq!(sums(&clean, "grok")[0], 200, "{:?}", rows(&clean, "grok"));
    assert_ne!(clean["kinds"]["grok"]["partial"], true, "{}", clean["kinds"]["grok"]);
    write(&early.join("usage.json"), "{");
    later_orphans_wait(h, &clean, "malformed");
}

#[cfg(unix)]
#[test]
fn unix_permissions_a_later_orphan_waits_while_an_earlier_one_is_denied() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let early = two_orphans(&h.join(".grok"));
    let clean = scan(h, &["grok"]);
    assert_eq!(sums(&clean, "grok")[0], 200, "{:?}", rows(&clean, "grok"));
    let denied = Denied::read(&early.join("usage.json"));
    later_orphans_wait(h, &clean, "denied");
    drop(denied);
    let readable = scan(h, &["grok"]);
    assert_eq!(sums(&readable, "grok")[0], 200, "{:?}", rows(&readable, "grok"));
}

#[test]
fn an_orphan_waits_while_a_loose_session_in_its_folder_cannot_be_read() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let grok = h.join(".grok");
    let root = turn(1, "t-1", AT, &[("grok-4.6", counts(100, 0, 0, 0))]);
    let parent = host_session(&grok, PARENT, std::slice::from_ref(&root));
    let child = host_session(
        &grok,
        THIRD,
        &[
            root,
            turn(2, "t-2", AT, &[("grok-4.6", counts(40, 0, 0, 0))]),
            turn(3, "t-3", LATER, &[("grok-4.6", counts(60, 0, 0, 0))]),
        ],
    );
    write(&child.join("grok-fork"), FORK);
    let clean = scan(h, &["grok"]);
    assert_eq!(sums(&clean, "grok")[0], 200, "{:?}", rows(&clean, "grok"));
    fs::write(parent.join("grok-fork"), b"\0").unwrap();
    write(&parent.join("usage.json"), "{");
    later_orphans_wait(h, &clean, "loose");
}

#[test]
fn a_turn_flagged_incomplete_with_zero_counters_is_not_read_as_empty() {
    for on_model in [false, true] {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let mut zero = turn(1, "t-1", AT, &[("grok-4.6", counts(0, 0, 0, 0))]);
        zero.as_object_mut().unwrap().remove("totalTokens");
        zero["modelUsage"]["grok-4.6"]
            .as_object_mut()
            .unwrap()
            .remove("totalTokens");
        if on_model {
            zero["modelUsage"]["grok-4.6"]["usageIsIncomplete"] = json!(true);
        } else {
            zero["usageIsIncomplete"] = json!(true);
        }
        host_session(&h.join(".grok"), PARENT, &[zero]);
        let answer = scan(h, &["grok"]);
        assert!(
            fingerprint_keys(&answer).is_empty(),
            "flag on the model {on_model}: {}",
            answer["kinds"]["grok"]
        );
        assert_eq!(
            answer["kinds"]["grok"]["partial"], true,
            "flag on the model {on_model}: {}",
            answer["kinds"]["grok"]
        );
    }
}
