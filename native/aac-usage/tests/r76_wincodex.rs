use aac_usage::{collector::Collector, discover::Env, prior::PriorState, protocol, read::codex};
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

const AT: &str = "2026-11-20T20:00:00Z";

fn session_id(index: usize) -> String {
    format!("00000000-0000-4000-8000-{index:012}")
}

fn write_rollout(home: &Path, index: usize, turns: u64) -> PathBuf {
    let id = session_id(index);
    let day = home
        .join(".codex/sessions/2026/11")
        .join(format!("{:02}", 10 + index % 4));
    fs::create_dir_all(&day).unwrap();
    let path = day.join(format!("rollout-2026-11-20T20-00-{:02}-{id}.jsonl", index % 60));
    let mut body = String::new();
    body.push_str(&format!(
        "{}\n",
        json!({"timestamp": AT, "type": "session_meta", "payload": {"id": id, "model_provider": "openai"}})
    ));
    body.push_str(&format!(
        "{}\n",
        json!({"timestamp": AT, "type": "turn_context", "payload": {"model": "gpt-6.1-sol"}})
    ));
    for turn in 1..=turns {
        let input = turn * (100 + index as u64);
        body.push_str(&format!(
            "{}\n",
            json!({"timestamp": AT, "type": "event_msg", "payload": {"type": "token_count", "info": {
                "total_token_usage": {"input_tokens": input, "output_tokens": turn}
            }}})
        ));
    }
    fs::write(&path, body).unwrap();
    aac_usage::util::realpath(&path)
}

fn store() -> Value {
    json!({"settledBefore": {"codex": 0}, "settledSlot": 1})
}

fn scan(home: &Path, prints: &Map<String, Value>, line_budget: Option<u64>) -> Value {
    let fingerprints = json!({"_store": store(), "codex": prints});
    let input =
        json!({"kinds": ["codex"], "minDateMs": 0, "fingerprints": fingerprints, "cwd": false, "messages": true});
    let mut request = protocol::parse_request(input.to_string().as_bytes()).unwrap();
    request.line_budget = line_budget;
    let env = Env::from([
        ("HOME".into(), home.to_string_lossy().into_owned()),
        ("PATH".into(), String::new()),
    ]);
    protocol::scan(&request, home, &env)
}

fn keep_answer(prints: &mut Map<String, Value>, answer: &Value) -> usize {
    let before = prints.len();
    for (key, print) in answer["kinds"]["codex"]["fingerprints"].as_object().unwrap() {
        if print["settledConfirmed"] == true {
            continue;
        }
        prints.insert(key.clone(), print.clone());
    }
    prints.len() - before
}

fn rows_by_file(answer: &Value) -> BTreeMap<String, u64> {
    let mut rows = BTreeMap::new();
    for row in answer["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["k"] == "codex")
    {
        *rows.entry(row["f"].as_str().unwrap().to_owned()).or_default() += row["i"].as_u64().unwrap();
    }
    rows
}

#[test]
fn r76_wincodex_answer_prints_let_the_next_pass_skip_the_session_peek() {
    let home = tempfile::tempdir().unwrap();
    let paths: Vec<PathBuf> = (0..3).map(|index| write_rollout(home.path(), index, 2)).collect();
    std::thread::sleep(std::time::Duration::from_millis(60));
    let mut prints = Map::new();
    let first = scan(home.path(), &prints, None);
    assert_eq!(first["truncated"], false);
    assert_eq!(keep_answer(&mut prints, &first), 3);

    let mut prior = Map::new();
    prior.insert("_store".to_owned(), store());
    prior.insert("codex".to_owned(), Value::Object(prints.clone()));
    let mut collector = Collector::with_prior(0, 30.0, PriorState::from_map(&prior));
    collector.messages_wanted = true;
    for (index, path) in paths.iter().enumerate() {
        let (key, _) = collector
            .unchanged_prior_key("codex", path)
            .expect("an answered rollout is known on the next pass");
        assert_eq!(key.to_hex_string(), codex::file_key_for(&session_id(index)));
    }

    let mut unstamped = prints.clone();
    for print in unstamped.values_mut() {
        print
            .as_object_mut()
            .unwrap()
            .remove("changeStamp")
            .expect("an answered print carries its change stamp");
    }
    let mut old_prior = Map::new();
    old_prior.insert("_store".to_owned(), store());
    old_prior.insert("codex".to_owned(), Value::Object(unstamped));
    let mut old = Collector::with_prior(0, 30.0, PriorState::from_map(&old_prior));
    old.messages_wanted = true;
    for path in &paths {
        assert!(
            old.unchanged_prior_key("codex", path).is_none(),
            "a print saved without a change stamp is peeked again"
        );
    }

    let quiet = scan(home.path(), &prints, None);
    assert_eq!(quiet["truncated"], false);
    assert!(rows_by_file(&quiet).is_empty(), "unchanged rollouts emit no rows again");

    fs::OpenOptions::new()
        .append(true)
        .open(&paths[1])
        .unwrap()
        .write_all(b"{\"type\":\"turn_context\",\"payload\":{\"model\":\"gpt-6.1-sol\"}}\n")
        .unwrap();
    let collector = {
        let mut collector = Collector::with_prior(0, 30.0, PriorState::from_map(&prior));
        collector.messages_wanted = true;
        collector
    };
    assert!(collector.unchanged_prior_key("codex", &paths[0]).is_some());
    assert!(
        collector.unchanged_prior_key("codex", &paths[1]).is_none(),
        "a grown rollout is peeked and read again"
    );
    assert!(collector.unchanged_prior_key("codex", &paths[2]).is_some());
}

#[test]
fn r76_wincodex_cut_answers_converge_and_send_each_session_once() {
    let home = tempfile::tempdir().unwrap();
    for index in 0..12 {
        write_rollout(home.path(), index, 3);
    }
    let reference = rows_by_file(&scan(home.path(), &Map::new(), None));
    assert_eq!(reference.len(), 12);

    let mut prints = Map::new();
    let mut rows: BTreeMap<String, u64> = BTreeMap::new();
    let mut passes = 0usize;
    loop {
        passes += 1;
        assert!(passes <= 12, "no complete pass: {} of 12 prints saved", prints.len());
        let answer = scan(home.path(), &prints, Some(12));
        for (file, input) in rows_by_file(&answer) {
            *rows.entry(file).or_default() += input;
        }
        let added = keep_answer(&mut prints, &answer);
        if answer["truncated"] == false {
            break;
        }
        assert!(added > 0, "cut pass {passes} saved no new print");
    }
    assert!(passes > 2, "the line budget must cut several passes");
    assert_eq!(prints.len(), 12);
    assert_eq!(
        rows, reference,
        "each session's tokens arrive exactly once across the cut passes"
    );
}
