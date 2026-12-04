mod common;

use aac_store::observe::account_identity;
use aac_store::sampler::{self, BackfillSource};
use aac_store::{ops, usage};
use common::temp_dir;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

fn vectors() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/spec/analytics-writers/sampler-vectors.json"
    );
    let text = std::fs::read_to_string(path).expect("sampler-vectors.json (run the generator)");
    serde_json::from_str(&text).expect("vectors parse")
}

fn numbers(value: &Value) -> Value {
    match value {
        Value::Number(n) => json!(n.as_f64().expect("finite vector number")),
        Value::Array(list) => Value::Array(list.iter().map(numbers).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), numbers(v)))
                .collect::<Map<String, Value>>(),
        ),
        other => other.clone(),
    }
}

fn sha256_hex(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    hasher.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn sampler_matches_the_ts_writer_end_to_end() {
    let doc = vectors();
    let now = doc["now"].as_i64().expect("now");
    let dir = temp_dir("g14-sampler");
    let engine = ops::open_engine(dir.to_str().unwrap(), None, None).expect("open engine");

    let dashboards = doc["dashboards"].as_array().expect("dashboards").clone();
    let merged = sampler::merge_accounts(&dashboards);
    let identities: Vec<String> = merged
        .iter()
        .map(|a| account_identity(a.as_object().expect("account object")).expect("identity"))
        .collect();
    let expected_ids: Vec<String> = doc["expectedMerged"]
        .as_array()
        .expect("expectedMerged")
        .iter()
        .map(|v| v.as_str().expect("identity string").to_string())
        .collect();
    assert_eq!(identities, expected_ids, "coalesced account order");

    let sources: Vec<BackfillSource> = doc["sources"]
        .as_array()
        .expect("sources")
        .iter()
        .map(|s| {
            let text = s["text"].as_str().expect("source text");
            let sha = sha256_hex(text);
            assert_eq!(sha, s["sha256"].as_str().expect("sha"), "source hash");
            let (records, parsed) = sampler::records_from_text(text);
            assert!(parsed, "source parsed");
            BackfillSource {
                label: s["label"].as_str().expect("label").to_string(),
                sha256: sha,
                records,
            }
        })
        .collect();

    let providers = sampler::providers_of(&merged);
    let report = sampler::backfill(&engine, &sources, &providers, now, 0).expect("backfill");
    assert_eq!(
        numbers(&json!(report)),
        numbers(&doc["expectedReport"]),
        "backfill report"
    );

    let again = sampler::backfill(&engine, &sources, &providers, now, 0).expect("backfill again");
    assert_eq!(again.files_already_imported, sources.len() as u64);
    assert_eq!(again.records, 0);

    sampler::record_sample(&engine, &merged, now).expect("record live");
    let history = ops::call(
        &engine,
        "historyRecords",
        &json!({
            "fromMs": 0,
            "toMs": now + 5 * 60_000,
            "nowMs": now,
            "thinning": { "kind": "history" }
        })
        .to_string(),
    )
    .expect("historyRecords");
    assert_eq!(
        numbers(&history),
        numbers(&doc["expectedHistory"]),
        "stored history equals the TS writer's"
    );

    let tally = usage::record(&engine, sampler::sample_observations(&merged, now)).expect("tally");
    let _ = tally;
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn unavailable_t3_quota_window_never_becomes_a_reading() {
    let dir = temp_dir("unavailable-t3-quota");
    let engine = ops::open_engine(dir.to_str().unwrap(), None, None).expect("open engine");
    let now = 1_794_700_800_000;
    let at = |ms| aac_num::ecma::to_iso_string(ms).expect("timestamp");
    let snapshot = |ms, used, cli| {
        json!({
            "id": "antigravity:fixture", "provider": "antigravity", "status": "ok", "source": "fixture", "host": "windows",
            "sampledAt": at(ms), "windows": [
                {"key": "gemini-weekly", "label": "Gemini weekly (app)", "poolId": "gemini-app", "usedPercent": used},
                cli,
            ]
        })
    };
    let first = snapshot(
        now,
        27,
        json!({
            "key": "cli-gemini-weekly", "label": "Gemini weekly (T3)", "poolId": "gemini-cli", "usedPercent": 40,
        }),
    );
    let later = now + 600_000;
    let failed = snapshot(
        later,
        28,
        json!({
            "key": "cli-gemini-weekly", "label": "Gemini weekly (T3)", "poolId": "gemini-cli",
            "status": "unavailable", "usedPercent": null,
        }),
    );
    assert_eq!(
        sampler::record_sample(&engine, &[first], now)
            .expect("first sample")
            .sampled,
        1
    );
    assert_eq!(
        sampler::record_sample(&engine, &[failed], later)
            .expect("later sample")
            .sampled,
        1
    );
    let history = ops::call(
        &engine,
        "historyRecords",
        &json!({
            "fromMs": now, "toMs": later, "nowMs": later, "thinning": { "kind": "history" }
        })
        .to_string(),
    )
    .expect("history");
    let records = history.as_array().expect("records");
    let windows = records
        .iter()
        .filter_map(|record| record["windows"].as_array())
        .flatten()
        .collect::<Vec<_>>();
    let cli = windows
        .iter()
        .filter(|window| window["key"] == "cli-gemini-weekly")
        .collect::<Vec<_>>();
    assert!(!cli.is_empty(), "the original CLI reading stays in history");
    assert!(cli.iter().all(|window| window["usedPercent"].as_f64() == Some(40.0)));
    assert!(
        windows
            .iter()
            .any(|window| window["key"] == "gemini-weekly" && window["usedPercent"].as_f64() == Some(28.0))
    );
    drop(engine);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn unavailable_t3_quota_window_in_an_archive_never_becomes_a_reading() {
    let dir = temp_dir("unavailable-archived-t3-quota");
    let engine = ops::open_engine(dir.to_str().unwrap(), None, None).expect("open engine");
    let first = 1_794_700_800_000;
    let later = first + 600_000;
    let archive_record = |ms, app, cli| {
        let at = aac_num::ecma::to_iso_string(ms).expect("timestamp");
        json!({
            "identity": "a".repeat(64), "accountId": "antigravity:fixture",
            "sampledAt": at, "observedAt": at, "source": "fixture", "platform": "windows", "status": "ok",
            "windows": [
                {"key": "gemini-weekly", "label": "Gemini weekly (app)", "poolId": "gemini-app", "usedPercent": app},
                cli,
            ],
        })
    };
    let measured = json!({
        "key": "cli-gemini-weekly", "label": "Gemini weekly (T3)", "poolId": "gemini-cli", "usedPercent": 40,
    });
    let mut unavailable = measured.clone();
    unavailable["status"] = json!("unavailable");
    unavailable["usedPercent"] = Value::Null;
    let records = vec![
        archive_record(first, 27, measured),
        archive_record(later, 28, unavailable),
    ];
    let source = BackfillSource {
        label: "quota-history-v1.json".into(),
        sha256: sha256_hex(&json!(records).to_string()),
        records,
    };
    let report = sampler::backfill(&engine, &[source], &Default::default(), later, 0).expect("backfill archive");
    assert_eq!(report.sampled, 2, "both app readings were imported");
    let history = ops::call(
        &engine,
        "historyRecords",
        &json!({
            "fromMs": first, "toMs": later, "nowMs": later, "thinning": { "kind": "history" }
        })
        .to_string(),
    )
    .expect("history");
    let windows = history
        .as_array()
        .expect("records")
        .iter()
        .filter_map(|record| record["windows"].as_array())
        .flatten()
        .collect::<Vec<_>>();
    assert!(
        windows
            .iter()
            .any(|window| { window["key"] == "gemini-weekly" && window["usedPercent"].as_f64() == Some(28.0) })
    );
    let cli_values = windows
        .iter()
        .filter(|window| window["key"] == "cli-gemini-weekly")
        .map(|window| window["usedPercent"].as_f64())
        .collect::<Vec<_>>();
    assert!(!cli_values.is_empty(), "the measured T3 reading was imported");
    assert!(cli_values.iter().all(|value| *value == Some(40.0)), "{cli_values:?}");
    drop(engine);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_no_quota_account_is_kept_as_no_reading_and_never_fails_the_sample() {
    let now = 1_794_700_800_000;
    let later = now + 600_000;
    let at = |ms| aac_num::ecma::to_iso_string(ms).expect("timestamp");
    let codex = |sampled, used| {
        json!({
            "id": "codex:fixture", "provider": "codex", "email": null, "status": "ok",
            "source": "fixture", "platform": "mac", "sampledAt": at(sampled), "windows": [{
                "key": "five_hour", "label": "5 hour", "usedPercent": used, "remainingPercent": 100 - used,
                "resetAt": at(sampled + 3_600_000),
            }]
        })
    };
    let antigravity = |status: &str| {
        let reading = status == "ok";
        let sampled = if reading { json!(at(now)) } else { Value::Null };
        json!({
            "id": "antigravity:profile:fixture", "provider": "antigravity", "email": "fixture@example.test",
            "label": "Fixture", "platform": "ubuntu", "source": "Antigravity saved login on Ubuntu",
            "status": status, "fetchedAt": sampled, "sampledAt": sampled, "isActive": true,
            "message": "No Antigravity quota on this plan",
            "windows": if reading { json!([{
                "key": "cli-gemini-weekly", "label": "Gemini weekly", "poolId": "cli-gemini",
                "usedPercent": 29.68, "remainingPercent": 70.32, "resetAt": at(now + 3_600_000),
                "windowMinutes": 10080, "kind": "rate_limit",
            }]) } else { json!([]) },
        })
    };
    let account = "antigravity:profile:fixture";
    let no_quota = antigravity("no_quota");
    let mut no_reading = no_quota.clone();
    no_reading["status"] = json!("unavailable");
    no_reading.as_object_mut().expect("row").remove("message");
    assert_eq!(
        sampler::sample_observations(std::slice::from_ref(&no_quota), later),
        sampler::sample_observations(&[no_reading], later),
        "the Store keeps a no-quota account exactly as an account with no reading"
    );

    let first_dir = temp_dir("no-quota-first-sample");
    let first_engine = ops::open_engine(first_dir.to_str().unwrap(), None, None).expect("open engine");
    let first = sampler::record_sample(&first_engine, &[codex(now, 10), no_quota.clone()], now)
        .expect("a first sample beside a no-quota account");
    assert_eq!(
        (first.sampled, first.rejected),
        (1, 0),
        "the reading is kept and the no-quota account is no rejection"
    );
    let untouched = ops::call(
        &first_engine,
        "historyRecords",
        &json!({ "fromMs": 0, "toMs": later, "nowMs": later, "thinning": { "kind": "none" } }).to_string(),
    )
    .expect("history");
    assert!(
        !untouched
            .as_array()
            .expect("records")
            .iter()
            .any(|record| record["accountId"] == account),
        "an account that never had a reading keeps none: {untouched}"
    );
    drop(first_engine);
    std::fs::remove_dir_all(&first_dir).ok();

    let dir = temp_dir("no-quota-departure");
    let engine = ops::open_engine(dir.to_str().unwrap(), None, None).expect("open engine");
    let reading =
        sampler::record_sample(&engine, &[codex(now, 10), antigravity("ok")], now).expect("the reading sample");
    assert_eq!((reading.sampled, reading.rejected), (2, 0));
    let departure = sampler::record_sample(&engine, &[codex(later, 12), no_quota.clone()], later)
        .expect("a no-quota sample beside a healthy account");
    assert_eq!(
        (departure.sampled, departure.rejected),
        (2, 0),
        "the next tick keeps both accounts and rejects none"
    );
    let history = ops::call(
        &engine,
        "historyRecords",
        &json!({ "fromMs": now, "toMs": later, "nowMs": later, "thinning": { "kind": "none" } }).to_string(),
    )
    .expect("history");
    let records = history.as_array().expect("records");
    let of = |id: &str| {
        records
            .iter()
            .filter(|record| record["accountId"] == id)
            .collect::<Vec<_>>()
    };
    let gone = of(account)
        .into_iter()
        .filter(|record| record["status"] == "unavailable")
        .collect::<Vec<_>>();
    assert!(!gone.is_empty(), "{records:?}");
    assert!(
        gone.iter().all(|record| record["windows"] == json!([])),
        "a no-quota account shows no window: {gone:?}"
    );
    assert_eq!(gone[0]["sampledAt"].as_str(), Some(at(later).as_str()));
    let codex_records = of("codex:fixture");
    assert_eq!(
        codex_records
            .last()
            .and_then(|record| record["windows"][0]["usedPercent"].as_f64()),
        Some(12.0),
        "the healthy account in the same batch is stored: {codex_records:?}"
    );
    drop(engine);
    std::fs::remove_dir_all(&dir).ok();
}
