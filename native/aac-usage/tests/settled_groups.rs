use aac_usage::{collector, discover::Env, protocol};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, UNIX_EPOCH},
};

const SLOT_MS: i64 = 600_000;
const NOW: i64 = 1_795_212_000_000;
const OLD: i64 = NOW - 5 * 86_400_000;
const CUTOFF: i64 = NOW - 3 * 86_400_000;
const USED: i64 = 1_794_657_600_000;
const USED_TEXT: &str = "2026-11-14T12:00:00Z";

fn write_at(path: &Path, lines: &[Value], mtime_ms: i64) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    fs::write(path, text).unwrap();
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_millis(mtime_ms as u64))
        .unwrap();
    let settle = Duration::from_millis(60);
    std::thread::sleep(settle);
}

fn write_old(path: &Path, lines: &[Value]) {
    write_at(path, lines, OLD);
}

fn request_with(kind: &str, previous: Option<&Value>, extra: Value) -> protocol::Request {
    let mut prints = json!({"_store": {
        "settledBefore": {kind: CUTOFF}, "settledSlot": NOW / SLOT_MS,
    }});
    if let Some(previous) = previous {
        prints[kind] = previous["kinds"][kind]["fingerprints"].clone();
    }
    let input = json!({"kinds":[kind],"minDateMs":0,"fingerprints":prints,"cwd":false,"extraRoots":extra});
    protocol::parse_request(input.to_string().as_bytes()).unwrap()
}

fn scan_with(home: &Path, kind: &str, previous: Option<&Value>, extra: Value) -> Value {
    protocol::scan(&request_with(kind, previous, extra), home, &Env::default())
}

fn capped_scan(home: &Path, kind: &str, previous: &Value, cap: usize) -> (Value, usize) {
    let request = request_with(kind, Some(previous), json!({}));
    let bytes = protocol::scan_persistent_bounded_bytes(request, home, &Env::default(), cap);
    assert!(bytes.len() <= cap, "{} > {cap}", bytes.len());
    (serde_json::from_slice(&bytes).unwrap(), bytes.len())
}

fn index_records(home: &Path, kind: &str, delivered: &Value) -> Value {
    let indexed = protocol::scan_persistent(&request_with(kind, Some(delivered), json!({})), home, &Env::default());
    assert_eq!(indexed["kinds"][kind]["state"], "ok", "{indexed}");
    indexed
}

fn scan(home: &Path, kind: &str, previous: Option<&Value>) -> Value {
    scan_with(home, kind, previous, json!({}))
}

fn input(answer: &Value) -> u64 {
    answer["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["i"].as_u64())
        .sum()
}

fn prints<'a>(answer: &'a Value, kind: &str) -> &'a serde_json::Map<String, Value> {
    answer["kinds"][kind]["fingerprints"].as_object().unwrap()
}

fn codex_lines(session: &str, totals: &[u64]) -> Vec<Value> {
    let mut lines = vec![
        json!({"type":"session_meta","payload":{"id":session,"model_provider":"openai"}}),
        json!({"type":"turn_context","payload":{"model":"gpt-6.1-sol"}}),
    ];
    for total in totals {
        lines.push(json!({"timestamp":USED_TEXT,"type":"event_msg","payload":{
            "type":"token_count","info":{"total_token_usage":{"input_tokens":total,"output_tokens":1}}
        }}));
    }
    lines
}

fn codex_path(home: &Path, name: &str) -> PathBuf {
    home.join(".codex/sessions/2026/11/14").join(name)
}

const OWNER: &str = "rollout-2026-11-14T12-00-00-3e43c7f5-744b-4790-9d0b-06042ecf0a20.jsonl";
const COPY: &str = "rollout-2026-11-14T12-00-01-7d2b9c11-0c55-4d55-8f0e-1f2e3d4c5b6a.jsonl";

#[test]
fn unread_usage_prints_never_settle() {
    let print = json!({"pathKey":"p","mtimeMs":1,"newestUsageMs":1,"unreadUsage":true});
    assert!(!collector::settled_print(&print, 10));
    let print = json!({"pathKey":"p","mtimeMs":1,"newestUsageMs":1});
    assert!(collector::settled_print(&print, 10));
}

#[test]
fn only_a_null_or_integer_usage_clock_settles() {
    for (clock, settles) in [
        (json!(null), true),
        (json!(1), true),
        (json!(-3), true),
        (json!(20), false),
        (json!(5.5), false),
        (json!(1.0), false),
        (json!("1"), false),
        (json!(true), false),
        (json!({"at": 1}), false),
        (json!([1]), false),
        (json!(u64::MAX), false),
    ] {
        let print = json!({"pathKey":"p","mtimeMs":1,"newestUsageMs":clock});
        assert_eq!(collector::settled_print(&print, 10), settles, "{clock}");
    }
}

#[test]
fn settled_logs_keep_freshness_counts_and_disclosures() {
    let home = tempfile::tempdir().unwrap();
    write_old(&codex_path(home.path(), OWNER), &codex_lines("quiet", &[100]));
    let first = scan(home.path(), "codex", None);
    assert_eq!(input(&first), 100);
    let full = &first["discovery"]["kinds"]["codex"];
    assert_eq!(full["freshness"]["state"], "current");
    assert_eq!(full["freshness"]["newestDataMs"], USED);

    let mut previous = first.clone();
    for print in previous["kinds"]["codex"]["fingerprints"]
        .as_object_mut()
        .unwrap()
        .values_mut()
    {
        print["estimatedClock"] = json!(true);
    }
    let settled = scan(home.path(), "codex", Some(&previous));
    assert_eq!(input(&settled), 0);
    let print = prints(&settled, "codex").values().next().unwrap();
    assert_eq!(print["settledCheckedSlot"], NOW / SLOT_MS, "the file settled");
    let discovered = &settled["discovery"]["kinds"]["codex"];
    assert_eq!(discovered["freshness"]["state"], "current");
    assert_eq!(discovered["freshness"]["newestDataMs"], USED);
    assert_eq!(discovered["freshness"]["newestActivityMs"], USED);
    assert_eq!(discovered["freshness"]["activityComplete"], true);
    assert_eq!(discovered["counts"]["filesFound"], full["counts"]["filesFound"]);
    assert_eq!(discovered["counts"]["filesRead"], full["counts"]["filesRead"]);
    assert_eq!(discovered["counts"]["filesFound"], 1);
    assert_eq!(discovered["estimatedClock"], true);
    assert_eq!(settled["kinds"]["codex"]["estimatedClock"], true);
    assert_ne!(settled["kinds"]["codex"]["partial"], true);
}

#[test]
fn a_shorter_codex_copy_never_replaces_its_settled_owner() {
    let home = tempfile::tempdir().unwrap();
    let owner = codex_path(home.path(), OWNER);
    write_old(&owner, &codex_lines("dup", &[200, 500]));
    let first = scan(home.path(), "codex", None);
    assert_eq!(input(&first), 500);
    let settled = scan(home.path(), "codex", Some(&first));
    assert_eq!(input(&settled), 0);
    let (key, owner_print) = prints(&settled, "codex").iter().next().unwrap();
    assert_eq!(owner_print["settledCheckedSlot"], NOW / SLOT_MS);

    write_old(&codex_path(home.path(), COPY), &codex_lines("dup", &[200]));
    let after = scan(home.path(), "codex", Some(&settled));
    assert_eq!(
        input(&after),
        0,
        "the shorter copy was read in the settled owner's place"
    );
    let print = &prints(&after, "codex")[key];
    assert_eq!(print["pathKey"], owner_print["pathKey"]);
    assert_eq!(after["discovery"]["kinds"]["codex"]["counts"]["filesFound"], 1);

    write_old(&codex_path(home.path(), COPY), &codex_lines("dup", &[200, 500, 900]));
    let longer = scan(home.path(), "codex", Some(&after));
    assert_eq!(input(&longer), 900);
    assert_ne!(prints(&longer, "codex")[key]["pathKey"], owner_print["pathKey"]);
}

fn claude_line(id: &str) -> Value {
    json!({"type":"assistant","timestamp":USED_TEXT,"sessionId":"s-1","requestId":format!("r-{id}"),
        "message":{"id":id,"model":"claude-opus-5-5","usage":{"input_tokens":100,"output_tokens":20}}})
}

#[test]
fn an_unsettled_claude_copy_reads_its_settled_group_whole() {
    let home = tempfile::tempdir().unwrap();
    let name = "0b6e8f8e-6d7c-4b8b-9d43-0e3f7b0d2a11.jsonl";
    let owner = home.path().join(".claude/projects/-home-u-a").join(name);
    write_old(&owner, &[claude_line("m1"), claude_line("m2")]);
    let first = scan(home.path(), "claude", None);
    assert_eq!(input(&first), 200);
    let settled = scan(home.path(), "claude", Some(&first));
    assert_eq!(input(&settled), 0);
    assert_eq!(
        prints(&settled, "claude").values().next().unwrap()["settledCheckedSlot"],
        NOW / SLOT_MS
    );

    let copy = home.path().join(".claude/projects/-home-u-b").join(name);
    write_old(&copy, &[claude_line("m1")]);
    let after = scan(home.path(), "claude", Some(&settled));
    assert_eq!(input(&after), 200);
    let fresh = prints(&after, "claude");
    assert_eq!(fresh.len(), 2);
    assert!(fresh.values().all(|print| print["settledCheckedSlot"].is_null()));
    let groups: Vec<&Value> = fresh.values().map(|print| &print["claudeGroup"]).collect();
    assert!(groups[0].is_string() && groups[0] == groups[1]);
}

fn muse_lines(events: usize) -> Vec<Value> {
    (0..events)
        .map(|_| {
            json!({"recorded_at":USED,"payload":{"event":{"kind":"model_completed","model":"fixture-model",
                "usage":{"input_tokens":100,"output_tokens":20,"cache_read_tokens":0,"cache_write_tokens":0}}}})
        })
        .collect()
}

#[test]
fn a_shorter_muse_copy_never_replaces_its_settled_owner() {
    let home = tempfile::tempdir().unwrap();
    let session = "01a0f37a-fed0-7a01-8ca3-437b0a1b4e0a";
    let owner = home
        .path()
        .join(".local/share/muse/sessions")
        .join(session)
        .join("session.jsonl");
    write_old(&owner, &muse_lines(2));
    let backup = home.path().join("muse-backup");
    fs::create_dir_all(&backup).unwrap();
    let extra = json!({"muse": [backup]});
    let first = scan_with(home.path(), "muse", None, extra.clone());
    assert_eq!(input(&first), 200);
    let settled = scan_with(home.path(), "muse", Some(&first), extra.clone());
    assert_eq!(input(&settled), 0);
    let (key, owner_print) = prints(&settled, "muse").iter().next().unwrap();
    assert_eq!(owner_print["settledCheckedSlot"], NOW / SLOT_MS);

    write_old(&backup.join(session).join("session.jsonl"), &muse_lines(1));
    let after = scan_with(home.path(), "muse", Some(&settled), extra);
    assert_eq!(
        input(&after),
        0,
        "the shorter copy was read in the settled owner's place"
    );
    assert_eq!(prints(&after, "muse")[key]["pathKey"], owner_print["pathKey"]);
}

fn omp_line(usage: bool) -> Value {
    let message = if usage {
        json!({"role":"assistant","model":"fixture-model","provider":"fixture-provider",
               "usage":{"input":100,"output":20,"cacheRead":0,"cacheWrite":0}})
    } else {
        json!({"role":"user","content":"a session that never called a model"})
    };
    json!({"type":"message","timestamp":USED,"message":message})
}

fn omp_sessions(home: &Path) -> PathBuf {
    home.join(".omp/agent/sessions")
}

fn packed_scan(home: &Path, previous: &Value, cap: Option<usize>) -> Value {
    let packed = protocol::pack_settled(prints(previous, "omp")).unwrap();
    let input = json!({"kinds":["omp"],"minDateMs":0,"cwd":false,"fingerprints":{"_store": {
        "settledBefore": {"omp": CUTOFF}, "settledSlot": NOW / SLOT_MS, "settledPacked": {"omp": packed},
    }}});
    let request = protocol::parse_request(input.to_string().as_bytes()).unwrap();
    match cap {
        Some(cap) => {
            let bytes = protocol::scan_persistent_bounded_bytes(request, home, &Env::default(), cap);
            assert!(bytes.len() <= cap);
            serde_json::from_slice(&bytes).unwrap()
        }
        None => protocol::scan(&request, home, &Env::default()),
    }
}

const QUIET_OMP_SESSIONS: usize = 60;

#[test]
fn omp_sessions_without_usage_settle_so_their_prints_stay_out_of_the_frame() {
    let home = tempfile::tempdir().unwrap();
    let sessions = omp_sessions(home.path());
    write_old(&sessions.join("2026-11-14T12-00-00_used.jsonl"), &[omp_line(true)]);
    let base = scan(home.path(), "omp", None);
    let base_frame = serde_json::to_vec(&packed_scan(home.path(), &base, None))
        .unwrap()
        .len();

    for n in 0..QUIET_OMP_SESSIONS {
        write_old(
            &sessions.join(format!("2026-11-14T12-{n:02}-00_quiet.jsonl")),
            &[omp_line(false)],
        );
    }
    let recent = sessions.join("2026-11-14T13-00-00_recent.jsonl");
    write_old(&recent, &[omp_line(false)]);
    fs::File::options()
        .write(true)
        .open(&recent)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_millis((CUTOFF + 60_000) as u64))
        .unwrap();
    let first = scan(home.path(), "omp", None);
    let read = prints(&first, "omp");
    assert_eq!(read.len(), QUIET_OMP_SESSIONS + 2);
    assert_eq!(
        read.values().filter(|print| print["newestUsageMs"].is_null()).count(),
        QUIET_OMP_SESSIONS + 1,
        "{first}"
    );

    let whole = packed_scan(home.path(), &first, None);
    let answered = prints(&whole, "omp");
    let full: Vec<&Value> = answered.values().filter(|print| print.get("size").is_some()).collect();
    assert_eq!(
        full.len(),
        1,
        "only the session changed after the cutoff comes back as a full print: {whole}"
    );
    assert_eq!(full[0]["mtimeMs"], CUTOFF + 60_000);
    assert_eq!(
        answered
            .values()
            .filter(|print| print["settledConfirmed"] == true)
            .count(),
        QUIET_OMP_SESSIONS + 1
    );
    assert_eq!(input(&whole), 0);

    let frame = base_frame + QUIET_OMP_SESSIONS * 200 + 1024;
    let bounded = packed_scan(home.path(), &first, Some(frame));
    assert_ne!(bounded["kinds"]["omp"]["partial"], true, "{bounded}");
    assert_eq!(prints(&bounded, "omp").len(), QUIET_OMP_SESSIONS + 2);
}

const RECENT_OMP_SESSIONS: usize = 120;
const COMPACT_CONFIRMATION_BYTES: usize = 100;

fn recent_omp_home() -> (tempfile::TempDir, Value) {
    let home = tempfile::tempdir().unwrap();
    let sessions = omp_sessions(home.path());
    for n in 0..RECENT_OMP_SESSIONS {
        let path = sessions.join(format!("2026-11-14T{:02}-{:02}-00_recent.jsonl", 12 + n / 60, n % 60));
        write_old(&path, &[omp_line(n % 2 == 0)]);
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_millis((CUTOFF + 60_000) as u64))
            .unwrap();
    }
    let first = scan(home.path(), "omp", None);
    assert_eq!(prints(&first, "omp").len(), RECENT_OMP_SESSIONS);
    let first = index_records(home.path(), "omp", &first);
    (home, first)
}

#[test]
fn unchanged_recent_omp_sessions_confirm_compactly_when_their_prints_overflow_the_frame() {
    let (home, first) = recent_omp_home();
    let whole = scan(home.path(), "omp", Some(&first));
    let answered = prints(&whole, "omp");
    assert!(
        answered.values().all(|print| print.get("size").is_some()),
        "recent sessions written after the cutoff come back as full prints: {whole}"
    );
    let whole_bytes = serde_json::to_vec(&whole).unwrap().len();

    let (compact, bytes) = capped_scan(home.path(), "omp", &first, whole_bytes / 2);
    assert_ne!(compact["kinds"]["omp"]["partial"], true, "{compact}");
    assert_eq!(compact["kinds"]["omp"]["state"], "ok");
    assert_eq!(compact["truncated"], false);
    let confirmed = prints(&compact, "omp");
    assert_eq!(confirmed.len(), RECENT_OMP_SESSIONS);
    for (file, print) in confirmed {
        assert_eq!(print, &json!({"settledConfirmed": true}), "{file}");
    }
    let (empty, _) = capped_scan(tempfile::tempdir().unwrap().path(), "omp", &json!({}), whole_bytes);
    let base = serde_json::to_vec(&empty).unwrap().len();
    assert!(
        bytes <= base + RECENT_OMP_SESSIONS * COMPACT_CONFIRMATION_BYTES,
        "{bytes} bytes for {RECENT_OMP_SESSIONS} confirmations over a {base}-byte empty answer"
    );
}

#[test]
fn an_omp_answer_that_overflows_the_frame_even_when_compact_is_marked_partial() {
    let (home, first) = recent_omp_home();
    let cap = RECENT_OMP_SESSIONS * COMPACT_CONFIRMATION_BYTES / 4;
    let (cut, _) = capped_scan(home.path(), "omp", &first, cap);
    assert!(
        cut["kinds"]["omp"]["partial"] == true || cut["truncated"] == true,
        "an answer that cannot carry every confirmation never claims a complete read: {cut}"
    );
}

const UNCHANGED_OMP_SESSIONS: usize = 31;

fn unchanged_omp_home(mtime_ms: i64) -> (tempfile::TempDir, Value) {
    let home = tempfile::tempdir().unwrap();
    let sessions = omp_sessions(home.path());
    for n in 0..UNCHANGED_OMP_SESSIONS - 1 {
        write_at(
            &sessions.join(format!("2026-11-14T12-{n:02}-00_quiet.jsonl")),
            &[omp_line(false)],
            mtime_ms,
        );
    }
    write_at(
        &sessions.join("2026-11-14T13-00-00_used.jsonl"),
        &[omp_line(true)],
        mtime_ms,
    );
    let first = scan(home.path(), "omp", None);
    assert_eq!(prints(&first, "omp").len(), UNCHANGED_OMP_SESSIONS);
    let first = index_records(home.path(), "omp", &first);
    (home, first)
}

#[test]
fn settled_omp_sessions_confirm_compactly_when_an_unpacked_answer_overflows() {
    for (label, mtime, settled) in [
        ("written after the cutoff", CUTOFF + 60_000, 0),
        ("settled", OLD, UNCHANGED_OMP_SESSIONS),
    ] {
        let (home, first) = unchanged_omp_home(mtime);
        let whole = protocol::scan_persistent(
            &request_with("omp", Some(&first), json!({})),
            home.path(),
            &Env::default(),
        );
        let whole_bytes = serde_json::to_vec(&whole).unwrap().len();

        let (under, _) = capped_scan(home.path(), "omp", &first, whole_bytes);
        let sent = prints(&under, "omp");
        assert_eq!(sent.len(), UNCHANGED_OMP_SESSIONS, "{label}");
        assert!(
            sent.values().all(|print| print.get("size").is_some()),
            "{label}: an answer under the frame keeps every full print: {under}"
        );

        let (over, _) = capped_scan(home.path(), "omp", &first, whole_bytes / 2);
        assert_ne!(over["kinds"]["omp"]["partial"], true, "{label}: {over}");
        assert_eq!(over["kinds"]["omp"]["state"], "ok", "{label}");
        assert_eq!(over["truncated"], false, "{label}");
        let confirmed = prints(&over, "omp");
        assert_eq!(confirmed.len(), UNCHANGED_OMP_SESSIONS, "{label}");
        assert!(
            confirmed
                .values()
                .all(|print| print["settledConfirmed"] == true && print.get("size").is_none()),
            "{label}: {over}"
        );
        assert_eq!(
            confirmed
                .values()
                .filter(|print| **print == json!({"settledCheckedSlot": NOW / SLOT_MS, "settledConfirmed": true}))
                .count(),
            settled,
            "{label}: {over}"
        );
    }
}

fn merged_prints(held: &Value, answer: &Value, kind: &str) -> Value {
    let mut merged = held.clone();
    merged["kinds"][kind]["fingerprints"] = held["kinds"][kind]["fingerprints"].clone();
    let saved = merged["kinds"][kind]["fingerprints"].as_object_mut().unwrap();
    for (key, print) in prints(answer, kind) {
        if print["settledConfirmed"] == true {
            if let Some(slot) = print.get("settledCheckedSlot")
                && let Some(old) = saved.get_mut(key)
            {
                old["settledCheckedSlot"] = slot.clone();
            }
        } else {
            saved.insert(key.clone(), print.clone());
        }
    }
    merged
}

fn many_settled_rollouts(home: &Path, count: usize) {
    for index in 0..count {
        let session = format!("{index:08x}-1111-4111-8111-000000000083");
        write_old(
            &codex_path(home, &format!("rollout-2026-11-14T12-00-00-{session}.jsonl")),
            &codex_lines(&session, &[10]),
        );
    }
}

fn packed_codex_scan(home: &Path, held: &Value) -> Value {
    let prints = held["kinds"]["codex"]["fingerprints"].as_object().unwrap();
    let mut store = json!({"settledBefore": {"codex": CUTOFF}, "settledSlot": NOW / SLOT_MS});
    if !prints.is_empty() {
        store["settledPacked"] = json!({"codex": protocol::pack_settled(prints).unwrap()});
    }
    let input = json!({"kinds":["codex"],"minDateMs":0,"fingerprints":{"_store": store, "codex": {}},"cwd":false});
    let request = protocol::parse_request(input.to_string().as_bytes()).unwrap();
    protocol::scan(&request, home, &Env::default())
}

fn passes_until_complete(home: &Path, limit: usize) -> Vec<(usize, bool, bool, u64)> {
    let mut held = json!({"kinds": {"codex": {"fingerprints": {}}}});
    let mut passes = Vec::new();
    for _ in 0..limit {
        let answer = packed_codex_scan(home, &held);
        held = merged_prints(&held, &answer, "codex");
        let complete = answer["truncated"] != true && answer["kinds"]["codex"]["partial"] != true;
        passes.push((
            held["kinds"]["codex"]["fingerprints"].as_object().unwrap().len(),
            answer["truncated"] == true,
            answer["kinds"]["codex"]["partial"] == true,
            input(&answer),
        ));
        if complete {
            break;
        }
    }
    passes
}

#[test]
fn settled_codex_rollouts_past_the_file_cap_let_the_scan_complete() {
    let home = tempfile::tempdir().unwrap();
    let count = collector::MAX_FILES + 500;
    many_settled_rollouts(home.path(), count);
    let passes = passes_until_complete(home.path(), 4);
    let last = passes.last().unwrap();
    assert!(!last.1 && !last.2, "the source stays partial: {passes:?}");
    assert_eq!(last.0, count, "{passes:?}");
    let delivered: u64 = passes.iter().map(|pass| pass.3).sum();
    assert_eq!(delivered, count as u64 * 10, "{passes:?}");
}

#[test]
fn settled_codex_rollouts_under_the_file_cap_complete_in_one_pass() {
    let home = tempfile::tempdir().unwrap();
    let count = collector::MAX_FILES / 4;
    many_settled_rollouts(home.path(), count);
    let passes = passes_until_complete(home.path(), 2);
    assert_eq!(passes.len(), 1, "{passes:?}");
    assert_eq!(passes[0].0, count);
    assert_eq!(passes[0].3, count as u64 * 10);
}

fn other_root_rollouts(home: &Path) -> usize {
    let roots = [
        home.join(".codex-t3/work/sessions/2026/11/14"),
        home.join(".ccs/codex-instances/alt/sessions/2026/11/14"),
    ];
    let mut written = 0;
    for (root_index, root) in roots.iter().enumerate() {
        for index in 0..3 {
            let session = format!("{:08x}-2222-4222-8222-000000000083", root_index * 16 + index);
            write_old(
                &root.join(format!("rollout-2026-11-14T12-00-00-{session}.jsonl")),
                &codex_lines(&session, &[10]),
            );
            written += 1;
        }
    }
    written
}

#[test]
fn settled_codex_rollouts_past_the_file_cap_complete_beside_t3_and_instance_roots() {
    let home = tempfile::tempdir().unwrap();
    let count = collector::MAX_FILES + 500;
    many_settled_rollouts(home.path(), count);
    let others = other_root_rollouts(home.path());
    let passes = passes_until_complete(home.path(), 4);
    let last = passes.last().unwrap();
    assert!(!last.1 && !last.2, "the source stays partial: {passes:?}");
    assert_eq!(last.0, count + others, "{passes:?}");
    let delivered: u64 = passes.iter().map(|pass| pass.3).sum();
    assert_eq!(delivered, (count + others) as u64 * 10, "{passes:?}");
}

#[test]
fn settled_codex_rollouts_under_the_file_cap_complete_beside_t3_and_instance_roots_in_one_pass() {
    let home = tempfile::tempdir().unwrap();
    let count = collector::MAX_FILES / 4;
    many_settled_rollouts(home.path(), count);
    let others = other_root_rollouts(home.path());
    let passes = passes_until_complete(home.path(), 2);
    assert_eq!(passes.len(), 1, "{passes:?}");
    assert_eq!(passes[0].0, count + others);
    assert_eq!(passes[0].3, (count + others) as u64 * 10);
}

#[test]
fn claude_candidate_closure_unsets_transitive_members_without_touching_unrelated_or_mirror_settled() {
    let home = tempfile::tempdir().unwrap();
    let projects = home.path().join(".claude/projects");
    let a = projects.join("-home-u-a/alpha.jsonl");
    let b = projects.join("-home-u-b/beta.jsonl");
    let c = projects.join("-home-u-c/gamma.jsonl");
    let d = projects.join("-home-u-d/delta.jsonl");
    let mirror = projects.join("ssh-0123456789abcdef0123456789abcdef0123/alpha.jsonl");
    write_old(&a, &[claude_line("m1"), claude_line("m2")]);
    write_old(&b, &[claude_line("m1"), claude_line("m2")]);
    write_old(&c, &[claude_line("m9")]);
    write_old(&d, &[claude_line("m4")]);
    write_old(&mirror, &[claude_line("m8")]);

    let first = scan(home.path(), "claude", None);
    assert_eq!(input(&first), 500);
    let settled = scan(home.path(), "claude", Some(&first));
    assert_eq!(input(&settled), 0);
    for path in [&a, &b, &c, &d, &mirror] {
        let key = aac_usage::util::filekey("claude", &aac_usage::util::realpath(path));
        assert_eq!(
            prints(&settled, "claude")[&key]["settledCheckedSlot"],
            NOW / SLOT_MS,
            "{path:?} did not settle"
        );
    }

    let u_name = projects.join("-home-u-new1/alpha.jsonl");
    let u_bytes = projects.join("-home-u-new2/epsilon.jsonl");
    write_old(&u_name, &[claude_line("m1")]);
    write_old(&u_bytes, &[claude_line("m4")]);

    let after = scan(home.path(), "claude", Some(&settled));
    assert_eq!(input(&after), 300);
    let fresh = prints(&after, "claude");
    let key_a = aac_usage::util::filekey("claude", &aac_usage::util::realpath(&a));
    let key_b = aac_usage::util::filekey("claude", &aac_usage::util::realpath(&b));
    let key_c = aac_usage::util::filekey("claude", &aac_usage::util::realpath(&c));
    let key_d = aac_usage::util::filekey("claude", &aac_usage::util::realpath(&d));
    let key_m = aac_usage::util::filekey("claude", &aac_usage::util::realpath(&mirror));
    let key_un = aac_usage::util::filekey("claude", &aac_usage::util::realpath(&u_name));
    let key_ub = aac_usage::util::filekey("claude", &aac_usage::util::realpath(&u_bytes));

    for key in [&key_a, &key_b, &key_un, &key_d, &key_ub] {
        assert!(fresh[key].is_object(), "the Claude print for {key} exists");
        assert!(fresh[key]["settledCheckedSlot"].is_null(), "{key} stayed settled");
    }
    assert_eq!(fresh[&key_a]["claudeGroup"], fresh[&key_b]["claudeGroup"]);
    assert_eq!(fresh[&key_a]["claudeGroup"], fresh[&key_un]["claudeGroup"]);
    assert_eq!(fresh[&key_d]["claudeGroup"], fresh[&key_ub]["claudeGroup"]);
    assert_ne!(fresh[&key_a]["claudeGroup"], fresh[&key_d]["claudeGroup"]);
    assert_eq!(fresh[&key_c]["settledCheckedSlot"], NOW / SLOT_MS);
    assert_eq!(fresh[&key_m]["settledCheckedSlot"], NOW / SLOT_MS);
}

#[test]
fn unchanged_omp_sessions_whose_record_answer_was_lost_reread_once_and_then_confirm_compactly() {
    let home = tempfile::tempdir().unwrap();
    let sessions = omp_sessions(home.path());
    for n in 0..RECENT_OMP_SESSIONS {
        let path = sessions.join(format!("2026-11-14T{:02}-{:02}-00_recent.jsonl", 12 + n / 60, n % 60));
        write_at(&path, &[omp_line(n % 2 == 0)], CUTOFF + 60_000);
    }
    let first = scan(home.path(), "omp", None);
    let initial_input = input(&first);
    assert_eq!(initial_input, (RECENT_OMP_SESSIONS as u64 / 2) * 100);
    let _lost_answer = index_records(home.path(), "omp", &first);
    let rec_dir = home
        .path()
        .join(".ccs/analytics-records-v1")
        .join(aac_usage::kind_folder("omp"));
    let before_recs: Vec<PathBuf> = fs::read_dir(&rec_dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("rec"))
        .collect();
    assert_eq!(before_recs.len(), RECENT_OMP_SESSIONS / 2);
    for path in &before_recs {
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_millis(OLD as u64))
            .unwrap();
    }

    let whole_bytes = serde_json::to_vec(&scan(home.path(), "omp", Some(&first)))
        .unwrap()
        .len();
    let frame_cap = whole_bytes * 2;
    let (reread, reread_bytes) = capped_scan(home.path(), "omp", &first, frame_cap);
    assert!(reread_bytes <= frame_cap);
    assert_ne!(reread["kinds"]["omp"]["partial"], true, "{reread}");
    assert_eq!(reread["truncated"], false);
    assert_eq!(
        input(&reread),
        0,
        "evidence-only re-read keeps central totals unchanged"
    );
    assert_eq!(prints(&reread, "omp").len(), RECENT_OMP_SESSIONS);
    assert_eq!(
        prints(&reread, "omp")
            .values()
            .filter(|print| print["recorded"] == true)
            .count(),
        RECENT_OMP_SESSIONS / 2
    );
    let rewritten = before_recs
        .iter()
        .filter(|path| {
            fs::metadata(path)
                .unwrap()
                .modified()
                .unwrap()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_millis() as i64
                > OLD
        })
        .count();
    assert_eq!(
        rewritten,
        RECENT_OMP_SESSIONS / 2,
        "every unconfirmed file was re-read once"
    );

    let synced = merged_prints(&first, &reread, "omp");
    let mut steady_req = request_with("omp", Some(&synced), json!({}));
    steady_req.line_budget = Some(1);
    let steady_bytes =
        protocol::scan_persistent_bounded_bytes(steady_req, home.path(), &Env::default(), whole_bytes / 2);
    assert!(steady_bytes.len() <= whole_bytes / 2);
    let steady: Value = serde_json::from_slice(&steady_bytes).unwrap();
    assert_ne!(steady["kinds"]["omp"]["partial"], true, "{steady}");
    assert_eq!(
        steady["truncated"], false,
        "pass after recovery reads 0 files: {steady}"
    );
    assert_eq!(input(&steady), 0);
    let confirmed = prints(&steady, "omp");
    assert_eq!(confirmed.len(), RECENT_OMP_SESSIONS);
    for (file, print) in confirmed {
        assert_eq!(print, &json!({"settledConfirmed": true}), "{file}");
    }
}
