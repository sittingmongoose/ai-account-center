use crate::scan_row::{Interner, ScanMessage, ScanRow};
use aac_num::ecma::{parse_instant, to_iso_string};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

const HOUR: i64 = 3_600_000;
pub const FUTURE_SLACK_MS: i64 = 5 * 60_000;
pub const CLOCK_WAIT_MS: i64 = 24 * 3_600_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RefusedMessages {
    pub future: u64,
    pub unusable: u64,
}

const MAX_ROUTE: usize = 64;
const MAX_MODEL: usize = 200;
const MAX_SESSION_ROWS: usize = 10_000;

const PROVIDER_ALIASES: [(&str, &str); 11] = [
    ("agy", "google"),
    ("antigravity", "google"),
    ("claude", "anthropic"),
    ("codex", "openai"),
    ("copilot", "github-copilot"),
    ("gemini", "google"),
    ("ghcp", "github-copilot"),
    ("github", "github-copilot"),
    ("kimi", "moonshotai"),
    ("moonshot", "moonshotai"),
    ("qwen", "alibaba"),
];

pub fn normalize_provider(provider: Option<&str>) -> Option<String> {
    let provider = provider?;
    let normalized = provider.trim().to_lowercase();
    if normalized.is_empty() {
        return None;
    }
    Some(
        PROVIDER_ALIASES
            .iter()
            .find(|(from, _)| *from == normalized)
            .map(|(_, to)| (*to).to_string())
            .unwrap_or(normalized),
    )
}

pub fn is_kimi_code_usage(model: Option<&str>, route: Option<&str>) -> bool {
    let route = route.unwrap_or("").trim().to_ascii_lowercase();
    let route = route.strip_prefix("builtin:").unwrap_or(&route);
    if matches!(route, "kimi-code" | "kimi") {
        return true;
    }
    let model = model.unwrap_or("").trim().to_ascii_lowercase();
    let name = model.rsplit('/').next().unwrap_or(&model);
    name == "k3" || name == "kimi-k3" || name == "kimi-for-coding" || name == "kimi-code" || name.starts_with("kimi-")
}

fn scan_provider(kind: &str, model: Option<&str>, logged: Option<&str>) -> Option<String> {
    if is_kimi_code_usage(model, logged) {
        Some("kimi-code".to_string())
    } else {
        remote_row_provider(kind, logged)
    }
}

fn sha256_hex(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    hasher.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

pub fn session_key(tool: &str, session_id: &str) -> String {
    sha256_hex(&format!("aac-session-v1:{tool}:{session_id}"))
        .chars()
        .take(16)
        .collect()
}

pub fn session_hash(tool: &str, session_id: &str) -> String {
    sha256_hex(&format!("aac-session-v1:{tool}:{session_id}"))
}

fn is_hex16(text: &str) -> bool {
    text.len() == 16 && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rates {
    pub input: f64,
    pub output: f64,
    pub cache_creation: f64,
    pub cache_read: f64,
}

/// The price a model holds from each moment, the endless rate first.
pub type Price = aac_num::holds::Holds<Rates>;

/// The filing price of the segments a resolver answers, each segment's four rates in the order
/// input, output, cache creation and cache read.
pub fn price_of(holds: &aac_num::holds::Holds<[f64; 4]>) -> Price {
    holds.clone().map(|rate| Rates {
        input: rate[0],
        output: rate[1],
        cache_creation: rate[2],
        cache_read: rate[3],
    })
}

#[derive(Clone, Debug)]
pub struct PricingResolution {
    pub price: Price,
    pub source: String,
}

pub trait Pricing {
    fn resolve(&self, model: &str, provider: Option<&str>) -> PricingResolution;
}

fn label(value: &str, max_bytes: usize) -> String {
    let cleaned: String = value.chars().filter(|c| !c.is_control()).collect();
    let trimmed = cleaned.trim();
    let mut out = String::new();
    for ch in trimmed.chars() {
        if out.len() + ch.len_utf8() > max_bytes {
            break;
        }
        out.push(ch);
    }
    out
}

fn model_label(value: &str) -> String {
    let raw = label(value, MAX_MODEL);
    if crate::contract::label_ok(&raw, MAX_MODEL) {
        raw
    } else {
        "unknown".to_string()
    }
}

fn route_label(provider: Option<&str>) -> String {
    let normalized = normalize_provider(provider).unwrap_or_default().to_lowercase();
    let raw = label(&normalized, MAX_ROUTE);
    if raw.is_empty() || (crate::contract::label_ok(&raw, MAX_ROUTE) && raw == raw.to_lowercase()) {
        raw
    } else {
        String::new()
    }
}

fn iso(ms: i64) -> String {
    to_iso_string(ms).expect("collection time within the ISO domain")
}

fn remote_row_provider(kind: &str, route: Option<&str>) -> Option<String> {
    match route {
        Some(route) if !route.is_empty() => Some(route.to_string()),
        _ => {
            if kind == "codex" {
                None
            } else {
                Some(String::new())
            }
        }
    }
}

fn routing<'a>(row: &'a ScanRow, provider: &'a Option<String>) -> &'a str {
    provider.as_deref().unwrap_or(&row.kind)
}

fn listed(unlogged: [f64; 4], rates: Rates) -> f64 {
    let [input, output, write, read] = unlogged;
    (input / 1_000_000.0) * rates.input
        + (output / 1_000_000.0) * rates.output
        + (write / 1_000_000.0) * rates.cache_creation
        + (read / 1_000_000.0) * rates.cache_read
}

pub fn known_cost(row: &ScanRow) -> bool {
    match row.cost_basis.as_deref() {
        Some("stamped") => row.cost.is_finite() && row.cost >= 0.0,
        Some("unknown") => false,
        _ => row.cost > 0.0,
    }
}

fn entry_tokens(row: &ScanRow) -> [u64; 4] {
    let [input, output, read, write] = row.tokens;
    [input, output, write, read]
}

const TOKEN_FIELDS: [&str; 4] = ["inputTokens", "outputTokens", "cacheCreationTokens", "cacheReadTokens"];

fn hour_start(label: &str) -> Option<i64> {
    parse_instant(&format!("{}:00Z", label.replace(' ', "T")))
}

pub fn not_noted_by_their_hours(messages_ahead: &BTreeMap<i64, u64>, rows: &[&ScanRow], now: i64) -> u64 {
    let mut noted: BTreeMap<i64, u64> = BTreeMap::new();
    let mut hours: HashMap<&str, Option<i64>> = HashMap::new();
    for row in rows {
        let label = row.hour.as_deref().unwrap_or("");
        let at = *hours.entry(label).or_insert_with(|| hour_start(label));
        if let Some(at) = at.filter(|at| *at > now + FUTURE_SLACK_MS) {
            *noted.entry(at.div_euclid(HOUR)).or_default() += row.events.max(1);
        }
    }
    messages_ahead
        .iter()
        .map(|(hour, messages)| messages.saturating_sub(noted.get(hour).copied().unwrap_or(0)))
        .sum()
}

struct Slot {
    hour: String,
    hour_ms: i64,
    session_key: Option<String>,
    route: usize,
    tokens: [u64; 4],
    events: u64,
    logged: f64,
    unlogged: [f64; 4],
}

fn assemble_cells<T>(
    rows: &[&ScanRow],
    srows: &[&ScanRow],
    now: i64,
    pricing: &dyn Pricing,
    mut output: impl FnMut(Slot, &str, &str, f64, f64) -> T,
) -> (Vec<T>, u64) {
    let only_of_file = crate::scan_row::only_session_of_file(srows.iter().copied());
    let limit = now + FUTURE_SLACK_MS;
    let mut hours: HashMap<&str, Option<i64>> = HashMap::new();
    let mut labels: HashMap<(&str, &str, Option<&str>), usize> = HashMap::new();
    let mut routes: Vec<(String, String)> = Vec::new();
    let mut route_index: HashMap<(String, String), usize> = HashMap::new();
    let mut order: Vec<Slot> = Vec::new();
    let mut slots: HashMap<(i64, Option<&str>, usize), usize> = HashMap::new();
    let mut future = 0u64;
    for row in rows {
        let hour = row.hour.as_deref().unwrap_or("");
        let at = *hours.entry(hour).or_insert_with(|| hour_start(hour));
        let Some(at) = at else {
            continue;
        };
        if at > limit {
            future += row.events.max(1);
            continue;
        }
        let route = *labels
            .entry((&row.kind, &row.model, row.provider.as_deref()))
            .or_insert_with(|| {
                let provider = scan_provider(&row.kind, Some(&row.model), row.provider.as_deref());
                let provider = routing(row, &provider);
                let model_raw = model_label(&row.model);
                let route = if is_kimi_code_usage(Some(&model_raw), Some(provider)) {
                    "kimi-code".to_string()
                } else {
                    route_label(Some(provider))
                };
                *route_index
                    .entry((route.clone(), model_raw.clone()))
                    .or_insert_with(|| {
                        routes.push((route, model_raw));
                        routes.len() - 1
                    })
            });
        let session = crate::scan_row::session_of_hour(row, &only_of_file).filter(|key| is_hex16(key));
        let hour_ms = at.div_euclid(HOUR) * HOUR;
        let index = *slots.entry((hour_ms, session, route)).or_insert_with(|| {
            order.push(Slot {
                hour: iso(hour_ms),
                hour_ms,
                session_key: session.map(str::to_string),
                route,
                tokens: [0; 4],
                events: 0,
                logged: 0.0,
                unlogged: [0.0; 4],
            });
            order.len() - 1
        });
        let slot = &mut order[index];
        let tokens = entry_tokens(row);
        for (total, value) in slot.tokens.iter_mut().zip(tokens) {
            *total += value;
        }
        slot.events += row.events;
        if known_cost(row) {
            slot.logged += row.cost;
        } else {
            for (pending, value) in slot.unlogged.iter_mut().zip(tokens) {
                *pending += value as f64;
            }
        }
    }
    let mut resolved: HashMap<usize, PricingResolution> = HashMap::new();
    let mut cells = Vec::new();
    for slot in order {
        let (route, model_raw) = &routes[slot.route];
        let resolution = resolved.entry(slot.route).or_insert_with(|| {
            let provider = if route.is_empty() { None } else { Some(route.as_str()) };
            pricing.resolve(model_raw, provider)
        });
        let listed = listed(slot.unlogged, resolution.price.at(slot.hour_ms));
        if slot.tokens.iter().sum::<u64>() == 0 && slot.logged == 0.0 {
            continue;
        }
        let fallback = if resolution.source == "fallback" { listed } else { 0.0 };
        cells.push(output(slot, route, model_raw, listed, fallback));
    }
    (cells, future)
}

fn cells_from_rows(rows: &[&ScanRow], srows: &[&ScanRow], now: i64, pricing: &dyn Pricing) -> (Vec<Value>, u64) {
    assemble_cells(rows, srows, now, pricing, |slot, route, model_raw, listed, fallback| {
        let [input, output, creation, read] = slot.tokens;
        json!({
            "hour": slot.hour,
            "sessionKey": slot.session_key,
            "route": route,
            "modelRaw": model_raw,
            "inputTokens": input,
            "outputTokens": output,
            "cacheCreationTokens": creation,
            "cacheReadTokens": read,
            "events": slot.events,
            "loggedCostUsd": (slot.logged > 0.0).then_some(slot.logged),
            "costUsd": slot.logged + listed,
            "fallbackCostUsd": fallback,
        })
    })
}

pub fn scanner_rows_for_report(
    rows: &[&ScanRow],
    srows: &[&ScanRow],
    now: i64,
    pricing: &dyn Pricing,
) -> crate::report::ScannerReportRows {
    let finite = |cost: f64| cost.is_finite().then_some(cost);
    let (cells, future_dated) =
        assemble_cells(rows, srows, now, pricing, |slot, route, model_raw, listed, fallback| {
            let [input_tokens, output_tokens, cache_creation_tokens, cache_read_tokens] = slot.tokens;
            crate::contract::Cell {
                hour: slot.hour,
                session_key: slot.session_key,
                route: route.to_owned(),
                model_raw: model_raw.to_owned(),
                input_tokens,
                output_tokens,
                cache_creation_tokens,
                cache_read_tokens,
                events: Some(slot.events),
                logged_cost_usd: finite(slot.logged).filter(|cost| *cost > 0.0),
                cost_usd: finite(slot.logged + listed),
                fallback_cost_usd: finite(fallback),
                ..Default::default()
            }
        });
    let mut sessions = Ok(crate::report::SessionsOf::new(now + crate::report::FUTURE_SLACK_MS));
    each_session(rows, srows, pricing, |session| {
        if let Ok(held) = &mut sessions
            && let Err(error) = held.push_typed(&session)
        {
            sessions = Err(error);
        }
    });
    crate::report::ScannerReportRows {
        cells,
        sessions: sessions.map(crate::report::SessionsOf::finish),
        future_dated,
    }
}

struct ModelSlot {
    key: (Option<String>, Arc<str>),
    tokens: [u64; 4],
    logged: f64,
    unlogged: [f64; 4],
    first_ms: i64,
    last_ms: i64,
}

#[derive(Default)]
struct PricedHours {
    weights: [f64; 4],
    rates: [f64; 4],
    last_at: i64,
}

/// The unlogged tokens the hours still in the cache cover, and the ones they do not.
fn covered_by_hours(unlogged: [f64; 4], hours: Option<&PricedHours>) -> ([f64; 4], [f64; 4]) {
    let Some(hours) = hours else {
        return ([0.0; 4], unlogged);
    };
    let mut covered = [0.0; 4];
    let mut rest = [0.0; 4];
    for index in 0..4 {
        covered[index] = hours.weights[index].min(unlogged[index]);
        rest[index] = unlogged[index] - covered[index];
    }
    (covered, rest)
}

fn weighted_rates(hours: &PricedHours, last: Rates) -> Rates {
    let last = [last.input, last.output, last.cache_creation, last.cache_read];
    let mut out = [0.0; 4];
    for (((out, sum), weight), last) in out.iter_mut().zip(hours.rates).zip(hours.weights).zip(last) {
        *out = if weight > 0.0 { sum / weight } else { last };
    }
    Rates {
        input: out[0],
        output: out[1],
        cache_creation: out[2],
        cache_read: out[3],
    }
}

fn unlogged_by_hour(
    rows: &[&ScanRow],
    srows: &[&ScanRow],
    pricing: &dyn Pricing,
    resolved: &mut HashMap<(Option<String>, Arc<str>), PricingResolution>,
    by_hour: &mut HashMap<(String, (Option<String>, Arc<str>)), PricedHours>,
) {
    let only_of_file = crate::scan_row::only_session_of_file(srows.iter().copied());
    let mut hours: HashMap<&str, Option<i64>> = HashMap::new();
    let mut dated: HashMap<(&str, &str, Option<&str>), Option<(Option<String>, Arc<str>)>> = HashMap::new();
    let mut dated_models: HashSet<&str> = HashSet::new();
    for row in srows {
        let dated = dated
            .entry((&row.kind, &row.model, row.provider.as_deref()))
            .or_insert_with(|| {
                let provider = scan_provider(&row.kind, Some(&row.model), row.provider.as_deref());
                let provider = normalize_provider(Some(routing(row, &provider)));
                let key: (Option<String>, Arc<str>) = (provider, Arc::clone(&row.model));
                resolved
                    .entry(key.clone())
                    .or_insert_with(|| pricing.resolve(&row.model, key.0.as_deref()))
                    .price
                    .changed()
                    .then_some(key)
            });
        if dated.is_some() {
            dated_models.insert(&row.model);
        }
    }
    if dated_models.is_empty() {
        return;
    }
    for row in rows {
        if !dated_models.contains(&*row.model) || known_cost(row) {
            continue;
        }
        let session = crate::scan_row::session_of_hour(row, &only_of_file);
        let Some(session) = session else {
            continue;
        };
        let label = row.hour.as_deref().unwrap_or("");
        let at = *hours.entry(label).or_insert_with(|| hour_start(label));
        let Some(at) = at else {
            continue;
        };
        let Some(key) = dated
            .get(&(&row.kind, &row.model, row.provider.as_deref()))
            .and_then(|key| key.clone())
        else {
            continue;
        };
        let rates = resolved
            .get(&key)
            .expect("the hour's model was just resolved")
            .price
            .at(at);
        let tokens = entry_tokens(row).map(|value| value as f64);
        let priced = by_hour.entry((session.to_owned(), key)).or_default();
        for (((weight, sum), tokens), rate) in priced.weights.iter_mut().zip(priced.rates.iter_mut()).zip(tokens).zip([
            rates.input,
            rates.output,
            rates.cache_creation,
            rates.cache_read,
        ]) {
            *weight += tokens;
            *sum += tokens * rate;
        }
        priced.last_at = priced.last_at.max(at);
    }
}

struct SessionBucket {
    models: Vec<ModelSlot>,
    first_ms: i64,
    last_ms: i64,
    target: Arc<str>,
}

fn sessions_from_rows(rows: &[&ScanRow], srows: &[&ScanRow], pricing: &dyn Pricing) -> Vec<Value> {
    let mut sessions = Vec::new();
    each_session(rows, srows, pricing, |session| sessions.push(session));
    sessions
}

fn each_session(rows: &[&ScanRow], srows: &[&ScanRow], pricing: &dyn Pricing, mut each: impl FnMut(Value)) {
    let mut by_hour: HashMap<(String, (Option<String>, Arc<str>)), PricedHours> = HashMap::new();
    let mut resolved: HashMap<(Option<String>, Arc<str>), PricingResolution> = HashMap::new();
    unlogged_by_hour(rows, srows, pricing, &mut resolved, &mut by_hour);
    let mut order: Vec<SessionBucket> = Vec::new();
    let mut ids: Vec<&str> = Vec::new();
    let mut sessions: HashMap<&str, usize> = HashMap::new();
    for row in srows {
        let session_id = row.session.as_deref().unwrap_or("");
        if session_id.is_empty() {
            continue;
        }
        let (first, last) = (row.first.unwrap_or(0), row.last.unwrap_or(0));
        if last < first {
            continue;
        }
        let index = match sessions.get(session_id) {
            Some(index) => *index,
            None => {
                if sessions.len() >= MAX_SESSION_ROWS {
                    continue;
                }
                sessions.insert(session_id, order.len());
                ids.push(session_id);
                order.push(SessionBucket {
                    models: Vec::new(),
                    first_ms: first,
                    last_ms: last,
                    target: Arc::clone(&row.kind),
                });
                order.len() - 1
            }
        };
        let bucket = &mut order[index];
        bucket.first_ms = bucket.first_ms.min(first);
        bucket.last_ms = bucket.last_ms.max(last);
        bucket.target = Arc::clone(&row.kind);
        let provider = scan_provider(&row.kind, Some(&row.model), row.provider.as_deref());
        let provider = normalize_provider(Some(routing(row, &provider)));
        let key = (provider, Arc::clone(&row.model));
        let model = match bucket.models.iter().position(|model| model.key == key) {
            Some(position) => &mut bucket.models[position],
            None => {
                bucket.models.push(ModelSlot {
                    key,
                    tokens: [0; 4],
                    logged: 0.0,
                    unlogged: [0.0; 4],
                    first_ms: first,
                    last_ms: last,
                });
                bucket.models.last_mut().expect("model just pushed")
            }
        };
        let tokens = entry_tokens(row);
        for (total, value) in model.tokens.iter_mut().zip(tokens) {
            *total += value;
        }
        model.first_ms = model.first_ms.min(first);
        model.last_ms = model.last_ms.max(last);
        if known_cost(row) {
            model.logged += row.cost;
        } else {
            for (pending, value) in model.unlogged.iter_mut().zip(tokens) {
                *pending += value as f64;
            }
        }
    }
    let mut sorted: Vec<(String, &str, SessionBucket)> = ids
        .into_iter()
        .zip(order)
        .map(|(session_id, bucket)| (iso(bucket.last_ms), session_id, bucket))
        .collect();
    sorted.sort_by(|a, b| b.0.cmp(&a.0));
    for (last, session_id, bucket) in sorted {
        let mut breakdowns: Vec<(f64, Value)> = Vec::new();
        for model in bucket.models {
            let (provider, name) = &model.key;
            let resolution = resolved
                .entry(model.key.clone())
                .or_insert_with(|| pricing.resolve(name, provider.as_deref()));
            let hours = by_hour.get(&(session_id.to_owned(), model.key.clone()));
            let at = hours.map_or(model.last_ms, |hours| hours.last_at);
            let late = resolution.price.at(at);
            let (covered, rest) = covered_by_hours(model.unlogged, hours);
            let mut unlogged_cost = listed(rest, resolution.price.at(model.first_ms));
            if let Some(hours) = hours {
                unlogged_cost += listed(covered, weighted_rates(hours, late));
            }
            let cost = model.logged + unlogged_cost;
            let fallback = if resolution.source == "fallback" {
                unlogged_cost
            } else {
                0.0
            };
            let mut breakdown = Map::new();
            breakdown.insert("modelName".into(), json!(&**name));
            if let Some(provider) = provider {
                breakdown.insert("provider".into(), json!(provider));
            }
            for (field, value) in TOKEN_FIELDS.iter().zip(model.tokens) {
                breakdown.insert((*field).into(), json!(value));
            }
            breakdown.insert("cost".into(), json!(cost));
            if fallback > 0.0 {
                breakdown.insert("fallbackCost".into(), json!(fallback));
            }
            breakdowns.push((cost, Value::Object(breakdown)));
        }
        breakdowns.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut session = Map::new();
        session.insert("sessionId".into(), json!(session_id));
        session.insert("firstActivity".into(), json!(iso(bucket.first_ms)));
        session.insert("lastActivity".into(), json!(last));
        session.insert(
            "modelBreakdowns".into(),
            Value::Array(breakdowns.into_iter().map(|(_, b)| b).collect()),
        );
        session.insert("target".into(), json!(&*bucket.target));
        each(Value::Object(session));
    }
}

pub fn worker_from_rows(rows: &[&ScanRow], srows: &[&ScanRow], host: &str, now: i64, pricing: &dyn Pricing) -> Value {
    let (cells, future) = cells_from_rows(rows, srows, now, pricing);
    let session = sessions_from_rows(rows, srows, pricing);
    let mut result = Map::new();
    result.insert("hourly".into(), json!([]));
    result.insert("cells".into(), Value::Array(cells));
    if future > 0 {
        result.insert("futureDated".into(), json!(future));
    }
    result.insert("host".into(), json!(host));
    result.insert("session".into(), Value::Array(session));
    Value::Object(result)
}

pub fn worker_for_report(rows: &[&ScanRow], srows: &[&ScanRow], host: &str, now: i64, pricing: &dyn Pricing) -> Value {
    let (cells, future) = cells_from_rows(rows, srows, now, pricing);
    let limit = now + crate::report::FUTURE_SLACK_MS;
    let mut sessions = crate::report::SessionsOf::new(limit);
    each_session(rows, srows, pricing, |session| sessions.push(&session));
    let mut result = Map::new();
    result.insert("hourly".into(), json!([]));
    result.insert("cells".into(), Value::Array(cells));
    if future > 0 {
        result.insert("futureDated".into(), json!(future));
    }
    result.insert("host".into(), json!(host));
    result.insert("session".into(), json!([]));
    result.insert("reportSessions".into(), Value::Array(sessions.finish()));
    result.insert("reportSessionsLimit".into(), json!(limit));
    Value::Object(result)
}

pub fn cells_of_rows(rows: &[&ScanRow], srows: &[&ScanRow], now: i64, pricing: &dyn Pricing) -> Vec<Value> {
    cells_from_rows(rows, srows, now, pricing).0
}

pub fn report_messages(msgs: &[&ScanMessage], now: i64, pricing: &dyn Pricing) -> (Vec<Value>, u64) {
    let mut messages = Vec::new();
    let refused = each_report_message(msgs, now + FUTURE_SLACK_MS, pricing, |message| {
        messages.push(json!({
            "at": message.at,
            "key": message.key,
            "sessionKey": message.session_key,
            "route": message.route,
            "modelRaw": message.model_raw,
            "inputTokens": message.input_tokens,
            "outputTokens": message.output_tokens,
            "cacheCreationTokens": message.cache_creation_tokens,
            "cacheReadTokens": message.cache_read_tokens,
            "loggedCostUsd": message.logged_cost_usd,
            "costUsd": message.cost_usd,
            "fallbackCostUsd": message.fallback_cost_usd,
        }));
    });
    (messages, refused.future)
}

pub fn each_report_message(
    msgs: &[&ScanMessage],
    latest: i64,
    pricing: &dyn Pricing,
    mut output: impl FnMut(crate::contract::Message),
) -> RefusedMessages {
    let mut resolved: HashMap<(String, String), PricingResolution> = HashMap::new();
    let mut refused = RefusedMessages::default();
    for msg in msgs {
        let Some(at) = msg.at else {
            refused.unusable += 1;
            continue;
        };
        if at < crate::contract::EARLIEST_MS as i64 {
            continue;
        }
        if at > latest {
            refused.future += 1;
            continue;
        }
        if !is_hex16(&msg.key) {
            refused.unusable += 1;
            continue;
        }
        let tokens = entry_message_tokens(msg);
        if tokens.iter().any(|t| *t > crate::contract::MAX_TOKENS) {
            refused.unusable += 1;
            continue;
        }
        let logged = if msg.cost.is_finite() && msg.cost > 0.0 {
            msg.cost
        } else {
            0.0
        };
        if tokens.iter().sum::<u64>() == 0 && logged <= 0.0 {
            continue;
        }
        let provider = scan_provider(&msg.kind, Some(&msg.model), msg.provider.as_deref());
        let provider_word = provider.as_deref().unwrap_or(&msg.kind);
        let model_raw = model_label(&msg.model);
        let route = if is_kimi_code_usage(Some(&model_raw), Some(provider_word)) {
            "kimi-code".to_string()
        } else {
            route_label(Some(provider_word))
        };
        let resolution = resolved
            .entry((route.clone(), model_raw.clone()))
            .or_insert_with(|| pricing.resolve(&model_raw, if route.is_empty() { None } else { Some(route.as_str()) }));
        let listed = if logged > 0.0 {
            0.0
        } else {
            listed(tokens.map(|v| v as f64), resolution.price.at(at))
        };
        let cost_usd = logged + listed;
        let fallback_usd = if resolution.source == "fallback" { listed } else { 0.0 };
        let usd_ok = |v: f64| v.is_finite() && (0.0..=crate::contract::MAX_USD).contains(&v);
        if !usd_ok(cost_usd) || !usd_ok(logged) || !usd_ok(fallback_usd) || fallback_usd > cost_usd + 1e-9 {
            refused.unusable += 1;
            continue;
        }
        let [input_tokens, output_tokens, cache_creation_tokens, cache_read_tokens] = tokens;
        output(crate::contract::Message {
            at: iso(at),
            key: msg.key.to_string(),
            session_key: msg.session.as_deref().filter(|key| is_hex16(key)).map(str::to_owned),
            route,
            model_raw,
            input_tokens,
            output_tokens,
            cache_creation_tokens,
            cache_read_tokens,
            logged_cost_usd: (logged > 0.0).then_some(logged),
            cost_usd: Some(cost_usd),
            fallback_cost_usd: Some(fallback_usd),
            ..Default::default()
        });
    }
    refused
}

fn entry_message_tokens(msg: &ScanMessage) -> [u64; 4] {
    let [input, output, read, write] = msg.tokens;
    [input, output, write, read]
}

pub fn worker_from_scan(
    rows: &[Value],
    srows: &[Value],
    _kind: &str,
    host: &str,
    now: i64,
    pricing: &dyn Pricing,
) -> Value {
    let mut interner = Interner::default();
    let mut typed =
        |rows: &[Value]| -> Vec<ScanRow> { rows.iter().map(|row| ScanRow::from_value(row, &mut interner)).collect() };
    let (rows, srows) = (typed(rows), typed(srows));
    worker_from_rows(
        &rows.iter().collect::<Vec<_>>(),
        &srows.iter().collect::<Vec<_>>(),
        host,
        now,
        pricing,
    )
}

#[cfg(test)]
#[path = "collect_value_oracle.rs"]
mod oracle;

#[cfg(test)]
mod tests {
    use super::*;

    fn rates(input: f64, output: f64) -> Rates {
        Rates {
            input,
            output,
            cache_creation: 0.0,
            cache_read: 0.0,
        }
    }

    struct FixedPricing;

    impl Pricing for FixedPricing {
        fn resolve(&self, _model: &str, _provider: Option<&str>) -> PricingResolution {
            PricingResolution {
                price: Price::one(rates(2.0, 0.0)),
                source: "fallback".to_owned(),
            }
        }
    }

    struct StepChange {
        from: i64,
    }

    impl Pricing for StepChange {
        fn resolve(&self, _model: &str, _provider: Option<&str>) -> PricingResolution {
            PricingResolution {
                price: Price::new(rates(1.0, 0.0), vec![(self.from, rates(2.0, 0.0))]),
                source: "builtin".to_owned(),
            }
        }
    }

    struct InputOnlyStep {
        from: i64,
    }

    impl Pricing for InputOnlyStep {
        fn resolve(&self, _model: &str, _provider: Option<&str>) -> PricingResolution {
            PricingResolution {
                price: Price::new(rates(1.0, 5.0), vec![(self.from, rates(2.0, 5.0))]),
                source: "builtin".to_owned(),
            }
        }
    }

    struct Counted {
        calls: std::cell::Cell<usize>,
        price: Price,
    }

    impl Pricing for Counted {
        fn resolve(&self, _model: &str, _provider: Option<&str>) -> PricingResolution {
            self.calls.set(self.calls.get() + 1);
            PricingResolution {
                price: self.price.clone(),
                source: "builtin".to_owned(),
            }
        }
    }

    const CHANGE: i64 = 1_798_790_400_000;

    fn hour_row(at: i64, tokens: [u64; 4]) -> ScanRow {
        let label = iso(at.div_euclid(HOUR) * HOUR)[..16].replace('T', " ");
        ScanRow {
            kind: Arc::from("agy"),
            model: Arc::from("a-model-whose-price-changed"),
            file: Arc::from("a".repeat(64)),
            session: Some(Arc::from("0123456789abcdef")),
            tokens,
            events: 1,
            hour: Some(label.into()),
            ..ScanRow::default()
        }
    }

    fn changed_hour(at: i64) -> ScanRow {
        hour_row(at, [1_000_000, 0, 0, 0])
    }

    #[test]
    fn price_of_keeps_every_segment_the_resolver_answers() {
        let holds = aac_num::holds::Holds::new([1.0, 5.0, 0.0, 0.1], vec![(CHANGE, [2.0, 5.0, 0.0, 0.1])]);
        let price = price_of(&holds);
        assert_eq!(price.at(CHANGE - 1).input, 1.0, "before the change");
        assert_eq!(price.at(CHANGE).input, 2.0, "from the change");
        assert_eq!(price.at(CHANGE).output, 5.0);
        assert_eq!(price.at(CHANGE).cache_read, 0.1);
    }

    #[test]
    fn each_hour_costs_the_price_of_its_own_hour() {
        let rows = [changed_hour(CHANGE - HOUR), changed_hour(CHANGE)];
        let refs: Vec<&ScanRow> = rows.iter().collect();
        let worker = worker_from_rows(&refs, &[], "ubuntu", CHANGE + 30 * HOUR, &StepChange { from: CHANGE });
        let mut costs: Vec<f64> = worker["cells"]
            .as_array()
            .expect("cells")
            .iter()
            .map(|cell| cell["costUsd"].as_f64().expect("a finite cost"))
            .collect();
        costs.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
        assert_eq!(costs, vec![1.0, 2.0]);
    }

    #[test]
    fn a_record_filed_late_costs_its_own_hour() {
        let rows = [changed_hour(CHANGE - HOUR)];
        let refs: Vec<&ScanRow> = rows.iter().collect();
        let on_the_day = worker_from_rows(&refs, &[], "ubuntu", CHANGE - HOUR, &StepChange { from: CHANGE });
        let a_month_later = worker_from_rows(
            &refs,
            &[],
            "ubuntu",
            CHANGE + 30 * 24 * HOUR,
            &StepChange { from: CHANGE },
        );
        assert_eq!(on_the_day, a_month_later);
        assert_eq!(on_the_day["cells"][0]["costUsd"], 1.0);
    }

    #[test]
    fn a_session_that_spans_a_change_is_priced_by_its_hourly_rows() {
        let rows = [changed_hour(CHANGE - HOUR), changed_hour(CHANGE)];
        let refs: Vec<&ScanRow> = rows.iter().collect();
        let session = ScanRow {
            first: Some(CHANGE - HOUR),
            last: Some(CHANGE + 60_000),
            hour: None,
            tokens: [2_000_000, 0, 0, 0],
            ..changed_hour(CHANGE)
        };
        let worker = worker_from_rows(
            &refs,
            &[&session],
            "ubuntu",
            CHANGE + 30 * HOUR,
            &StepChange { from: CHANGE },
        );
        let breakdown = &worker["session"][0]["modelBreakdowns"][0];
        assert_eq!(breakdown["inputTokens"], 2_000_000);
        assert_eq!(breakdown["cost"], 3.0);
    }

    struct StepFor {
        from: i64,
        stepped: &'static str,
    }

    impl Pricing for StepFor {
        fn resolve(&self, model: &str, _provider: Option<&str>) -> PricingResolution {
            let price = if model == self.stepped {
                Price::new(rates(1.0, 0.0), vec![(self.from, rates(2.0, 0.0))])
            } else {
                Price::one(rates(1.0, 0.0))
            };
            PricingResolution {
                price,
                source: "builtin".to_owned(),
            }
        }
    }

    fn session_row(model: &'static str, first: i64, last: i64) -> ScanRow {
        ScanRow {
            model: Arc::from(model),
            first: Some(first),
            last: Some(last),
            hour: None,
            tokens: [1_000_000, 0, 0, 0],
            ..changed_hour(CHANGE)
        }
    }

    #[test]
    fn a_session_prices_each_model_from_its_own_first_hour() {
        let pricing = StepFor {
            from: CHANGE,
            stepped: "b-model",
        };
        let costs = |second: ScanRow| -> Vec<(String, f64)> {
            let rows = [session_row("a-model", CHANGE - 20 * HOUR, CHANGE + 20 * HOUR), second];
            let srows: Vec<&ScanRow> = rows.iter().collect();
            let worker = worker_from_rows(&[], &srows, "ubuntu", CHANGE + 30 * HOUR, &pricing);
            let mut out: Vec<(String, f64)> = worker["session"][0]["modelBreakdowns"]
                .as_array()
                .expect("the session's models")
                .iter()
                .map(|model| {
                    (
                        model["modelName"].as_str().expect("a model").to_owned(),
                        model["cost"].as_f64().expect("a cost"),
                    )
                })
                .collect();
            out.sort_by(|a, b| a.0.cmp(&b.0));
            out
        };
        assert_eq!(
            costs(session_row("b-model", CHANGE + HOUR, CHANGE + 2 * HOUR)),
            vec![("a-model".to_owned(), 1.0), ("b-model".to_owned(), 2.0)],
            "a model begun after the change pays the changed price"
        );
        assert_eq!(
            costs(session_row("b-model", CHANGE - 2 * HOUR, CHANGE + 2 * HOUR)),
            vec![("a-model".to_owned(), 1.0), ("b-model".to_owned(), 1.0)],
            "a model begun before it pays the old one"
        );
    }

    #[test]
    fn a_change_in_one_token_type_leaves_the_other_types_alone() {
        let rows = [
            hour_row(CHANGE - HOUR, [4_000_000, 0, 0, 0]),
            hour_row(CHANGE, [0, 1_000_000, 0, 0]),
        ];
        let refs: Vec<&ScanRow> = rows.iter().collect();
        let session = ScanRow {
            first: Some(CHANGE - HOUR),
            last: Some(CHANGE + 60_000),
            hour: None,
            tokens: [4_000_000, 1_000_000, 0, 0],
            ..changed_hour(CHANGE)
        };
        let worker = worker_from_rows(
            &refs,
            &[&session],
            "ubuntu",
            CHANGE + 30 * HOUR,
            &InputOnlyStep { from: CHANGE },
        );
        let breakdown = &worker["session"][0]["modelBreakdowns"][0];
        assert_eq!(breakdown["cost"], 9.0);
    }

    const AWKWARD_HOURS: [[u64; 4]; 10] = [
        [873_340, 823_020, 352_042, 199_882],
        [514_406, 195_972, 372_877, 881_422],
        [173_286, 305_777, 861_623, 32_968],
        [618_160, 17_303, 204_929, 712_303],
        [713_985, 182_565, 90_462, 744_132],
        [368_032, 439_070, 261_441, 252_340],
        [132_052, 683_477, 800_300, 571_637],
        [899_152, 81_071, 74_212, 621_389],
        [662_844, 48_703, 339_535, 529_759],
        [89_839, 591_643, 685_910, 153_985],
    ];

    #[test]
    fn a_session_of_a_model_without_a_dated_price_keeps_its_exact_cost() {
        let rows: Vec<ScanRow> = AWKWARD_HOURS
            .iter()
            .enumerate()
            .map(|(index, tokens)| hour_row(CHANGE + index as i64 * HOUR, *tokens))
            .collect();
        let refs: Vec<&ScanRow> = rows.iter().collect();
        let mut totals = [0u64; 4];
        for tokens in AWKWARD_HOURS {
            for (total, value) in totals.iter_mut().zip(tokens) {
                *total += value;
            }
        }
        let session = ScanRow {
            first: Some(CHANGE),
            last: Some(CHANGE + 9 * HOUR + 60_000),
            hour: None,
            tokens: totals,
            ..changed_hour(CHANGE)
        };
        let price = Price::one(Rates {
            input: 3.0,
            output: 15.0,
            cache_creation: 3.75,
            cache_read: 0.3,
        });
        let pricing = Counted {
            calls: std::cell::Cell::new(0),
            price,
        };
        let worker = worker_from_rows(&refs, &[&session], "ubuntu", CHANGE + 30 * HOUR, &pricing);
        let cost = worker["session"][0]["modelBreakdowns"][0]["cost"]
            .as_f64()
            .expect("a cost");
        let exact = (totals[0] as f64 / 1_000_000.0) * 3.0
            + (totals[1] as f64 / 1_000_000.0) * 15.0
            + (totals[2] as f64 / 1_000_000.0) * 0.3
            + (totals[3] as f64 / 1_000_000.0) * 3.75;
        assert_eq!(cost, exact);
    }

    #[test]
    fn a_message_is_filed_at_its_own_hour_and_not_at_the_latest_one() {
        let messages: Vec<ScanMessage> = [CHANGE - 2 * HOUR, CHANGE + 2 * HOUR]
            .iter()
            .enumerate()
            .map(|(index, at)| ScanMessage {
                kind: Arc::from("agy"),
                file: Arc::from("a".repeat(64)),
                key: Arc::from(format!("{index:016x}")),
                at: Some(*at),
                session: Some(Arc::from("0123456789abcdef")),
                model: Arc::from("a-model-whose-price-changed"),
                provider: Some(Arc::from("google")),
                tokens: [1_000_000, 0, 0, 0],
                cost: 0.0,
            })
            .collect();
        let refs: Vec<&ScanMessage> = messages.iter().collect();
        let pricing = StepChange { from: CHANGE };
        let (filled, _) = report_messages(&refs, CHANGE + 30 * HOUR, &pricing);
        let costs: Vec<f64> = filled
            .iter()
            .map(|message| message["costUsd"].as_f64().expect("a cost"))
            .collect();
        assert_eq!(costs, vec![1.0, 2.0], "each message keeps the price of its hour");
    }

    #[test]
    fn one_lookup_prices_every_message_of_a_model_and_route() {
        let messages: Vec<ScanMessage> = (0..200)
            .map(|index| ScanMessage {
                kind: Arc::from("agy"),
                file: Arc::from("a".repeat(64)),
                key: Arc::from(format!("{index:016x}")),
                at: Some(CHANGE - HOUR + index * 60_000),
                session: Some(Arc::from("0123456789abcdef")),
                model: Arc::from("a-model-whose-price-changed"),
                provider: Some(Arc::from("google")),
                tokens: [1_000, 2_000, 0, 3_000],
                cost: 0.0,
            })
            .collect();
        let refs: Vec<&ScanMessage> = messages.iter().collect();
        let pricing = Counted {
            calls: std::cell::Cell::new(0),
            price: Price::new(rates(1.0, 0.0), vec![(CHANGE, rates(2.0, 0.0))]),
        };
        let (filled, _) = report_messages(&refs, CHANGE + 30 * HOUR, &pricing);
        assert_eq!(filled.len(), 200);
        assert_eq!(pricing.calls.get(), 1);
    }

    #[test]
    fn a_session_that_lies_on_one_side_of_a_change_is_exact() {
        let rows = [changed_hour(CHANGE - 3 * HOUR), changed_hour(CHANGE - HOUR)];
        let refs: Vec<&ScanRow> = rows.iter().collect();
        let session = ScanRow {
            first: Some(CHANGE - 3 * HOUR),
            last: Some(CHANGE - 60_000),
            hour: None,
            tokens: [2_000_000, 0, 0, 0],
            ..changed_hour(CHANGE - HOUR)
        };
        let worker = worker_from_rows(
            &refs,
            &[&session],
            "ubuntu",
            CHANGE + 30 * HOUR,
            &StepChange { from: CHANGE },
        );
        let breakdown = &worker["session"][0]["modelBreakdowns"][0];
        assert_eq!(breakdown["inputTokens"], 2_000_000);
        assert_eq!(breakdown["cost"], 2.0);
    }

    #[test]
    fn a_session_without_hourly_rows_is_priced_at_its_first_moment() {
        let session = ScanRow {
            first: Some(CHANGE - HOUR),
            last: Some(CHANGE + 60_000),
            hour: None,
            ..changed_hour(CHANGE)
        };
        let worker = worker_from_rows(
            &[],
            &[&session],
            "ubuntu",
            CHANGE + 30 * HOUR,
            &StepChange { from: CHANGE },
        );
        let breakdown = &worker["session"][0]["modelBreakdowns"][0];
        assert_eq!(breakdown["cost"], 1.0);
    }

    #[test]
    fn typed_grok_rows_publish_and_trim_like_the_value_report() {
        use crate::activity::IngestResult;
        use crate::report::{Ingestor, OwnedReportArgs, build_activity_reports_owned, build_scanner_report};
        use std::collections::HashSet;

        let now = 1_795_000_000_000;
        let start = now - 24 * HOUR;
        let hour = |at: i64| iso(at.div_euclid(HOUR) * HOUR)[..16].replace('T', " ");
        let row = ScanRow {
            kind: Arc::from("grok"),
            model: Arc::from("grok-4.6"),
            file: Arc::from("a".repeat(64)),
            session: Some(Arc::from("0123456789abcdef")),
            tokens: [1_000_000, 10, 20, 30],
            events: 3,
            hour: Some(hour(now - HOUR).into()),
            ..ScanRow::default()
        };
        let future = ScanRow {
            hour: Some(hour(now + 3 * HOUR).into()),
            ..row.clone()
        };
        let session = ScanRow {
            first: Some(now - HOUR),
            last: Some(now - 60_000),
            hour: None,
            ..row.clone()
        };
        let rows = [&row, &future];
        let sessions = [&session];
        let source = json!({"tool":"grok", "host":"ubuntu", "state":"ok", "counts":{"futureDated":2}});
        let mut partial = source.clone();
        partial["state"] = json!("partial");
        partial["verifiedGrokWindow"] = json!(true);
        let mut old_trimmer = Ingestor::default();
        let mut new_trimmer = Ingestor::default();
        for source in [source.clone(), source, partial] {
            let states = [source.clone()];
            let old = build_activity_reports_owned(OwnedReportArgs {
                local: HashMap::new(),
                remote: vec![
                    json!({"tool":"grok", "host":"ubuntu", "data": worker_for_report(&rows, &sessions, "ubuntu", now, &FixedPricing)}),
                ],
                states: &states,
                window_from_ms: start,
                now,
                local_complete: &HashSet::new(),
                scanner_owned: &HashSet::from(["grok".to_owned()]),
            });
            let typed = build_scanner_report(
                &source,
                start,
                now,
                scanner_rows_for_report(&rows, &sessions, now, &FixedPricing),
            )
            .unwrap();
            let expected: crate::contract::Report = serde_json::from_value(old[0].clone()).unwrap();
            assert_eq!(
                serde_json::to_value(&expected).unwrap(),
                serde_json::to_value(&typed).unwrap()
            );
            let (old_trimmed, old_remember) = old_trimmer.trim(&old);
            let (new_trimmed, new_remember) = new_trimmer.trim_scanner_report(typed);
            let expected: crate::contract::Report = serde_json::from_value(old_trimmed[0].clone()).unwrap();
            assert_eq!(
                serde_json::to_value(&expected).unwrap(),
                serde_json::to_value(&new_trimmed).unwrap()
            );
            old_trimmer.accept(old_remember, &IngestResult::default());
            new_trimmer.accept(vec![new_remember], &IngestResult::default());
        }
    }

    #[test]
    fn review_neon_l2_session_cost_respects_unknown_and_non_finite_stamps() {
        let row = |session: &str, basis: &str, cost| ScanRow {
            kind: Arc::from("grok"),
            model: Arc::from("grok-4.6"),
            session: Some(Arc::from(session)),
            tokens: [1_000_000, 0, 0, 0],
            cost,
            cost_basis: Some(Arc::from(basis)),
            ..ScanRow::default()
        };
        let unknown = row("unknown", "unknown", 5.0);
        let non_finite = row("non-finite", "stamped", f64::INFINITY);
        let zero = row("stamped-zero", "stamped", 0.0);
        let sessions = sessions_from_rows(&[], &[&unknown, &non_finite, &zero], &FixedPricing);
        let costs: Vec<_> = sessions
            .iter()
            .map(|session| session["modelBreakdowns"][0]["cost"].clone())
            .collect();
        assert_eq!(costs, [json!(2.0), json!(2.0), json!(0.0)]);
    }

    mod sessions_over_a_change {
        use super::*;

        const DAY: i64 = 24 * HOUR;

        fn session_cost(hours: &[i64], first: i64, last: i64) -> serde_json::Value {
            let rows: Vec<ScanRow> = hours.iter().map(|at| changed_hour(*at)).collect();
            let refs: Vec<&ScanRow> = rows.iter().collect();
            let session = ScanRow {
                first: Some(first),
                last: Some(last),
                hour: None,
                tokens: [2_000_000, 0, 0, 0],
                ..changed_hour(last)
            };
            let worker = worker_from_rows(
                &refs,
                &[&session],
                "ubuntu",
                last + 60_000,
                &StepChange { from: CHANGE },
            );
            worker["session"][0]["modelBreakdowns"][0]["cost"].clone()
        }

        #[test]
        fn a_session_older_than_its_hours_keeps_the_old_price_for_its_old_tokens() {
            let (old, new) = (CHANGE - DAY, CHANGE + 40 * DAY);
            assert_eq!(session_cost(&[new], old, new + 60_000), 3.0);
        }

        #[test]
        fn a_session_with_all_its_hours_costs_both_prices() {
            let (old, new) = (CHANGE - DAY, CHANGE + 20 * DAY);
            assert_eq!(session_cost(&[old, new], old, new + 60_000), 3.0);
        }
    }
}
