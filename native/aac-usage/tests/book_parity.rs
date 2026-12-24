use aac_usage::discover::Env;
use aac_usage::{protocol, tree_fixture};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

const SEEDS: [u64; 8] = [3, 11, 19, 27, 35, 43, 51, 59];
const PASSES: u32 = 6;
const QUIET_FROM: u32 = 5;
const KIND_FIELDS: [&str; 16] = [
    "state",
    "partial",
    "unreadable",
    "unreadableFolders",
    "unreadableRecords",
    "readFailures",
    "optionalSearchLimited",
    "searchLimit",
    "compressedUnread",
    "unconfirmedFiles",
    "unfinished",
    "unfinishedCount",
    "messageRecoveryDeferred",
    "settledPacked",
    "cursorComplete",
    "gone",
];

fn request() -> protocol::Request {
    protocol::parse_request(
        json!({"kinds": ["codex", "claude", "omp"], "minDateMs": 0, "fingerprints": {}, "messages": false, "cwd": false, "deadlineMs": 60_000})
            .to_string()
            .as_bytes(),
    )
    .unwrap()
}

fn scan(home: &Path, ccs: Option<&Path>) -> Value {
    let request = request();
    match ccs {
        Some(ccs) => {
            let env = Env::from([("CCS_HOME".to_string(), ccs.to_string_lossy().into_owned())]);
            protocol::scan_persistent(&request, home, &env)
        }
        None => protocol::scan(&request, home, &Env::new()),
    }
}

fn rows(answer: &Value, field: &str) -> Vec<String> {
    let mut out: Vec<String> = answer[field]
        .as_array()
        .map(|list| list.iter().map(Value::to_string).collect())
        .unwrap_or_default();
    out.sort();
    out
}

fn normal(answer: &Value) -> Value {
    let mut kinds = serde_json::Map::new();
    for kind in ["codex", "claude", "omp"] {
        let block = &answer["kinds"][kind];
        let mut kept = serde_json::Map::new();
        for field in KIND_FIELDS {
            if let Some(value) = block.get(field) {
                kept.insert(field.to_string(), value.clone());
            }
        }
        kinds.insert(kind.to_string(), Value::Object(kept));
    }
    json!({
        "kinds": kinds,
        "rows": rows(answer, "rows"),
        "srows": rows(answer, "srows"),
        "truncated": answer["truncated"],
        "discoveryTruncated": answer["discoveryTruncated"],
    })
}

fn first_difference(left: &Value, right: &Value) -> String {
    let mut out = String::new();
    for kind in ["codex", "claude", "omp"] {
        for field in KIND_FIELDS {
            let book = &left["kinds"][kind][field];
            let plain = &right["kinds"][kind][field];
            if book != plain {
                out.push_str(&format!("{kind}.{field}: book={book} plain={plain}; "));
            }
        }
    }
    for field in ["rows", "srows"] {
        if left[field] == right[field] {
            continue;
        }
        let book: Vec<&Value> = left[field]
            .as_array()
            .map(|list| list.iter().collect())
            .unwrap_or_default();
        let plain: Vec<&Value> = right[field]
            .as_array()
            .map(|list| list.iter().collect())
            .unwrap_or_default();
        let only_book: Vec<String> = book
            .iter()
            .filter(|row| !plain.contains(row))
            .map(|row| row.to_string())
            .collect();
        let only_plain: Vec<String> = plain
            .iter()
            .filter(|row| !book.contains(row))
            .map(|row| row.to_string())
            .collect();
        for row in &only_book {
            println!("ONLY book {field} {row}");
        }
        for row in &only_plain {
            println!("ONLY plain {field} {row}");
        }
        out.push_str(&format!(
            "{field}: book_only={} plain_only={}; ",
            only_book.len(),
            only_plain.len()
        ));
    }
    for field in ["truncated", "discoveryTruncated"] {
        if left[field] != right[field] {
            out.push_str(&format!("{field}: book={} plain={}; ", left[field], right[field]));
        }
    }
    out
}

fn book(ccs: &Path) -> PathBuf {
    ccs.join("analytics-scan-index-v1/book-v2.bin")
}

fn settle() {
    aac_usage::advance_fixture_clock(Duration::from_secs(5));
}

fn under_the_home_that_is_a_checkout(home: &Path, book: &Value, plain: &Value) -> bool {
    if !home.join(".git").exists() {
        return false;
    }
    let held = normal(book);
    let mut masked = normal(plain);
    for kind in ["codex", "claude", "omp"] {
        if held["kinds"][kind]["state"] == json!("not_installed") && masked["kinds"][kind]["state"] == json!("ok") {
            masked["kinds"][kind]["state"] = json!("not_installed");
        }
    }
    for field in ["rows", "srows"] {
        let keep = rows(&held, field);
        if let Some(list) = masked[field].as_array_mut() {
            list.retain(|row| keep.contains(&row.to_string()));
        }
    }
    first_difference(&held, &masked).is_empty()
}

fn the_answer_is_the_same(home: &Path, book: &Value, plain: &Value) -> bool {
    first_difference(&normal(book), &normal(plain)).is_empty() || under_the_home_that_is_a_checkout(home, book, plain)
}

#[test]
fn a_settled_tree_answers_as_it_does_without_a_book_and_a_quiet_pass_writes_nothing() {
    aac_usage::with_fixture_clock(|| {
        for seed in SEEDS {
            let home = tempfile::tempdir().unwrap();
            let ccs = tempfile::tempdir().unwrap();
            let drawn = tree_fixture::make(home.path(), seed);
            settle();
            let mut last = None;
            for pass in 1..=PASSES {
                if (2..=4).contains(&pass) {
                    tree_fixture::mutate(home.path(), seed, pass, "seed");
                }
                if pass == 5 {
                    settle();
                }
                if pass == PASSES {
                    last = fs::read(book(ccs.path())).ok();
                }
                let with_book = scan(home.path(), Some(ccs.path()));
                if pass >= QUIET_FROM {
                    let one_shot = scan(home.path(), None);
                    let difference = first_difference(&normal(&with_book), &normal(&one_shot));
                    if !the_answer_is_the_same(home.path(), &with_book, &one_shot) {
                        for (role, path, tokens) in &drawn.placed {
                            println!("PLACED {role} {} {tokens}", path.display());
                        }
                        panic!("seed {seed} pass {pass}: the book changed the answer of a settled tree: {difference}");
                    }
                }
                let remembered_ccs = tempfile::tempdir().unwrap();
                let remembered = scan(home.path(), Some(remembered_ccs.path()));
                let difference = first_difference(&normal(&with_book), &normal(&remembered));
                if !difference.is_empty() {
                    for (role, path, tokens) in &drawn.placed {
                        println!("PLACED {role} {} {tokens}", path.display());
                    }
                    panic!("seed {seed} pass {pass}: what the book remembered changed the answer: {difference}");
                }
            }
            assert_eq!(
                last,
                fs::read(book(ccs.path())).ok(),
                "seed {seed}: a quiet pass wrote the book"
            );
        }
    });
}

#[test]
fn a_home_that_is_a_checkout_hides_the_folders_below_it_with_a_book() {
    aac_usage::with_fixture_clock(|| {
        let home = a_home_that_is_a_checkout();
        let ccs = tempfile::tempdir().unwrap();
        let with_book = scan(home.path(), Some(ccs.path()));
        assert_eq!(
            with_book["kinds"]["codex"]["state"],
            json!("not_installed"),
            "a home that is a checkout read a folder below it with a book"
        );
        assert_eq!(
            rows(&with_book, "rows")
                .iter()
                .filter(|row| row.contains("\"k\":\"codex\""))
                .count(),
            0
        );
    });
}

#[test]
fn a_home_that_is_a_checkout_reports_the_folders_below_it_without_a_book() {
    aac_usage::with_fixture_clock(|| {
        let home = a_home_that_is_a_checkout();
        let one_shot = scan(home.path(), None);
        assert_eq!(one_shot["kinds"]["codex"]["state"], json!("ok"));
        assert_eq!(
            rows(&one_shot, "rows")
                .iter()
                .filter(|row| row.contains("\"k\":\"codex\""))
                .count(),
            1,
            "the walk without a book lost the folder below a home that is a checkout"
        );
    });
}

fn a_home_that_is_a_checkout() -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    fs::create_dir_all(home.path().join(".git")).unwrap();
    fs::write(home.path().join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    let day = home.path().join("lab/codex/sessions");
    fs::create_dir_all(&day).unwrap();
    fs::write(
        day.join("rollout-2026-06-15T12-00-00-lab.jsonl"),
        "{\"timestamp\":\"2026-06-15T12:00:00.000Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"lab\",\"model_provider\":\"openai\"}}\n{\"timestamp\":\"2026-06-15T12:00:00.000Z\",\"type\":\"turn_context\",\"payload\":{\"model\":\"gpt-6.1-sol\"}}\n{\"timestamp\":\"2026-06-15T12:00:00.000Z\",\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\",\"info\":{\"total_token_usage\":{\"input_tokens\":7,\"output_tokens\":1}}}}\n",
    )
    .unwrap();
    settle();
    home
}

#[test]
fn the_folder_that_carries_the_omp_walk_answers_the_same_with_a_book() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        fs::create_dir_all(home.path().join("PM-Experiments/.git")).unwrap();
        fs::write(home.path().join("PM-Experiments/.git/HEAD"), "ref: refs/heads/main\n").unwrap();
        let omp = home.path().join("PM-Experiments/run/omp/agent/sessions/-home");
        fs::create_dir_all(&omp).unwrap();
        fs::write(
            omp.join("2026-06-15T12-00-00_run.jsonl"),
            "{\"type\":\"message\",\"id\":\"run\",\"timestamp\":1781524800000,\"message\":{\"role\":\"assistant\",\"model\":\"fixture-model\",\"provider\":\"fixture-provider\",\"usage\":{\"input\":11,\"output\":10,\"cacheRead\":0,\"cacheWrite\":0}}}\n",
        )
        .unwrap();
        let codex = home.path().join("PM-Experiments/run/codex/sessions");
        fs::create_dir_all(&codex).unwrap();
        fs::write(
            codex.join("rollout-2026-06-15T12-00-00-lab.jsonl"),
            "{\"timestamp\":\"2026-06-15T12:00:00.000Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"lab\",\"model_provider\":\"openai\"}}\n{\"timestamp\":\"2026-06-15T12:00:00.000Z\",\"type\":\"turn_context\",\"payload\":{\"model\":\"gpt-6.1-sol\"}}\n{\"timestamp\":\"2026-06-15T12:00:00.000Z\",\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\",\"info\":{\"total_token_usage\":{\"input_tokens\":7,\"output_tokens\":1}}}}\n",
        )
        .unwrap();
        settle();
        let ccs = tempfile::tempdir().unwrap();
        let with_book = scan(home.path(), Some(ccs.path()));
        let one_shot = scan(home.path(), None);
        let difference = first_difference(&normal(&with_book), &normal(&one_shot));
        assert!(
            difference.is_empty(),
            "the omp walk's own folder answered differently with a book: {difference}"
        );
        let kinds: Vec<String> = with_book["rows"]
            .as_array()
            .map(|list| {
                list.iter()
                    .filter_map(|row| row["k"].as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        assert!(
            kinds.iter().any(|kind| kind == "omp"),
            "the omp walk keeps its own root: {kinds:?}"
        );
        assert!(
            !kinds.iter().any(|kind| kind == "codex"),
            "the home walk does not enter the omp walk's root: {kinds:?}"
        );
    });
}
