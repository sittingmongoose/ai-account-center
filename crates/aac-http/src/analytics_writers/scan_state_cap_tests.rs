use super::*;

const HOST: &str = "fixture";
const SETTLED_BEFORE: u64 = 1_000_000;
const NOW: i64 = 2_000_000;

fn store(home: &std::path::Path) -> Engine {
    aac_store::ops::open_engine(&home.join("store").to_string_lossy(), None, None)
        .expect("open fixture store")
}

fn key(tag: &str, n: u64) -> String {
    aac_usage::util::sha256_hex(format!("{tag}-{n}").as_bytes())
}

fn settled_print(n: u64) -> Value {
    json!({
        "size": 4_000 + n,
        "mtimeMs": 500_000 + n,
        "head": aac_usage::util::sha256_hex(format!("head-{n}").as_bytes()),
        "tail": aac_usage::util::sha256_hex(format!("tail-{n}").as_bytes()),
        "fileIdentity": format!("fd00:{n:x}"),
        "pathKey": key("path", n),
        "newestUsageMs": null,
        "settledCheckedSlot": 3,
    })
}

fn open_print(n: u64) -> Value {
    json!({
        "size": 9_000 + n,
        "mtimeMs": 1_900_000 + n,
        "head": aac_usage::util::sha256_hex(format!("open-head-{n}").as_bytes()),
        "tail": aac_usage::util::sha256_hex(format!("open-tail-{n}").as_bytes()),
        "fileIdentity": format!("fd01:{n:x}"),
        "pathKey": key("open-path", n),
        "newestUsageMs": 1_900_000 + n,
    })
}

fn prints(settled: u64, open: u64) -> Map<String, Value> {
    let mut prints = Map::new();
    for n in 0..settled {
        prints.insert(key("settled", n), settled_print(n));
    }
    for n in 0..open {
        prints.insert(key("open", n), open_print(n));
    }
    prints
}

fn answer(kind: &str, prints: &Map<String, Value>) -> Value {
    json!({"kinds": {kind: {"state": "ok", "fingerprints": prints}}, "rows": []})
}

fn pass(
    store: &Engine,
    kind: &str,
    prints: &Map<String, Value>,
    settled: &HashMap<String, u64>,
    limits: Option<Limits>,
) -> Result<Written> {
    let mut checkpoint = Checkpoint::load(store, HOST).expect("load checkpoint");
    if let Some(limits) = limits {
        checkpoint.limits = limits;
    }
    let kinds = [kind.to_owned()];
    checkpoint
        .requests(store, HOST, json!({}), &kinds, settled, NOW)
        .expect("requests");
    let changed = checkpoint
        .change(store, HOST, 0, None, |change| {
            let mut cache = change.tool(kind)?;
            change.apply(
                kind,
                &mut cache,
                &mut Answer::from_value(&answer(kind, prints)),
                true,
            )?;
            change.put(kind, cache)?;
            Ok(((), true))
        })
        .expect("change checkpoint");
    changed
        .saved
        .expect("an applied answer saves")
        .map(|(written, _)| written)
}

fn settle(kind: &str) -> HashMap<String, u64> {
    [(kind.to_owned(), SETTLED_BEFORE)].into_iter().collect()
}

fn parts(store: &Engine) -> BTreeMap<String, Value> {
    let mut parts = BTreeMap::new();
    analytics_cache::rewrite_prefixed(store, &[&format!("live/scanner2/{HOST}/")], |key, bytes| {
        parts.insert(
            key.to_owned(),
            serde_json::from_slice(bytes).expect("part json"),
        );
        Ok(None)
    })
    .expect("read parts");
    parts
}

fn part_bytes(store: &Engine) -> BTreeMap<String, Vec<u8>> {
    let mut parts = BTreeMap::new();
    analytics_cache::rewrite_prefixed(store, &["live/scanner2/"], |key, bytes| {
        parts.insert(key.to_owned(), bytes.to_vec());
        Ok(None)
    })
    .expect("read parts");
    parts
}

fn held(store: &Engine, kind: &str) -> Value {
    let mut checkpoint = Checkpoint::load(store, HOST).expect("load checkpoint");
    checkpoint
        .prints(store, HOST, kind)
        .expect("prints")
        .to_value()
}

fn sorted(prints: &Map<String, Value>) -> Value {
    let mut keys: Vec<&String> = prints.keys().collect();
    keys.sort();
    Value::Object(
        keys.into_iter()
            .map(|key| (key.clone(), prints[key].clone()))
            .collect(),
    )
}

#[test]
fn settled_prints_are_kept_packed_in_their_part_and_read_back_whole() {
    let home = tempfile::tempdir().expect("home");
    let store = store(home.path());
    let all = prints(200, 12);
    pass(&store, "omp", &all, &settle("omp"), None).expect("saved");

    let mut full = 0;
    let mut packed = 0;
    for (key, part) in parts(&store) {
        if key.matches('/').count() != 4 {
            continue;
        }
        for (file, print) in part["fingerprints"].as_object().expect("prints") {
            assert!(
                !scan_print::settled(&Print::from_value(print).fields(), SETTLED_BEFORE as i64),
                "a settled print is still stored in full in {key}: {file}"
            );
            full += 1;
        }
        if let Some(text) = part["settledPacked"].as_str() {
            packed += unpack_settled(text).expect("packed prints").len();
        }
    }
    assert_eq!((full, packed), (12, 200));
    assert_eq!(held(&store, "omp"), sorted(&all));
    assert_eq!(
        Cache::load(&store, HOST).expect("whole").fingerprints["omp"].to_value(),
        sorted(&all)
    );
    let mut checkpoint = Checkpoint::load(&store, HOST).expect("load checkpoint");
    let order: Vec<(u32, Arc<str>)> = checkpoint
        .prints(&store, HOST, "omp")
        .expect("prints")
        .keys()
        .map(|key| (bucket(key), Arc::clone(key)))
        .collect();
    assert!(
        order.windows(2).all(|pair| pair[0] < pair[1]),
        "prints are not in bucket then key order, as full parts gave them"
    );
    assert_eq!(
        pass(&store, "omp", &all, &settle("omp"), None)
            .expect("saved again")
            .keys,
        0,
        "packing the same prints again changed the stored bytes"
    );
}

#[test]
fn a_part_written_in_full_reads_the_same_and_is_packed_on_the_next_save() {
    let home = tempfile::tempdir().expect("home");
    let store = store(home.path());
    let all = prints(120, 6);
    pass(&store, "omp", &all, &HashMap::new(), None).expect("saved in full");
    let before = parts(&store);
    assert!(
        before
            .values()
            .all(|part| part.get("settledPacked").is_none()),
        "no settle cutoff yet, so nothing is packed"
    );
    assert_eq!(held(&store, "omp"), sorted(&all));

    pass(&store, "omp", &all, &settle("omp"), None).expect("migrated");
    assert!(
        parts(&store)
            .values()
            .any(|part| part.get("settledPacked").is_some())
    );
    assert_eq!(held(&store, "omp"), sorted(&all));
}

#[test]
fn the_packing_cutoff_only_moves_forward_so_a_missing_settle_hour_rewrites_nothing() {
    let home = tempfile::tempdir().expect("home");
    let store = store(home.path());
    let all = prints(150, 4);
    pass(&store, "omp", &all, &settle("omp"), None).expect("packed");
    let packed = part_bytes(&store);
    let written = pass(&store, "omp", &all, &HashMap::new(), None).expect("no settle hours");
    assert_eq!(
        written.keys, 0,
        "a pass without settle hours unpacked the state"
    );
    assert_eq!(part_bytes(&store), packed);
    let lower = [("omp".to_owned(), 1)].into_iter().collect();
    assert_eq!(
        pass(&store, "omp", &all, &lower, None)
            .expect("an earlier settle hour")
            .keys,
        0
    );
}

#[test]
fn claude_identities_of_packed_prints_reach_the_kept_rows() {
    let home = tempfile::tempdir().expect("home");
    let store = store(home.path());
    let mut all = prints(40, 2);
    for (n, print) in all.values_mut().enumerate() {
        print["claudeName"] = json!(format!("name-{}", n % 5));
        print["claudeMirror"] = json!(n % 3 == 0);
    }
    let mut checkpoint = Checkpoint::load(&store, HOST).expect("load");
    let kinds = ["claude".to_owned()];
    checkpoint
        .requests(&store, HOST, json!({}), &kinds, &settle("claude"), NOW)
        .expect("requests");
    let changed = checkpoint
        .change(&store, HOST, 0, Some("claude"), |change| {
            let mut cache = change.tool("claude")?;
            change.apply(
                "claude",
                &mut cache,
                &mut Answer::from_value(&answer("claude", &all)),
                true,
            )?;
            change.put("claude", cache)?;
            Ok(((), true))
        })
        .expect("change");
    changed.saved.expect("saved").expect("written");
    assert!(
        parts(&store)
            .values()
            .any(|part| part.get("settledPacked").is_some())
    );
    let (_, _, identities) =
        read_kept(&store, &changed.kept_parts.expect("kept parts")).expect("read kept");
    assert_eq!(identities.len(), all.len());
    for (n, file) in all.keys().enumerate() {
        let expected = (format!("name-{}", n % 5), n % 3 == 0);
        assert_eq!(
            identities
                .get(file)
                .map(|(name, mirror)| (name.to_owned(), mirror)),
            Some(expected),
            "{file}"
        );
    }
}

#[test]
fn settled_prints_past_the_old_hundred_thousand_print_cap_are_saved() {
    let home = tempfile::tempdir().expect("home");
    let store = store(home.path());
    let count = CACHE_ROWS as u64 + 500;
    let mut all = Map::new();
    for n in 0..count {
        all.insert(
            key("many", n),
            json!({"size": n, "mtimeMs": 1_000 + n % 1_000, "pathKey": key("p", n), "newestUsageMs": null}),
        );
    }
    let written = pass(&store, "omp", &all, &settle("omp"), None);
    assert!(
        written.is_ok(),
        "a computer with {count} settled prints froze: {written:?}"
    );
    assert_eq!(
        held(&store, "omp").as_object().map(Map::len),
        Some(count as usize)
    );
}

fn refused(written: Result<Written>, what: &str) {
    let error = written.expect_err(what);
    assert_eq!(error.code, "source_limit", "{what}: {error:?}");
}

#[test]
fn past_any_cap_the_save_is_refused_and_the_stored_state_is_unchanged() {
    let home = tempfile::tempdir().expect("home");
    let store = store(home.path());
    pass(&store, "omp", &prints(20, 3), &settle("omp"), None).expect("first save");
    let before = part_bytes(&store);
    let grown = prints(30, 6);
    let limits = |change: fn(&mut Limits)| {
        let mut limits = LIMITS;
        change(&mut limits);
        Some(limits)
    };

    refused(
        pass(
            &store,
            "omp",
            &grown,
            &settle("omp"),
            limits(|l| l.prints = 35),
        ),
        "30 packed and 6 open prints over a 35 print cap",
    );
    let settled_bytes = {
        let refs: Vec<(Arc<str>, Print)> = (0..30)
            .map(|n| {
                (
                    Arc::from(key("settled", n).as_str()),
                    Print::from_value(&settled_print(n)),
                )
            })
            .collect();
        let mut by_bucket: BTreeMap<u32, Vec<(&Arc<str>, &Print)>> = BTreeMap::new();
        for (key, print) in &refs {
            by_bucket.entry(bucket(key)).or_default().push((key, print));
        }
        by_bucket
            .into_values()
            .map(|prints| PartPrintRefs::split(prints, SETTLED_BEFORE as i64).packed_len())
            .sum::<usize>()
    };
    refused(
        pass(&store, "omp", &grown, &settle("omp"), {
            let mut limits = LIMITS;
            limits.settled_bytes = settled_bytes - 1;
            Some(limits)
        }),
        "packed bytes one over their cap",
    );
    assert_eq!(
        part_bytes(&store),
        before,
        "a refused save changed the store"
    );

    let mut limits = LIMITS;
    limits.settled_bytes = settled_bytes;
    limits.prints = 36;
    pass(&store, "omp", &grown, &settle("omp"), Some(limits)).expect("exactly at every cap");
    assert_eq!(held(&store, "omp"), sorted(&grown));
}

const HISTORY_CHECKPOINT: &str = "history/0/fixture/omp";

fn import_cache(fingerprints: Fingerprints, settled: &HashMap<String, u64>) -> Cache {
    let mut cache = Cache {
        fingerprints,
        ..Cache::default()
    };
    cache.note_settled(settled);
    cache
}

fn import_row(kind: &str, file: &str) -> ScanRow {
    ScanRow::from_value(
        &json!({"k": kind, "f": file, "s": "01a10000-0000-7000-8000-000000000001",
            "m": "fixture-model", "p": "fixture-provider", "h": "2026-11-19T10:00:00.000Z",
            "a": 1_797_000_000_000i64, "z": 1_797_000_100_000i64,
            "i": 10, "o": 1, "cr": 0, "cw": 0, "c": 0.25, "n": 1}),
        &mut Interner::default(),
    )
}

fn stored_body(store: &Engine, key: &str) -> Value {
    let bytes = analytics_cache::get(store, key)
        .expect("read the checkpoint")
        .expect("the import stored its checkpoint");
    serde_json::from_slice(&bytes).expect("checkpoint json")
}

fn checkpoint_parts(body: &Value) -> &Map<String, Value> {
    body.get("parts")
        .and_then(Value::as_object)
        .unwrap_or_else(|| {
            panic!(
                "the checkpoint has no parts, so the import stored it raw: revision {:?}",
                body.get("_nativeRevision")
            )
        })
}

fn packed_total(body: &Value) -> usize {
    checkpoint_parts(body)
        .values()
        .filter_map(|part| part["settledPacked"].as_str())
        .map(|text| unpack_settled(text).expect("packed prints").len())
        .sum()
}

fn full_total(body: &Value) -> usize {
    checkpoint_parts(body)
        .values()
        .map(|part| part["fingerprints"].as_object().expect("prints").len())
        .sum()
}

#[test]
fn a_historical_checkpoint_keeps_the_settled_prints_packed_and_reads_them_back() {
    let home = tempfile::tempdir().expect("home");
    let store = store(home.path());
    let all = prints(200, 12);
    let mut cache = import_cache(
        Fingerprints::from_value(&json!({ "omp": all })),
        &settle("omp"),
    );
    cache.rows = all.keys().map(|file| import_row("omp", file)).collect();
    let bytes = cache.encode().expect("the import saves its checkpoint");
    analytics_cache::put(&store, HISTORY_CHECKPOINT, &bytes).expect("stored");
    let body = stored_body(&store, HISTORY_CHECKPOINT);
    assert_eq!(
        (full_total(&body), packed_total(&body)),
        (12, 200),
        "the import stored every print in full instead of packing the settled ones"
    );
    let read = Cache::decode(&bytes).expect("read back");
    assert_eq!(read.fingerprints["omp"].to_value(), sorted(&all));
    assert_eq!(
        read.rows.len(),
        all.len(),
        "the checkpoint lost rows on the way back"
    );
    assert_eq!(
        read.settled_before.get("omp").copied(),
        Some(SETTLED_BEFORE),
        "the checkpoint lost its settle line, so the next pass would unpack everything"
    );
}

#[test]
fn a_historical_checkpoint_an_older_version_began_is_read_and_carried_on() {
    #[derive(Serialize)]
    struct Older<'a> {
        #[serde(rename = "_nativeRevision")]
        revision: u8,
        fingerprints: &'a Fingerprints,
        rows: &'a [ScanRow],
        srows: &'a [ScanRow],
        states: &'a Map<String, Value>,
    }
    let home = tempfile::tempdir().expect("home");
    let store = store(home.path());
    let all = prints(20, 3);
    let cache = Cache {
        fingerprints: Fingerprints::from_value(&json!({ "omp": all })),
        rows: all.keys().map(|file| import_row("omp", file)).collect(),
        ..Cache::default()
    };
    let older = serde_json::to_vec(&Older {
        revision: 1,
        fingerprints: &cache.fingerprints,
        rows: &cache.rows,
        srows: &cache.srows,
        states: &cache.states,
    })
    .expect("the body an older dashboard wrote");
    analytics_cache::put(&store, HISTORY_CHECKPOINT, &older).expect("stored");
    let started = stored_body(&store, HISTORY_CHECKPOINT);
    let read = Cache::decode(
        &analytics_cache::get(&store, HISTORY_CHECKPOINT)
            .expect("read")
            .expect("stored"),
    )
    .expect("a checkpoint an older version began is read");
    assert_eq!(read.fingerprints["omp"].to_value(), sorted(&all));
    assert_eq!(read.rows.len(), all.len());
    let carried = read.encode().expect("the import carries on");
    let again = Cache::decode(&carried).expect("read back what the import wrote");
    assert_eq!(again.fingerprints["omp"].to_value(), sorted(&all));
    assert_eq!(
        again.rows.len(),
        all.len(),
        "the carried checkpoint lost rows"
    );
    assert_eq!(
        started["fingerprints"]["omp"].as_object().map(Map::len),
        Some(all.len()),
        "the older body did not hold the prints in full, so this is not its form"
    );
}

#[test]
fn a_historical_checkpoint_of_67_500_real_size_files_is_saved_and_read_back() {
    let home = tempfile::tempdir().expect("home");
    let store = store(home.path());
    let count = 67_500usize;
    let kind = super::ledger_tests::KIND;
    let fingerprints = super::ledger_tests::real_size_prints(count);
    let rows: Vec<ScanRow> = fingerprints[kind]
        .keys()
        .map(|file| import_row(kind, file))
        .collect();
    let settled = [(kind.to_owned(), super::ledger_tests::SETTLED_BEFORE)]
        .into_iter()
        .collect();
    let mut cache = import_cache(fingerprints, &settled);
    cache.rows = rows;
    let started = std::time::Instant::now();
    let bytes = cache
        .encode()
        .expect("an import of 67,500 real-size files completes inside today's limits");
    analytics_cache::put(&store, HISTORY_CHECKPOINT, &bytes).expect("stored");
    let read = Cache::decode(&bytes).expect("read back");
    let body = stored_body(&store, HISTORY_CHECKPOINT);
    println!(
        "{count} real-size files: checkpoint {} B in {:.1} s, {} settled prints packed into {} B, {} full prints and rows",
        bytes.len(),
        started.elapsed().as_secs_f64(),
        packed_total(&body),
        checkpoint_parts(&body)
            .values()
            .filter_map(|part| part["settledPacked"].as_str())
            .map(|text| text.len())
            .sum::<usize>(),
        full_total(&body)
    );
    assert_eq!(read.fingerprints[kind].len(), count);
    assert_eq!(read.rows.len(), count);
    assert_eq!(read.srows.len(), 0);
}

use std::sync::Arc;

fn stamp(at: i64) -> Arc<str> {
    let iso = aac_num::ecma::to_iso_string(at).expect("an instant's text");
    Arc::from(format!("{} {}", &iso[..10], &iso[11..16]))
}

fn at(text: &str) -> i64 {
    aac_views::js::parse_date(text)
        .expect("an instant")
        .expect("an instant")
}

fn scan_row(kind: &str, file: &str, hour: Option<Arc<str>>, session: Option<&str>) -> ScanRow {
    ScanRow {
        kind: Arc::from(kind),
        file: Arc::from(file),
        model: Arc::from("model-nine"),
        provider: Some(Arc::from("google")),
        hour,
        session: session.map(Arc::from),
        first: None,
        last: None,
        tokens: [1_000, 200, 0, 3_000],
        cost: 0.0,
        events: 1,
        cost_basis: None,
    }
}

#[test]
fn a_world_where_one_session_in_ten_has_been_in_use_for_sixty_days_stays_in_budget() {
    let now = at("2027-01-01T00:00:00Z");
    let day = 24 * 3_600_000i64;
    let mut rows = Vec::new();
    let mut srows = Vec::new();
    for n in 0..10_000i64 {
        let file = format!("session-{n}.jsonl");
        if n % 10 == 0 {
            for back in (1..=60).rev() {
                rows.push(scan_row(
                    "omp",
                    &file,
                    Some(stamp(now - back * day)),
                    Some(&file),
                ));
            }
            let mut session = scan_row("omp", &file, None, Some(&file));
            session.first = Some(now - 60 * day);
            session.last = Some(now - 3_600_000);
            srows.push(session);
        } else {
            rows.push(scan_row(
                "omp",
                &file,
                Some(stamp(now - 2 * day)),
                Some(&file),
            ));
            let mut session = scan_row("omp", &file, None, Some(&file));
            session.first = Some(now - 2 * day);
            session.last = Some(now - 2 * day);
            srows.push(session);
        }
    }
    let hours = rows.len();
    let window = |rows: &Vec<ScanRow>, srows: &Vec<ScanRow>| {
        let mut window = Window::new(now - 31 * day);
        window
            .filter(rows.clone(), srows.clone(), Vec::new(), Vec::new(), |_| {
                true
            })
            .0
            .len()
    };
    let mut best = u128::MAX;
    let mut kept = 0usize;
    for _ in 0..5 {
        let started = std::time::Instant::now();
        kept = window(&rows, &srows);
        best = best.min(started.elapsed().as_nanos());
    }
    println!(
        "MEASURE world_hours={hours} kept_hours={kept} sessions={} ns={best}",
        srows.len()
    );
    assert!(
        kept < CACHE_ROWS,
        "a world with long sessions holds {kept} hours, past the {CACHE_ROWS} limit"
    );
}

#[test]
fn an_old_hour_without_a_session_name_stays_with_the_only_session_of_its_file_and_else_goes() {
    let now = at("2027-01-01T00:00:00Z");
    let cutoff = now - 31 * 24 * 3_600_000;
    let recent = now - 3_600_000;
    let old = now - 40 * 24 * 3_600_000;
    let mut sessions = Vec::new();
    for (file, name) in [("one", "s-one"), ("two", "s-two"), ("two", "s-three")] {
        let mut row = scan_row("omp", &format!("{file}.jsonl"), None, Some(name));
        row.first = Some(recent);
        row.last = Some(recent);
        sessions.push(row);
    }
    let hours = vec![
        scan_row("omp", "one.jsonl", Some(stamp(old)), None),
        scan_row("omp", "two.jsonl", Some(stamp(old)), None),
    ];
    let mut window = Window::new(cutoff);
    let (kept, kept_sessions, _) = window.filter(hours, sessions, Vec::new(), Vec::new(), |_| true);
    assert_eq!(kept_sessions.len(), 3, "every session is in use");
    assert_eq!(kept.len(), 1, "one file names one session, the other two");
    assert_eq!(&*kept[0].file, "one.jsonl");
}

#[test]
fn each_session_of_one_file_keeps_its_own_old_hours_and_an_ended_one_keeps_none() {
    let now = at("2027-01-01T00:00:00Z");
    let cutoff = now - 31 * 24 * 3_600_000;
    let recent = now - 3_600_000;
    let old = now - 40 * 24 * 3_600_000;
    let mut live = scan_row("omp", "three.jsonl", None, Some("live"));
    live.first = Some(old);
    live.last = Some(recent);
    let mut ended = scan_row("omp", "three.jsonl", None, Some("ended"));
    ended.first = Some(old);
    ended.last = Some(old);
    let hours = vec![
        scan_row("omp", "three.jsonl", Some(stamp(old)), Some("live")),
        scan_row("omp", "three.jsonl", Some(stamp(old)), Some("ended")),
    ];
    let mut window = Window::new(cutoff);
    let (kept, kept_sessions, dropped) =
        window.filter(hours, vec![live, ended], Vec::new(), Vec::new(), |_| true);
    assert_eq!(kept_sessions.len(), 1, "the ended session leaves");
    assert_eq!(
        kept.len(),
        1,
        "the hour of the ended session leaves with it"
    );
    assert_eq!(kept[0].session.as_deref(), Some("live"));
    assert!(dropped, "a held row left, so a pass has work to save");
}

fn rev_hours_after(clutter: usize) -> (usize, usize, bool) {
    let lab = tempfile::tempdir().expect("home");
    let home = lab.path();
    for (place, session) in [
        (".codex", "aaaaaaaa-0000-0000-0000-000000000001"),
        (".codex-lean/one", "bbbbbbbb-0000-0000-0000-000000000002"),
    ] {
        let sessions = home.join(place).join("sessions");
        std::fs::create_dir_all(&sessions).expect("sessions");
        std::fs::write(home.join(place).join("config.toml"), "").expect("config");
        let at = "2026-10-01T15:05:00Z";
        let lines = [
            json!({"timestamp": at, "type": "session_meta", "payload": {"id": session, "model_provider": "openai", "cwd": "/home/u/proj"}}),
            json!({"timestamp": at, "type": "turn_context", "payload": {"model": "gpt-6.1-sol"}}),
            json!({"timestamp": at, "type": "event_msg", "payload": {"type": "token_count", "info": {
                "total_token_usage": {"input_tokens": 100, "cached_input_tokens": 0, "output_tokens": 10},
                "last_token_usage": {"input_tokens": 100, "cached_input_tokens": 0, "output_tokens": 10}}}}),
        ];
        let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
        std::fs::write(
            sessions.join(format!("rollout-2026-10-01T15-00-00-{session}.jsonl")),
            text,
        )
        .expect("rollout");
    }
    let scan = |prior: Option<&Value>| {
        let mut body =
            json!({"kinds": ["codex"], "minDateMs": 1_790_000_000_000u64, "deadlineMs": 60_000});
        if let Some(prior) = prior {
            body["fingerprints"] = json!({"codex": prior["kinds"]["codex"]["fingerprints"]});
        }
        let request =
            aac_usage::protocol::parse_request(body.to_string().as_bytes()).expect("request");
        aac_usage::protocol::scan(&request, home, &aac_usage::discover::Env::new())
    };
    let mut cache = Cache::default();
    let first = scan(None);
    assert!(cache.apply_value("codex", &first, true, 0));
    let before = cache.rows.len();
    for n in 0..clutter {
        std::fs::create_dir_all(home.join(format!(".cache/tool-{n:04}"))).expect("clutter");
    }
    let second = scan(Some(&first));
    let parsed = super::super::Answer::from_value(&second);
    let (state, _) = super::super::scan_state(&parsed, "codex", true);
    let complete = state == "ok";
    cache.apply_value("codex", &second, complete, 0);
    println!(
        "RESULT {clutter} folders in .cache: held hour rows {before} then {}, the source reads {state}",
        cache.rows.len()
    );
    (before, cache.rows.len(), complete)
}

#[test]
fn rev_hours_of_a_home_the_search_no_longer_reaches_stay() {
    let (before, after, complete) = rev_hours_after(600);
    assert!(
        after == before,
        "{before} then {after}, complete {complete}"
    );
}

#[test]
fn rev_hours_neighbour_a_small_cache_folder_takes_nothing() {
    let (before, after, complete) = rev_hours_after(300);
    assert_eq!((before, after, complete), (2, 2, true));
}
