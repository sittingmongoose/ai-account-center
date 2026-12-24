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
                    let plain_ccs = tempfile::tempdir().unwrap();
                    let without = scan(home.path(), Some(plain_ccs.path()));
                    let difference = first_difference(&normal(&with_book), &normal(&without));
                    if !difference.is_empty() {
                        for (role, path, tokens) in &drawn.placed {
                            println!("PLACED {role} {} {tokens}", path.display());
                        }
                        panic!("seed {seed} pass {pass}: the book changed the answer of a settled tree: {difference}");
                    }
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
