use crate::engine::Engine;
use crate::error::Result;
use crate::observe::{
    self, account_identity, decode_observation, observation_from_account, observation_from_record, provider_for,
};
use crate::usage::{self, Sampled};
use aac_num::ecma::parse_instant;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

pub const MAX_ACCOUNTS_PER_SAMPLE: usize = 64;
const BATCH: usize = 2000;
pub(crate) const REJECTIONS: &str = "ts:backfill_rejections";

fn sampled_ms(account: &Value) -> Option<i64> {
    let text = match &account["sampledAt"] {
        Value::Null => &account["fetchedAt"],
        other => other,
    };
    text.as_str().and_then(parse_instant)
}

fn available(account: &Value) -> bool {
    matches!(account["status"].as_str(), Some("ok") | Some("cached"))
}

pub fn merge_accounts(dashboards: &[Value]) -> Vec<Value> {
    let mut order: Vec<String> = Vec::new();
    let mut unique: HashMap<String, Value> = HashMap::new();
    for dashboard in dashboards {
        let Some(accounts) = dashboard["accounts"].as_array() else {
            continue;
        };
        for account in accounts {
            let Some(row) = account.as_object() else {
                continue;
            };
            let Some(identity) = account_identity(row) else {
                continue;
            };
            let sampled = sampled_ms(account);
            let previous = unique.get(&identity);
            let old_sampled = previous.and_then(sampled_ms);
            let now_available = available(account);
            let was_available = previous.is_some_and(available);
            let replace = match previous {
                None => true,
                Some(_) => {
                    (now_available && !was_available)
                        || (now_available == was_available
                            && sampled.is_some_and(|s| old_sampled.is_none_or(|old| s >= old)))
                }
            };
            if replace {
                if previous.is_none() {
                    order.push(identity.clone());
                }
                unique.insert(identity, account.clone());
            }
        }
    }
    order
        .into_iter()
        .filter_map(|identity| unique.remove(&identity))
        .collect()
}

pub fn sample_observations(accounts: &[Value], now: i64) -> Vec<Sampled> {
    accounts
        .iter()
        .take(MAX_ACCOUNTS_PER_SAMPLE)
        .filter_map(|account| observation_from_account(account, now, i64::MAX))
        .collect()
}

pub fn record_sample(engine: &Engine, accounts: &[Value], now: i64) -> Result<usage::RecordResult> {
    usage::record(engine, sample_observations(accounts, now))
}

pub struct BackfillSource {
    pub label: String,
    pub sha256: String,
    pub records: Vec<Value>,
}

#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackfillReport {
    pub files: u64,
    pub files_already_imported: u64,
    pub files_unreadable: u64,
    pub records: u64,
    pub records_skipped: u64,
    pub sampled: u64,
    pub seen: u64,
    pub duplicates: u64,
    pub rejected: u64,
}

pub fn backfill(
    engine: &Engine,
    sources: &[BackfillSource],
    providers: &HashMap<String, String>,
    now: i64,
    files_unreadable: u64,
) -> Result<BackfillReport> {
    let mut report = BackfillReport {
        files_unreadable,
        ..Default::default()
    };
    let mut pending: Vec<Sampled> = Vec::new();
    let mut imported = Vec::new();
    let mut rejections = BTreeMap::<String, Value>::new();
    for source in sources {
        report.files += 1;
        let marker = format!("ts:backfill:{}", source.sha256);
        if engine.get_meta(&marker)?.is_some() {
            report.files_already_imported += 1;
            continue;
        }
        let mut decoded_count = 0;
        let mut rejects = Vec::new();
        for (index, record) in source.records.iter().enumerate() {
            let Some(decoded) = decode_observation(record) else {
                report.records_skipped += 1;
                rejects.push(json!({"index":index,"reason":"record shape"}));
                continue;
            };
            let provider = provider_for(&decoded, providers);
            let import_ref = format!("{}#{}", source.label, decoded_count);
            decoded_count += 1;
            let Some(observation) = observation_from_record(&decoded, &provider, &import_ref) else {
                report.records_skipped += 1;
                rejects.push(json!({"index":index,"reason":"record timestamp"}));
                continue;
            };
            if let Err(error) = observation.validate() {
                report.rejected += 1;
                rejects.push(json!({"index":index,"reason":error.message}));
            } else {
                pending.push(observation);
            }
        }
        if !rejects.is_empty() {
            rejections.insert(
                source.sha256.clone(),
                json!({"file":source.label,"count":rejects.len()}),
            );
        }
        let value = json!({ "file": source.label, "records": decoded_count, "at": now, "rejects": rejects });
        imported.push((marker, value));
    }
    pending.sort_by_key(|o| (o.sampled_at_ms, o.observed_at_ms));
    report.records = pending.len() as u64;
    for chunk in pending.chunks(BATCH) {
        let result = usage::record(engine, chunk.to_vec())?;
        report.sampled += result.sampled as u64;
        report.seen += result.seen as u64;
        report.duplicates += result.skipped as u64;
        if result.rejected != 0 {
            return Err(crate::error::Error::new("invalid", "Validated quota reading refused"));
        }
    }
    if !rejections.is_empty() {
        let mut prior: BTreeMap<String, Value> = engine
            .get_meta(REJECTIONS)?
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?
            .unwrap_or_default();
        prior.extend(rejections);
        engine.set_meta(REJECTIONS, &serde_json::to_string(&prior)?)?;
    }
    for (marker, receipt) in &imported {
        engine.set_meta(marker, &receipt.to_string())?;
    }
    if !imported.is_empty() {
        engine.set_meta("ts:backfill_report", &serde_json::to_string(&report)?)?;
    }
    Ok(report)
}

pub fn providers_of(accounts: &[Value]) -> HashMap<String, String> {
    let mut providers = HashMap::new();
    for account in accounts {
        let Some(row) = account.as_object() else {
            continue;
        };
        if let (Some(identity), Some(provider)) = (account_identity(row), account["provider"].as_str()) {
            providers.insert(identity, provider.to_owned());
        }
    }
    providers
}

pub fn tick(engine: &Engine, dashboards: &[Value], now: i64) -> Result<(Vec<Value>, usage::RecordResult)> {
    let accounts = merge_accounts(dashboards);
    let result = record_sample(engine, &accounts, now)?;
    Ok((accounts, result))
}

pub fn records_from_text(text: &str) -> (Vec<Value>, bool) {
    observe::records_from_text(text)
}
