use aac_store::collect::{self, Price, Pricing, PricingResolution, Rates};
use aac_store::report::{self, ReportArgs};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};

fn vectors() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/spec/analytics-writers/collect-vectors.json"
    );
    let text = std::fs::read_to_string(path).expect("collect-vectors.json (run the generator)");
    serde_json::from_str(&text).expect("vectors parse")
}

fn numbers(value: &Value) -> Value {
    match value {
        Value::Number(n) => {
            let f = n.as_f64().expect("finite vector number");
            json!((f * 1e9).round() / 1e9)
        }
        Value::Array(list) => Value::Array(list.iter().map(numbers).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), numbers(v)))
                .collect::<Map<String, Value>>(),
        ),
        other => other.clone(),
    }
}

struct FixturePricing {
    facts: HashMap<String, PricingResolution>,
}

impl Pricing for FixturePricing {
    fn resolve(&self, model: &str, provider: Option<&str>) -> PricingResolution {
        let key = format!("{model}\u{0}{}", provider.unwrap_or(""));
        self.facts.get(&key).cloned().unwrap_or(PricingResolution {
            price: Price::one(Rates {
                input: 0.0,
                output: 0.0,
                cache_creation: 0.0,
                cache_read: 0.0,
            }),
            source: "fallback".into(),
        })
    }
}

fn pricing(doc: &Value) -> FixturePricing {
    let mut facts = HashMap::new();
    for (key, value) in doc["facts"].as_object().expect("facts") {
        let rates = &value["rates"];
        facts.insert(
            key.clone(),
            PricingResolution {
                price: Price::one(Rates {
                    input: rates["input"].as_f64().unwrap_or(0.0),
                    output: rates["output"].as_f64().unwrap_or(0.0),
                    cache_creation: rates["cacheCreation"].as_f64().unwrap_or(0.0),
                    cache_read: rates["cacheRead"].as_f64().unwrap_or(0.0),
                }),
                source: value["source"].as_str().unwrap_or("fallback").to_string(),
            },
        );
    }
    FixturePricing { facts }
}

#[test]
fn collection_matches_the_ts_aggregation() {
    let doc = vectors();
    let now = doc["now"].as_i64().expect("now");
    let window_from = doc["windowFromMs"].as_i64().expect("windowFromMs");
    let pricing = pricing(&doc);
    let local: HashMap<String, Vec<Value>> = HashMap::new();
    let local_complete: HashSet<String> = HashSet::new();
    let scanner_owned: HashSet<String> = HashSet::new();
    for case in doc["cases"].as_array().expect("cases") {
        let kind = case["kind"].as_str().expect("kind");
        let host = case["host"].as_str().expect("host");
        let rows = case["rows"].as_array().expect("rows").clone();
        let srows = case["srows"].as_array().expect("srows").clone();
        let worker = collect::worker_from_scan(&rows, &srows, kind, host, now, &pricing);
        let remote = vec![json!({ "tool": kind, "host": host, "data": worker })];
        let states = vec![json!({
            "tool": kind,
            "host": host,
            "state": "ok",
            "lastScanAt": aac_num::ecma::to_iso_string(now).expect("iso now"),
        })];
        let args = ReportArgs {
            local: &local,
            remote: &remote,
            states: &states,
            window_from_ms: window_from,
            now,
            local_complete: &local_complete,
            scanner_owned: &scanner_owned,
        };
        let got = numbers(&Value::Array(report::build_activity_reports(&args)));
        let expected = numbers(&case["expected"]);
        assert_eq!(got, expected, "case {}", case["name"].as_str().unwrap_or("?"));
    }
}

#[test]
fn provider_normalization_matches_the_alias_map() {
    assert_eq!(
        collect::normalize_provider(Some("claude")).as_deref(),
        Some("anthropic")
    );
    assert_eq!(collect::normalize_provider(Some("CODEX")).as_deref(), Some("openai"));
    assert_eq!(
        collect::normalize_provider(Some("  Gemini ")).as_deref(),
        Some("google")
    );
    assert_eq!(collect::normalize_provider(Some("qwen")).as_deref(), Some("alibaba"));
    assert_eq!(
        collect::normalize_provider(Some("anthropic")).as_deref(),
        Some("anthropic")
    );
    assert_eq!(collect::normalize_provider(Some("")).as_deref(), None);
    assert_eq!(collect::normalize_provider(None).as_deref(), None);
}

#[test]
fn kimi_code_scan_rows_are_routed_to_kimi_code_not_moonshotai() {
    assert!(collect::is_kimi_code_usage(Some("kimi-k3"), Some("moonshotai")));
    assert!(collect::is_kimi_code_usage(Some("k3"), Some("kimi")));
    assert!(!collect::is_kimi_code_usage(Some("qwen3-max"), Some("alibaba")));
    assert!(!collect::is_kimi_code_usage(Some("moonshot-v1-8k"), Some("moonshotai")));
    let rows = vec![json!({
        "k": "omp", "f": "file-kimi", "m": "kimi-k3", "p": "moonshotai",
        "h": "2026-10-01 15:00", "i": 40, "o": 10, "cr": 0, "cw": 0, "c": 0, "n": 1
    })];
    let srows = vec![json!({
        "k": "omp", "f": "file-kimi", "s": collect::session_key("omp", "kimi-sess"),
        "m": "kimi-k3", "p": "moonshotai", "a": 1_790_866_800_000i64, "z": 1_790_866_800_000i64,
        "i": 40, "o": 10, "cr": 0, "cw": 0, "c": 0, "n": 1
    })];
    let worker = collect::worker_from_scan(
        &rows,
        &srows,
        "omp",
        "ubuntu",
        1_795_132_800_000,
        &aac_store::kimi_history::Unpriced,
    );
    let cells = worker["cells"].as_array().expect("cells");
    assert_eq!(cells.len(), 1);
    assert_eq!(cells[0]["route"], "kimi-code");
    assert_eq!(cells[0]["modelRaw"], "kimi-k3");
    assert_eq!(cells[0]["inputTokens"], 40);
}

#[test]
fn session_keys_match_the_published_digest() {
    assert_eq!(
        collect::session_hash("claude", "raw-session"),
        "48ceff41e5c8568f7e35a08decd939da3cc11b56463b9c83be8edb66a5ee05e2"
    );
    assert_eq!(collect::session_key("claude", "raw-session"), "48ceff41e5c8568f");
    assert_eq!(
        collect::session_hash("codex", "raw-session"),
        "42b49cff765f0d7d86e8512cd3874f59e868c64c25634f83214d72171a87fe6e"
    );
    assert_eq!(collect::session_key("codex", "raw-session"), "42b49cff765f0d7d");
}
