//! GET /api/accounts/analytics without its activity block: the port of
//! `src/web-server/services/account-analytics-compose.ts` (`analyticsAvailableRange` and
//! `composeAccountAnalytics`), plus `dashboardRegistryFacts`/`analyticsProviderRows` and the two
//! identities. Inputs are what the TS computation already read, in the M3 presentation envelope
//! (`rustReadInput`): `Date.parse`, `toISOString` and `localeCompare` answers come from its facts,
//! never from host formatting. This module reads nothing; every unproven value is a [`Refuse`].
use crate::spread::{Admit, Refuse, Spread, req, truthy, utf16_len};
use aac_core::{AccountKey, ProviderId};
use aac_status::read_context::{Context, Envelope};
use serde_json::{Map, Value, json};
use std::{borrow::Cow, cmp::Ordering, collections::HashMap};

const HOUR_MS: f64 = 3_600_000.0;
const DAY_MS: f64 = 86_400_000.0;
const RETAINED_MS: f64 = 31.0 * DAY_MS;
const STORE_RETENTION_DAYS: i64 = 90;
const MAX_POINTS_PER_WINDOW: usize = 249;
const MAX_WINDOWS: usize = 256;

type Object = Map<String, Value>;

fn num(object: &Object, key: &str) -> Admit<f64> {
    req(object.get(key).and_then(Value::as_f64))
}

fn text<'a>(object: &'a Object, key: &str) -> Admit<&'a str> {
    req(object.get(key).and_then(Value::as_str))
}

fn nullable_num(object: &Object, key: &str) -> Admit<Option<f64>> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => Ok(Some(req(value.as_f64())?)),
    }
}

/// `Math.max` / `Math.min` for non-NaN doubles, including the signed-zero rules.
pub(crate) fn js_max(a: f64, b: f64) -> f64 {
    if a == b {
        if a.is_sign_positive() { a } else { b }
    } else if a > b {
        a
    } else {
        b
    }
}
pub(crate) fn js_min(a: f64, b: f64) -> f64 {
    if a == b {
        if a.is_sign_negative() { a } else { b }
    } else if a < b {
        a
    } else {
        b
    }
}

/// An integral JavaScript time value (|t| <= 8.64e15, exact in i64).
fn time(value: f64) -> Admit<i64> {
    if value.is_finite() && value.fract() == 0.0 && value.abs() <= 8.64e15 {
        #[allow(clippy::cast_possible_truncation)]
        Ok(value as i64)
    } else {
        Err(Refuse)
    }
}

/// `new Date(t).toISOString()` from the presentation facts (missing marks the context invalid).
fn iso(ctx: &Context, value: f64) -> Admit<Value> {
    Ok(ctx.iso(Some(time(value)?)))
}

/// A string `Date.parse`; `None` is NaN. The facts hold every finite parse of a string shaped
/// `YYYY-MM-DDT…`, so such a string without one is NaN; the empty string is NaN; any other
/// spelling is refused (engines differ on non-standard forms).
fn parse_time(ctx: &Context, value: Option<&Value>) -> Admit<Option<f64>> {
    let Some(Value::String(text)) = value else {
        return Err(Refuse);
    };
    match crate::js::date_parse(ctx, text) {
        #[allow(clippy::cast_precision_loss)]
        Some(ms) => Ok(ms.map(|ms| ms as f64)),
        None => Err(Refuse),
    }
}

pub(crate) fn bucket_minutes(span: f64) -> i64 {
    if span <= DAY_MS + 2.0 * HOUR_MS {
        10
    } else if span <= 7.0 * DAY_MS + 2.0 * HOUR_MS {
        60
    } else if span <= 31.0 * DAY_MS + 2.0 * HOUR_MS {
        180
    } else {
        1440
    }
}

/// One resolved range: `ResolvedAccountAnalyticsRange`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Range {
    pub(crate) preset: String,
    pub(crate) from: f64,
    pub(crate) to: f64,
    pub(crate) tz: String,
    pub(crate) bucket_minutes: f64,
}

impl Range {
    pub(crate) fn decode(value: Option<&Value>) -> Admit<Self> {
        let object = req(value.and_then(Value::as_object))?;
        Ok(Self {
            preset: text(object, "preset")?.to_owned(),
            from: num(object, "from")?,
            to: num(object, "to")?,
            tz: text(object, "tz")?.to_owned(),
            bucket_minutes: num(object, "bucketMinutes")?,
        })
    }
}

/// `accountAnalyticsIdentity` (`aac_core::AccountKey`). Only ASCII addresses are admitted, so
/// JavaScript and Rust lowercase them identically.
fn account_identity(account: &Account) -> Admit<Cow<'_, str>> {
    if let Some(identity) = &account.stored_identity {
        return Ok(Cow::Borrowed(identity));
    }
    let account = &account.value;
    let provider = ProviderId::new(req(account.get("provider").and_then(Value::as_str))?)
        .map_err(|_| Refuse)?;
    let id = req(account.get("id").and_then(Value::as_str))?;
    let email = match account.get("email") {
        None | Some(Value::Null) => None,
        Some(Value::String(email)) if email.is_ascii() => Some(email.as_str()),
        Some(_) => return Err(Refuse),
    };
    AccountKey::derive(&provider, id, email)
        .map(|key| Cow::Owned(key.as_str().to_owned()))
        .map_err(|_| Refuse)
}

/// `analyticsWindowIdentity`: `[key, kind ?? null, unit]` plus a truthy pool id. Only equality
/// of identities is used, so any injective encoding of those text-or-null parts is exact.
fn window_identity(window: &Spread) -> Admit<String> {
    let part = |key: &str| -> Admit<Value> {
        match window.get(key) {
            None | Some(Value::Null) => Ok(Value::Null),
            Some(value @ Value::String(_)) => Ok(value.clone()),
            Some(_) => Err(Refuse),
        }
    };
    let mut parts = vec![part("key")?, part("kind")?, part("unit")?];
    match window.get("poolId") {
        None | Some(Value::Null) => {}
        Some(Value::String(pool)) if pool.is_empty() => {}
        Some(pool @ Value::String(_)) => parts.push(pool.clone()),
        Some(_) => return Err(Refuse),
    }
    Ok(Value::Array(parts).to_string())
}

/// A dashboard account (entries) and its windows (each entries).
struct Account {
    value: Spread,
    stored_identity: Option<String>,
    windows: Vec<Spread>,
}

fn decode_account(value: &Value) -> Admit<Account> {
    let value = Spread::decode(value)?;
    let windows = req(value.get("windows").and_then(Value::as_array))?
        .iter()
        .map(Spread::decode_or_object)
        .collect::<Admit<Vec<_>>>()?;
    req(value.get("provider").and_then(Value::as_str))?;
    req(value.get("id").and_then(Value::as_str))?;
    Ok(Account {
        value,
        stored_identity: None,
        windows,
    })
}

/// One retained quota observation, with its windows decoded.
pub(crate) struct Record {
    value: Object,
    identity: String,
    sampled_at: String,
    windows: Vec<Spread>,
}

fn decode_record(value: &Value) -> Admit<Record> {
    let object = req(value.as_object())?;
    let windows = req(object.get("windows").and_then(Value::as_array))?
        .iter()
        .map(Spread::decode_or_object)
        .collect::<Admit<Vec<_>>>()?;
    text(object, "source")?;
    let mut meta = Object::with_capacity(object.len().saturating_sub(1));
    for (k, v) in object {
        if k != "windows" {
            meta.insert(k.clone(), v.clone());
        }
    }
    Ok(Record {
        identity: text(object, "identity")?.to_owned(),
        sampled_at: text(object, "sampledAt")?.to_owned(),
        value: meta,
        windows,
    })
}

// Consuming entry point for the native store; the compatibility decoder stays available.
pub(crate) fn native_records(value: Value) -> Admit<Vec<Record>> {
    let Value::Array(rows) = value else {
        return Err(Refuse);
    };
    rows.into_iter()
        .map(|row| {
            let Value::Object(mut object) = row else {
                return Err(Refuse);
            };
            let Some(Value::Array(windows)) = object.shift_remove("windows") else {
                return Err(Refuse);
            };
            let windows = windows
                .into_iter()
                .map(Spread::from_owned)
                .collect::<Admit<Vec<_>>>()?;
            text(&object, "source")?;
            Ok(Record {
                identity: text(&object, "identity")?.to_owned(),
                sampled_at: text(&object, "sampledAt")?.to_owned(),
                value: object,
                windows,
            })
        })
        .collect()
}

/// The historical account's identity was already resolved when the reading was stored.
/// Desktop Claude rows are selected per platform. Other quota accounts are shared.
fn historical_inventory(records: &[Record], registry: &Registry) -> Vec<Account> {
    let mut seen = std::collections::HashSet::new();
    let mut accounts = Vec::new();
    for record in records.iter().rev() {
        let (Some(provider), Some(id)) = (
            record.value.get("provider").and_then(Value::as_str),
            record.value.get("accountId").and_then(Value::as_str),
        ) else {
            continue;
        };
        let Some((_, label, _)) = registry
            .table
            .iter()
            .find(|(known, _, _)| known == provider)
        else {
            continue;
        };
        if !seen.insert(&record.identity) {
            continue;
        }
        let mut value = Spread::default();
        for (key, field) in [
            ("id", json!(id)),
            ("provider", json!(provider)),
            ("providerLabel", label.clone()),
            ("label", json!(id)),
            ("status", json!("unavailable")),
            ("platform", record.value["platform"].clone()),
        ] {
            value.set(key, Some(field));
        }
        accounts.push(Account {
            value,
            stored_identity: Some(record.identity.clone()),
            windows: Vec::new(),
        });
    }
    accounts.reverse();
    accounts
}

/// `dashboardRegistryFacts`.
struct Registry {
    /// Sorted rows: id, label, order.
    table: Vec<(String, Value, Value)>,
    visible: HashMap<String, bool>,
    hidden_providers: Vec<String>,
    hidden_accounts: Vec<String>,
}

fn string_set(settings: Option<&Object>, key: &str) -> Vec<String> {
    settings
        .and_then(|s| s.get(key))
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(|value| value.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

impl Registry {
    fn new(ctx: &Context, dashboard: &Object, table: &[Value]) -> Admit<Self> {
        let entries: Vec<&Object> = match dashboard.get("providers") {
            Some(Value::Array(values)) => values.iter().filter_map(Value::as_object).collect(),
            _ => Vec::new(),
        };
        let settings = dashboard.get("settings").and_then(Value::as_object);
        let hidden_providers = string_set(settings, "hiddenProviders");
        let hidden_accounts = string_set(settings, "hiddenAccountIds");
        let mut merged: Vec<(String, Value, Value, f64)> = Vec::new();
        let mut visible: HashMap<String, bool> = HashMap::new();
        for row in table {
            let row = req(row.as_object())?;
            let id = text(row, "id")?.to_owned();
            let row_label = req(row.get("label"))?.clone();
            let row_order = req(row.get("order"))?.clone();
            let entry = entries
                .iter()
                .find(|candidate| candidate.get("id").and_then(Value::as_str) == Some(id.as_str()));
            let label = match entry.and_then(|e| e.get("label")) {
                Some(Value::String(label)) if !label.is_empty() && utf16_len(label) <= 80 => {
                    json!(label)
                }
                _ => row_label,
            };
            let order = match entry.and_then(|e| e.get("order")) {
                Some(order @ Value::Number(_)) => order.clone(),
                _ => row_order,
            };
            let shown = match entry.and_then(|e| e.get("visible")) {
                Some(Value::Bool(shown)) => *shown,
                _ => !hidden_providers.contains(&id),
            };
            visible.insert(id.clone(), shown);
            let sort = req(order.as_f64())?;
            merged.push((id, label, order, sort));
        }
        // `a.order - b.order || a.id.localeCompare(b.id)`, with the TS collation ranks.
        merged.sort_by(|a, b| match a.3.partial_cmp(&b.3) {
            Some(Ordering::Equal) | None => ctx.compare(&a.0, &b.0),
            Some(order) => order,
        });
        Ok(Self {
            table: merged
                .into_iter()
                .map(|(id, label, order, _)| (id, label, order))
                .collect(),
            visible,
            hidden_providers,
            hidden_accounts,
        })
    }

    fn visible(&self, provider: &str) -> bool {
        self.visible
            .get(provider)
            .copied()
            .unwrap_or_else(|| !self.hidden_providers.iter().any(|id| id == provider))
    }

    fn hidden(&self, account: &Spread) -> Admit<bool> {
        if let Some(Value::Bool(own)) = account.get("hidden") {
            return Ok(*own);
        }
        let provider = req(account.get("provider").and_then(Value::as_str))?;
        let id = req(account.get("id").and_then(Value::as_str))?;
        Ok(!self.visible.get(provider).copied().unwrap_or(true)
            || self.hidden_accounts.iter().any(|hidden| hidden == id))
    }
}

const AMOUNTS: [&str; 7] = [
    "usedPercent",
    "remainingPercent",
    "used",
    "limit",
    "remaining",
    "resetAt",
    "expiresAt",
];

/// `point(record, window)`.
fn point(record: &Record, window: Option<&Spread>) -> Spread {
    let cached = window.and_then(|w| w.get("status")).and_then(Value::as_str) == Some("cached");
    let window_value = |key: &str| {
        window
            .and_then(|w| w.get(key))
            .filter(|value| !value.is_null())
            .cloned()
            .unwrap_or(Value::Null)
    };
    let mut point = Spread::default();
    let sampled = if cached {
        match window.and_then(|w| w.get("sampledAt")) {
            None | Some(Value::Null) => json!(""),
            Some(value) => value.clone(),
        }
    } else {
        json!(record.sampled_at)
    };
    point.set("sampledAt", Some(sampled));
    point.set("observedAt", record.value.get("observedAt").cloned());
    for key in AMOUNTS {
        point.set(key, Some(window_value(key)));
    }
    let source = record
        .value
        .get("source")
        .and_then(Value::as_str)
        .unwrap_or("");
    point.set(
        "source",
        Some(json!(if cached {
            format!("{source} (cached window)")
        } else {
            source.to_owned()
        })),
    );
    point.set("platform", record.value.get("platform").cloned());
    point.set(
        "status",
        if cached {
            Some(json!("cached"))
        } else {
            record.value.get("status").cloned()
        },
    );
    point.set("isActive", record.value.get("isActive").cloned());
    point
}

/// JavaScript `Map` with insertion order: `set` keeps an existing key's position.
struct OrderedMap<T> {
    keys: Vec<String>,
    values: HashMap<String, T>,
}
impl<T: Clone> OrderedMap<T> {
    fn new() -> Self {
        Self {
            keys: Vec::new(),
            values: HashMap::new(),
        }
    }
    fn set(&mut self, key: String, value: T) {
        if !self.values.contains_key(&key) {
            self.keys.push(key.clone());
        }
        self.values.insert(key, value);
    }
    fn has(&self, key: &str) -> bool {
        self.values.contains_key(key)
    }
    fn entries(&self) -> Vec<(String, T)> {
        self.keys
            .iter()
            .filter_map(|key| self.values.get(key).map(|v| (key.clone(), v.clone())))
            .collect()
    }
}

struct Series {
    value: Value,
    count: usize,
    first: Option<String>,
    last: Option<String>,
}

fn antigravity_series_order(window: &Spread) -> u8 {
    match window.get("key").and_then(Value::as_str) {
        Some("cli-gemini-weekly") => 0,
        Some("gemini-weekly") => 1,
        _ => 2,
    }
}

fn point_sampled_at(record: &Record, window: Option<&Spread>) -> Option<Value> {
    let cached = window.and_then(|w| w.get("status")).and_then(Value::as_str) == Some("cached");
    if cached {
        Some(match window.and_then(|w| w.get("sampledAt")) {
            None | Some(Value::Null) => json!(""),
            Some(value) => value.clone(),
        })
    } else {
        Some(json!(record.sampled_at))
    }
}

fn account_series(
    ctx: &Context,
    account: &Account,
    identity_records: &[&Record],
    range: &Range,
    hidden: bool,
) -> Admit<Series> {
    let mut selected: Vec<(&Record, HashMap<String, &Spread>)> = Vec::new();
    for &record in identity_records {
        let Some(sampled) = parse_time(ctx, Some(&json!(record.sampled_at)))? else {
            continue;
        };
        if sampled >= range.from && sampled <= range.to {
            let mut win_ids = HashMap::with_capacity(record.windows.len());
            for window in &record.windows {
                // Matching uses the first duplicate, while window metadata below uses the last.
                win_ids.entry(window_identity(window)?).or_insert(window);
            }
            selected.push((record, win_ids));
        }
    }
    let mut windows: OrderedMap<&Spread> = OrderedMap::new();
    for (record, _) in &selected {
        for window in &record.windows {
            windows.set(window_identity(window)?, window);
        }
    }
    for window in &account.windows {
        windows.set(window_identity(window)?, window);
    }
    let mut current: OrderedMap<&Spread> = OrderedMap::new();
    for window in &account.windows {
        current.set(window_identity(window)?, window);
    }
    let mut preferred = OrderedMap::new();
    for (key, window) in current.entries() {
        preferred.set(key, window);
    }
    for (key, window) in windows.entries().into_iter().rev() {
        if !preferred.has(&key) {
            preferred.set(key, window);
        }
    }
    let bucket_ms = range.bucket_minutes * 60_000.0;
    let mut out_windows = Vec::new();
    let mut entries = preferred.entries();
    if account.value.get("provider").and_then(Value::as_str) == Some("antigravity") {
        entries.sort_by_key(|(_, window)| antigravity_series_order(window));
    }
    for (identity_key, window) in entries.into_iter().take(MAX_WINDOWS) {
        let mut bucket_keys: Vec<i64> = Vec::new();
        let mut buckets: HashMap<i64, (f64, &Record, Option<&Spread>)> = HashMap::new();
        for (record, win_ids) in &selected {
            let matching = win_ids.get(&identity_key).copied();
            let sampled_val = point_sampled_at(record, matching);
            let Some(at) = parse_time(ctx, sampled_val.as_ref())? else {
                continue;
            };
            if at < range.from || at > range.to {
                continue;
            }
            #[allow(clippy::cast_possible_truncation)]
            let bucket = (at / bucket_ms).floor() as i64;
            if !buckets.contains_key(&bucket) {
                bucket_keys.push(bucket);
            }
            buckets.insert(bucket, (at, *record, matching));
        }
        let mut points: Vec<(f64, &Record, Option<&Spread>)> = bucket_keys
            .into_iter()
            .filter_map(|k| buckets.remove(&k))
            .collect();
        points.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(Ordering::Equal));
        let skip = points.len().saturating_sub(MAX_POINTS_PER_WINDOW);
        let mut out = (*window).clone();
        if !current.has(&identity_key) {
            for key in AMOUNTS {
                out.set(key, Some(Value::Null));
            }
            out.set("unlimited", None);
            out.set("enabled", None);
        }
        out.set(
            "points",
            Some(Value::Array(
                points
                    .into_iter()
                    .skip(skip)
                    .map(|(_, record, matching)| point(record, matching).into_value())
                    .collect(),
            )),
        );
        out_windows.push(out.into_value());
    }
    let first = selected.first().map(|(r, _)| r.sampled_at.clone());
    let last = selected.last().map(|(r, _)| r.sampled_at.clone());
    let mut out = account.value.clone();
    out.set("hidden", Some(json!(hidden)));
    out.set("firstSampleAt", Some(json!(first)));
    out.set("lastSampleAt", Some(json!(last)));
    out.set("sampleCount", Some(json!(selected.len())));
    out.set("windows", Some(Value::Array(out_windows)));
    Ok(Series {
        value: out.into_value(),
        count: selected.len(),
        first,
        last,
    })
}

fn available(account: &Spread) -> bool {
    matches!(
        account.get("status").and_then(Value::as_str),
        Some("ok" | "cached")
    )
}

/// The answer without `activity`, or a refusal (TS then composes it).
pub fn compose(envelope: Envelope) -> Admit<Value> {
    let ctx = Context::new(envelope.presentation);
    let input = req(envelope.data.as_object())?;
    let answer = compose_data(&ctx, input)?;
    // Every Date.parse/toISOString/localeCompare answer came from a supplied fact.
    if ctx.valid() { Ok(answer) } else { Err(Refuse) }
}

pub(crate) fn compose_data(ctx: &Context, input: &Object) -> Admit<Value> {
    compose_with_records(ctx, input, None)
}

// Native observations have already been consumed and decoded once. Compatibility envelopes
// still use the original decoder, including its refusal behavior and entry-list semantics.
pub(crate) fn compose_with_records(
    ctx: &Context,
    input: &Object,
    native: Option<(Option<Value>, Vec<Record>)>,
) -> Admit<Value> {
    let query = req(input.get("query").and_then(Value::as_object))?;
    let range_preset = text(query, "range")?;
    let now = num(input, "now")?;
    let retained_from = num(input, "retainedFrom")?;
    let bounds = match input.get("bounds") {
        None | Some(Value::Null) => None,
        Some(Value::Object(bounds)) => Some(num(bounds, "oldest")?),
        Some(_) => return Err(Refuse),
    };
    let oldest_quota = nullable_num(input, "oldestQuota")?.unwrap_or(f64::INFINITY);
    let coverage = nullable_num(input, "coverageOldestHourAt")?.unwrap_or(f64::INFINITY);
    let provisional = Range::decode(input.get("provisional"))?;
    let expected = req(input.get("expected").and_then(Value::as_object))?;

    // analyticsAvailableRange
    let oldest = js_min(oldest_quota, coverage);
    let available_from = if oldest.is_finite() {
        js_min(now, js_max(retained_from, oldest))
    } else {
        js_max(retained_from, req(nullable_num(input, "todayMidnight")?)?)
    };
    let range = if range_preset == "all" {
        if query.contains_key("from") || query.contains_key("to") {
            return Err(Refuse);
        }
        let tz = match query.get("tz") {
            None => "UTC".to_owned(),
            Some(Value::String(tz)) => tz.clone(),
            Some(_) => return Err(Refuse),
        };
        let retained = match bounds {
            Some(oldest) => js_min(now, oldest),
            None => now - RETAINED_MS,
        };
        let from = js_min(now, js_max(retained, available_from));
        #[allow(clippy::cast_precision_loss)]
        let minutes = bucket_minutes(now - from) as f64;
        Range {
            preset: "all".into(),
            from,
            to: now,
            tz,
            bucket_minutes: minutes,
        }
    } else {
        provisional
    };
    // The TS computation read the quota history for its own range; any disagreement refuses.
    if num(expected, "availableFrom")? != available_from
        || Range::decode(expected.get("range"))? != range
    {
        return Err(Refuse);
    }

    let tz = text(input, "tz")?;
    let dashboard = req(input.get("dashboard").and_then(Value::as_object))?;
    let mut records = if let Some(history) = native {
        Some(history)
    } else {
        match input.get("history") {
            None | Some(Value::Null) => None,
            Some(Value::Object(history)) => Some((
                history.get("collectedSince").cloned(),
                req(history.get("records").and_then(Value::as_array))?
                    .iter()
                    .map(decode_record)
                    .collect::<Admit<Vec<_>>>()?,
            )),
            Some(_) => return Err(Refuse),
        }
    };
    let inventory = req(dashboard.get("accounts"))?;
    let inventory_available = !inventory.is_null();
    // Without the live inventory, the stored source platform can select desktop Claude history.
    // Omit the other desktop's samples even when both desktops wrote the same identity.
    if !inventory_available && let Some((_, list)) = records.as_mut() {
        let platform = text(query, "platform")?;
        list.retain(|record| {
            record.value["provider"] != "claude" || record.value["platform"] == platform
        });
    }
    let record_list = records
        .as_ref()
        .map_or(&[][..], |(_, list)| list.as_slice());
    let table = req(input.get("providerTable").and_then(Value::as_array))?;
    let registry = Registry::new(ctx, dashboard, table)?;
    let all_accounts = if inventory_available {
        req(inventory.as_array())?
            .iter()
            .map(decode_account)
            .collect::<Admit<Vec<_>>>()?
    } else {
        historical_inventory(record_list, &registry)
    };
    let provider_filter = text(query, "provider")?;
    let account_filter = text(query, "account")?;
    let field = |account: &Account, key: &str| -> Option<String> {
        account
            .value
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_owned)
    };

    let accounts: Vec<&Account> = all_accounts
        .iter()
        .filter(|account| {
            (provider_filter == "all"
                || field(account, "provider").as_deref() == Some(provider_filter))
                && (account_filter == "all"
                    || field(account, "id").as_deref() == Some(account_filter))
        })
        .collect();
    let mut records_by_identity: HashMap<&str, Vec<&Record>> = HashMap::new();
    for record in record_list {
        records_by_identity
            .entry(record.identity.as_str())
            .or_default()
            .push(record);
    }
    let mut series = Vec::new();
    let mut sample_count = 0usize;
    let mut stamps = Vec::new();
    for account in &accounts {
        let hidden = registry.hidden(&account.value)?;
        let identity = account_identity(account)?;
        let matching_records = records_by_identity
            .get(identity.as_ref())
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let one = account_series(ctx, account, matching_records, &range, hidden)?;
        sample_count += one.count;
        stamps.extend(one.first);
        stamps.extend(one.last);
        series.push(one.value);
    }
    // Default sort: UTF-16 order, which is byte order for the ASCII ISO stamps admitted here.
    stamps.sort();

    // analyticsProviderRows
    let mut latest: HashMap<String, (String, f64)> = HashMap::new();
    for record in record_list {
        let Some(sampled) = parse_time(ctx, Some(&json!(record.sampled_at)))? else {
            continue;
        };
        if sampled < range.from || sampled > range.to {
            continue;
        }
        let newer = latest
            .get(&record.identity)
            .is_none_or(|(_, previous)| *previous < sampled);
        if newer {
            latest.insert(
                record.identity.clone(),
                (record.sampled_at.clone(), sampled),
            );
        }
    }
    let activity: Vec<String> = req(input.get("providersWithActivity").and_then(Value::as_array))?
        .iter()
        .map(|value| req(value.as_str()).map(str::to_owned))
        .collect::<Admit<_>>()?;
    let mut providers = Vec::new();
    for (id, label, order) in &registry.table {
        let all: Vec<&Account> = all_accounts
            .iter()
            .filter(|account| field(account, "provider").as_deref() == Some(id.as_str()))
            .collect();
        let has_activity = activity.iter().any(|provider| provider == id);
        if all.is_empty() && !has_activity {
            continue;
        }
        let matching: Vec<&Account> = all
            .into_iter()
            .filter(|account| {
                account_filter == "all" || field(account, "id").as_deref() == Some(account_filter)
            })
            .collect();
        let mut sampled = Vec::new();
        for account in &matching {
            if let Some(found) = latest.get(account_identity(account)?.as_ref()) {
                sampled.push(found.clone());
            }
        }
        sampled.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(Ordering::Equal));
        providers.push(json!({
            "provider": id,
            "label": label,
            "order": order,
            "visible": registry.visible(id),
            "accountCount": matching.len(),
            "availableAccounts": matching.iter().filter(|a| available(&a.value)).count(),
            "latestSampleAt": sampled.last().map(|(stamp, _)| stamp),
            "hasQuotaHistory": !sampled.is_empty(),
            "hasActivity": has_activity,
        }));
    }

    let active = |provider: &str| -> Value {
        all_accounts
            .iter()
            .find(|account| {
                field(account, "provider").as_deref() == Some(provider)
                    && truthy(account.value.get("isActive"))
            })
            .and_then(|account| account.value.get("id").cloned())
            .unwrap_or(Value::Null)
    };
    let mut active_ids = Object::new();
    for (id, _, _) in &registry.table {
        if id == "codex" || id == "antigravity" {
            active_ids.insert(id.clone(), active(id));
        }
    }

    let stored = req(input.get("stored").and_then(Value::as_bool))?;
    let available_history = req(input.get("available").and_then(Value::as_bool))?;
    let resolution = match input.get("resolution") {
        None | Some(Value::Null) => json!("hour"),
        Some(value @ Value::String(_)) => value.clone(),
        Some(_) => return Err(Refuse),
    };
    let mut range_out = json!({
        "preset": range.preset,
        "from": iso(ctx, range.from)?,
        "to": iso(ctx, range.to)?,
        "bucketMinutes": time(range.bucket_minutes)?,
        "tz": tz,
        "dayBucketTz": tz,
        "availableFrom": iso(ctx, available_from)?,
        "resolution": resolution,
    });
    if range_preset == "custom" {
        let day = |key: &str| {
            query
                .get(key)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        };
        if let (Some(first), Some(last), Some(out)) =
            (day("from"), day("to"), range_out.as_object_mut())
        {
            out.insert("days".into(), json!({ "from": first, "to": last }));
        }
    }
    let collected_since = if stored && oldest_quota.is_finite() {
        iso(ctx, oldest_quota)?
    } else {
        match records.as_ref().and_then(|(since, _)| since.clone()) {
            None | Some(Value::Null) => Value::Null,
            Some(value) => value,
        }
    };
    let message = if !inventory_available {
        "Current account inventory is unavailable. Stored quota readings are shown where the account can be identified."
    } else if !available_history {
        "Quota history could not be saved or read. Current account usage remains available."
    } else if sample_count == 0 {
        "No measured quota history is available for this selection yet."
    } else if stored {
        "Every changed quota reading is kept for 90 days, and hourly and daily summaries are kept after that. Missing readings remain gaps; percentages and balances are not added or averaged."
    } else {
        "Quota observations are retained for up to 30 days, with older readings downsampled hourly. Missing readings remain gaps; percentages and balances are not added or averaged."
    };
    Ok(json!({
        "schemaVersion": 1,
        "updatedAt": iso(ctx, now)?,
        "range": range_out,
        "filters": {
            "platform": req(query.get("platform"))?,
            "provider": provider_filter,
            "account": account_filter,
        },
        "history": {
            "status": if available_history && inventory_available { "ok" } else { "unavailable" },
            "retentionDays": if stored { STORE_RETENTION_DAYS } else { 30 },
            "collectedSince": collected_since,
            "oldestSampleAt": stamps.first(),
            "newestSampleAt": stamps.last(),
            "sampleCount": sample_count,
            "message": message,
        },
        "summary": {
            "accountCount": accounts.len(),
            "availableAccounts": accounts.iter().filter(|a| available(&a.value)).count(),
            "activeCodexAccountId": active("codex"),
            "activeAccountIds": active_ids,
            "sampleCount": sample_count,
        },
        "providers": providers,
        "accounts": series,
    }))
}

#[cfg(test)]
mod typed_tests {
    use super::*;
    #[test]
    fn native_decoder_preserves_compatibility_admission_and_values() {
        let base = json!({"source":"fixture", "identity":"fixture", "sampledAt":"2026-11-19T00:00:00Z", "windows":[]});
        // The answer the JS front door gives for each `windows` shape, pinned per case: two decoders
        // that agree on refusing a legal row (or on admitting a broken one) fail here, where
        // comparing only `is_ok` between them stayed green.
        for (windows, admitted) in [
            (json!([]), true),
            (json!([{}]), true),
            (json!([[["key", "weekly"], ["sampledAt"]]]), true),
            (
                json!([{"status":"cached", "sampledAt":null, "key":"weekly", "used":null}]),
                true,
            ),
            (json!([{"__proto__":{}}]), false),
            (json!([[["key", "a"], ["key", "b"]]]), false),
            (json!([null]), false),
            (json!([42]), false),
            (json!(null), false),
        ] {
            let mut row = base.clone();
            row["windows"] = windows;
            let old = decode_record(&row);
            let new = native_records(json!([row]));
            assert_eq!(old.is_ok(), admitted, "decode_record admission");
            assert_eq!(new.is_ok(), admitted, "native_records admission");
            if let (Ok(old), Ok(mut new)) = (old, new) {
                let new = new.pop().expect("quota fixture");
                assert_eq!(old.value, new.value);
                assert_eq!(old.windows, new.windows);
                assert_eq!(old.identity, new.identity);
                assert_eq!(old.sampled_at, new.sampled_at);
            }
        }
        for field in ["source", "identity", "sampledAt", "windows"] {
            let mut row = base.clone();
            row.as_object_mut()
                .expect("quota fixture")
                .shift_remove(field);
            assert!(decode_record(&row).is_err());
            assert!(native_records(json!([row])).is_err());
        }
    }

    #[test]
    fn native_window_strings_are_moved_without_copying() {
        let value = json!([{"source":"test", "identity":"codex:test", "sampledAt":"2026-11-19T00:00:00Z",
            "windows":[{"key":"weekly", "label":"A long native window label", "unit":"percent"}]}]);
        let pointer = value[0]["windows"][0]["label"]
            .as_str()
            .expect("quota fixture")
            .as_ptr();
        let records = native_records(value).expect("quota fixture");
        assert_eq!(
            records[0].windows[0]
                .get("label")
                .expect("quota fixture")
                .as_str()
                .expect("quota fixture")
                .as_ptr(),
            pointer
        );
    }
}

// ---------------------------------------------------------------------------------------------
// The typed quota pipeline: the store hands each retained record over as fields, not as a JSON
// tree, and this composer builds a chart point only for the record that wins its bucket. The
// bytes are the JSON composer's (`compose_with_records`), which stays the envelope path's and
// the parity reference.
// ---------------------------------------------------------------------------------------------

/// One stored quota window, in `windowJson`'s fields. Times that the answer prints are the
/// store's own ISO words, so no host formatter can disagree with them.
#[derive(Clone, Debug, PartialEq)]
pub struct HistoryWindow {
    /// The window's stored key (`key`).
    pub key: String,
    /// The window's kind (`kind`), absent when the store had none.
    pub kind: Option<String>,
    /// The window's unit (`unit`), null in the answer when absent.
    pub unit: Option<String>,
    /// A pooled window's pool id (`poolId`), absent when the store had none.
    pub pool_id: Option<String>,
    /// The series label the answer prints (`label`).
    pub label: String,
    /// `usedPercent`.
    pub used_percent: Option<f64>,
    /// `remainingPercent`.
    pub remaining_percent: Option<f64>,
    /// The ISO word of `resetAt`, as the store writes it.
    pub reset_at: Option<String>,
    /// `windowMinutes`.
    pub window_minutes: Option<f64>,
    /// `used`.
    pub used: Option<f64>,
    /// `limit`.
    pub limit: Option<f64>,
    /// `remaining`.
    pub remaining: Option<f64>,
    /// The ISO word of `expiresAt`, as the store writes it.
    pub expires_at: Option<String>,
    /// `unlimited`, present only when the reading had it.
    pub unlimited: Option<bool>,
    /// `enabled`, present only when the reading had it.
    pub enabled: Option<bool>,
    /// The ISO word of a retained (`cached`) window's own sample time.
    pub cached_sampled_at: Option<String>,
    /// That same retained sample time's epoch, for bucketing.
    pub cached_sampled_at_ms: Option<i64>,
    /// `poolIdSource`.
    pub pool_id_source: Option<String>,
    /// `poolLabel`.
    pub pool_label: Option<String>,
    /// `modelIds`.
    pub model_ids: Option<Vec<String>>,
}

impl HistoryWindow {
    fn cached(&self) -> bool {
        self.cached_sampled_at.is_some()
    }

    /// `analyticsWindowIdentity`: `[key, kind ?? null, unit]` plus a truthy pool id.
    fn identity(&self) -> WindowKey<'_> {
        WindowKey {
            key: Some(self.key.as_str()),
            kind: self.kind.as_deref(),
            unit: self.unit.as_deref(),
            pool: self.pool_id.as_deref().filter(|pool| !pool.is_empty()),
        }
    }

    /// The window object the answer writes (`windowJson`), in its field order.
    fn to_spread(&self) -> Spread {
        let mut out = Spread::default();
        out.set("key", Some(json!(self.key)));
        out.set("label", Some(json!(self.label)));
        out.set("usedPercent", Some(json!(self.used_percent)));
        out.set("remainingPercent", Some(json!(self.remaining_percent)));
        out.set("resetAt", Some(json!(self.reset_at)));
        out.set("windowMinutes", Some(json!(self.window_minutes)));
        out.set("used", Some(json!(self.used)));
        out.set("limit", Some(json!(self.limit)));
        out.set("unit", Some(json!(self.unit)));
        if let Some(kind) = &self.kind {
            out.set("kind", Some(json!(kind)));
        }
        out.set("remaining", Some(json!(self.remaining)));
        out.set("expiresAt", Some(json!(self.expires_at)));
        if let Some(unlimited) = self.unlimited {
            out.set("unlimited", Some(json!(unlimited)));
        }
        if let Some(enabled) = self.enabled {
            out.set("enabled", Some(json!(enabled)));
        }
        if self.cached() {
            out.set("status", Some(json!("cached")));
            out.set("sampledAt", Some(json!(self.cached_sampled_at)));
        }
        if let Some(pool) = &self.pool_id {
            out.set("poolId", Some(json!(pool)));
        }
        if let Some(source) = &self.pool_id_source {
            out.set("poolIdSource", Some(json!(source)));
        }
        if let Some(label) = &self.pool_label {
            out.set("poolLabel", Some(json!(label)));
        }
        if let Some(models) = &self.model_ids {
            out.set("modelIds", Some(json!(models)));
        }
        out
    }
}

/// One retained quota observation as the store hands it over: the account and state fields the
/// answer prints, its sample and observation times, and its windows.
#[derive(Clone, Debug, PartialEq)]
pub struct HistoryRecord {
    /// The stored account identity (`identity`).
    pub identity: String,
    /// The account's own id (`accountId`).
    pub account_id: String,
    /// The provider id (`provider`), present on every native record.
    pub provider: String,
    /// `sampledAt`'s epoch, for bucketing.
    pub sampled_at_ms: i64,
    /// `sampledAt`, the store's ISO word.
    pub sampled_at: String,
    /// `observedAt`, the store's ISO word.
    pub observed_at: String,
    /// The account state's platform at this reading.
    pub platform: String,
    /// The account state's source at this reading.
    pub source: String,
    /// The account state's status at this reading.
    pub status: String,
    /// The account state's active flag at this reading.
    pub is_active: bool,
    /// The windows with a reading at this sample, in the store's series order.
    pub windows: Vec<HistoryWindow>,
}

/// `analyticsWindowIdentity`'s parts. Only equality is used, so the parts themselves are the key.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct WindowKey<'a> {
    key: Option<&'a str>,
    kind: Option<&'a str>,
    unit: Option<&'a str>,
    pool: Option<&'a str>,
}

fn live_window_key(window: &Spread) -> Admit<WindowKey<'_>> {
    let part = |key: &str| -> Admit<Option<&str>> {
        match window.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(value)) => Ok(Some(value.as_str())),
            Some(_) => Err(Refuse),
        }
    };
    let pool = match window.get("poolId") {
        None | Some(Value::Null) => None,
        Some(Value::String(pool)) if pool.is_empty() => None,
        Some(Value::String(pool)) => Some(pool.as_str()),
        Some(_) => return Err(Refuse),
    };
    Ok(WindowKey {
        key: part("key")?,
        kind: part("kind")?,
        unit: part("unit")?,
        pool,
    })
}

/// The window an account's series emits and buckets by: the live dashboard's own Spread, or a
/// stored window.
#[derive(Clone, Copy)]
enum WindowRef<'a> {
    Live(&'a Spread),
    History(&'a HistoryWindow),
}

impl WindowRef<'_> {
    fn spread(&self) -> Spread {
        match self {
            WindowRef::Live(window) => (*window).clone(),
            WindowRef::History(window) => window.to_spread(),
        }
    }
    fn series_order(&self) -> u8 {
        match self {
            WindowRef::Live(window) => antigravity_series_order(window),
            WindowRef::History(window) => match window.key.as_str() {
                "cli-gemini-weekly" => 0,
                "gemini-weekly" => 1,
                _ => 2,
            },
        }
    }
}

fn set_window<'a>(
    map: &mut HashMap<WindowKey<'a>, WindowRef<'a>>,
    order: &mut Vec<WindowKey<'a>>,
    key: WindowKey<'a>,
    window: WindowRef<'a>,
) {
    if map.insert(key, window).is_none() {
        order.push(key);
    }
}

/// `point(record, window)` over typed fields.
fn typed_point(record: &HistoryRecord, window: Option<&HistoryWindow>) -> Spread {
    let cached = window.is_some_and(HistoryWindow::cached);
    let mut point = Spread::default();
    point.set(
        "sampledAt",
        Some(match (cached, window) {
            (true, Some(window)) => json!(window.cached_sampled_at),
            _ => json!(record.sampled_at),
        }),
    );
    point.set("observedAt", Some(json!(record.observed_at)));
    for key in AMOUNTS {
        let value = match (window, key) {
            (Some(window), "usedPercent") => json!(window.used_percent),
            (Some(window), "remainingPercent") => json!(window.remaining_percent),
            (Some(window), "used") => json!(window.used),
            (Some(window), "limit") => json!(window.limit),
            (Some(window), "remaining") => json!(window.remaining),
            (Some(window), "resetAt") => json!(window.reset_at),
            (Some(window), "expiresAt") => json!(window.expires_at),
            _ => Value::Null,
        };
        point.set(key, Some(value));
    }
    point.set(
        "source",
        Some(json!(if cached {
            format!("{} (cached window)", record.source)
        } else {
            record.source.clone()
        })),
    );
    point.set("platform", Some(json!(record.platform)));
    point.set(
        "status",
        Some(json!(if cached {
            "cached"
        } else {
            record.status.as_str()
        })),
    );
    point.set("isActive", Some(json!(record.is_active)));
    point
}

/// `accountAnalyticsSeries` over typed records: one pass per window, grouping by identity in a
/// hash key instead of a JSON string, and a point only for the record that wins each bucket.
fn typed_account_series(
    account: &Account,
    identity_records: &[&HistoryRecord],
    range: &Range,
    hidden: bool,
) -> Admit<Series> {
    let mut selected: Vec<(&HistoryRecord, HashMap<WindowKey<'_>, &HistoryWindow>)> = Vec::new();
    for &record in identity_records {
        #[allow(clippy::cast_precision_loss)]
        let sampled = record.sampled_at_ms as f64;
        if sampled >= range.from && sampled <= range.to {
            let mut win_ids = HashMap::with_capacity(record.windows.len());
            for window in &record.windows {
                // Matching uses the first duplicate, while window metadata below uses the last.
                win_ids.entry(window.identity()).or_insert(window);
            }
            selected.push((record, win_ids));
        }
    }
    let mut windows: HashMap<WindowKey<'_>, WindowRef<'_>> = HashMap::new();
    let mut window_order: Vec<WindowKey<'_>> = Vec::new();
    for (record, _) in &selected {
        for window in &record.windows {
            set_window(
                &mut windows,
                &mut window_order,
                window.identity(),
                WindowRef::History(window),
            );
        }
    }
    let mut current: HashMap<WindowKey<'_>, WindowRef<'_>> = HashMap::new();
    let mut current_order: Vec<WindowKey<'_>> = Vec::new();
    for window in &account.windows {
        let key = live_window_key(window)?;
        set_window(
            &mut current,
            &mut current_order,
            key,
            WindowRef::Live(window),
        );
    }
    // `preferred` is the current windows in their order, then the stored identities the current
    // set does not name, newest first (`windows.entries()` reversed).
    let mut entries: Vec<(WindowKey<'_>, WindowRef<'_>)> = Vec::new();
    let mut seen: std::collections::HashSet<WindowKey<'_>> = std::collections::HashSet::new();
    for key in &current_order {
        if seen.insert(*key) {
            entries.push((*key, current[key]));
        }
    }
    for key in window_order.iter().rev() {
        if !current.contains_key(key) && seen.insert(*key) {
            entries.push((*key, windows[key]));
        }
    }
    if account.value.get("provider").and_then(Value::as_str) == Some("antigravity") {
        entries.sort_by_key(|(_, window)| window.series_order());
    }
    let bucket_ms = range.bucket_minutes * 60_000.0;
    let mut out_windows = Vec::new();
    for (identity_key, window) in entries.into_iter().take(MAX_WINDOWS) {
        let mut bucket_keys: Vec<i64> = Vec::new();
        let mut buckets: HashMap<i64, (f64, &HistoryRecord, Option<&HistoryWindow>)> =
            HashMap::new();
        for (record, win_ids) in &selected {
            let matching = win_ids.get(&identity_key).copied();
            let at = match matching {
                Some(window) if window.cached() => match window.cached_sampled_at_ms {
                    #[allow(clippy::cast_precision_loss)]
                    Some(ms) => ms as f64,
                    // `windowJson` writes the status and the word together; a status without one
                    // would hand `Date.parse` a null, which it refuses.
                    None => return Err(Refuse),
                },
                _ => {
                    #[allow(clippy::cast_precision_loss)]
                    {
                        record.sampled_at_ms as f64
                    }
                }
            };
            if at < range.from || at > range.to {
                continue;
            }
            #[allow(clippy::cast_possible_truncation)]
            let bucket = (at / bucket_ms).floor() as i64;
            if !buckets.contains_key(&bucket) {
                bucket_keys.push(bucket);
            }
            buckets.insert(bucket, (at, *record, matching));
        }
        let mut points: Vec<(f64, &HistoryRecord, Option<&HistoryWindow>)> = bucket_keys
            .into_iter()
            .filter_map(|k| buckets.remove(&k))
            .collect();
        points.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(Ordering::Equal));
        let skip = points.len().saturating_sub(MAX_POINTS_PER_WINDOW);
        let mut out = window.spread();
        if !current.contains_key(&identity_key) {
            for key in AMOUNTS {
                out.set(key, Some(Value::Null));
            }
            out.set("unlimited", None);
            out.set("enabled", None);
        }
        out.set(
            "points",
            Some(Value::Array(
                points
                    .into_iter()
                    .skip(skip)
                    .map(|(_, record, matching)| typed_point(record, matching).into_value())
                    .collect(),
            )),
        );
        out_windows.push(out.into_value());
    }
    let first = selected.first().map(|(r, _)| r.sampled_at.clone());
    let last = selected.last().map(|(r, _)| r.sampled_at.clone());
    let mut out = account.value.clone();
    out.set("hidden", Some(json!(hidden)));
    out.set("firstSampleAt", Some(json!(first)));
    out.set("lastSampleAt", Some(json!(last)));
    out.set("sampleCount", Some(json!(selected.len())));
    out.set("windows", Some(Value::Array(out_windows)));
    Ok(Series {
        value: out.into_value(),
        count: selected.len(),
        first,
        last,
    })
}

/// The account inventory for a store read whose live inventory is unavailable, from typed records.
fn typed_inventory(records: &[HistoryRecord], registry: &Registry) -> Vec<Account> {
    let mut seen = std::collections::HashSet::new();
    let mut accounts = Vec::new();
    for record in records.iter().rev() {
        let provider = record.provider.as_str();
        let id = record.account_id.as_str();
        let Some((_, label, _)) = registry
            .table
            .iter()
            .find(|(known, _, _)| known == provider)
        else {
            continue;
        };
        if !seen.insert(&record.identity) {
            continue;
        }
        let mut value = Spread::default();
        for (key, field) in [
            ("id", json!(id)),
            ("provider", json!(provider)),
            ("providerLabel", label.clone()),
            ("label", json!(id)),
            ("status", json!("unavailable")),
            ("platform", json!(record.platform)),
        ] {
            value.set(key, Some(field));
        }
        accounts.push(Account {
            value,
            stored_identity: Some(record.identity.clone()),
            windows: Vec::new(),
        });
    }
    accounts.reverse();
    accounts
}

/// The answer without `activity` from typed records: the JSON composer's own bytes, with the
/// store's window objects built only where the answer writes them.
pub(crate) fn compose_with_history(
    ctx: &Context,
    input: &Object,
    collected_since: Option<Value>,
    mut records: Vec<HistoryRecord>,
) -> Admit<Value> {
    let query = req(input.get("query").and_then(Value::as_object))?;
    let range_preset = text(query, "range")?;
    let now = num(input, "now")?;
    let retained_from = num(input, "retainedFrom")?;
    let bounds = match input.get("bounds") {
        None | Some(Value::Null) => None,
        Some(Value::Object(bounds)) => Some(num(bounds, "oldest")?),
        Some(_) => return Err(Refuse),
    };
    let oldest_quota = nullable_num(input, "oldestQuota")?.unwrap_or(f64::INFINITY);
    let coverage = nullable_num(input, "coverageOldestHourAt")?.unwrap_or(f64::INFINITY);
    let provisional = Range::decode(input.get("provisional"))?;
    let expected = req(input.get("expected").and_then(Value::as_object))?;

    // analyticsAvailableRange
    let oldest = js_min(oldest_quota, coverage);
    let available_from = if oldest.is_finite() {
        js_min(now, js_max(retained_from, oldest))
    } else {
        js_max(retained_from, req(nullable_num(input, "todayMidnight")?)?)
    };
    let range = if range_preset == "all" {
        if query.contains_key("from") || query.contains_key("to") {
            return Err(Refuse);
        }
        let tz = match query.get("tz") {
            None => "UTC".to_owned(),
            Some(Value::String(tz)) => tz.clone(),
            Some(_) => return Err(Refuse),
        };
        let retained = match bounds {
            Some(oldest) => js_min(now, oldest),
            None => now - RETAINED_MS,
        };
        let from = js_min(now, js_max(retained, available_from));
        #[allow(clippy::cast_precision_loss)]
        let minutes = bucket_minutes(now - from) as f64;
        Range {
            preset: "all".into(),
            from,
            to: now,
            tz,
            bucket_minutes: minutes,
        }
    } else {
        provisional
    };
    // The TS computation read the quota history for its own range; any disagreement refuses.
    if num(expected, "availableFrom")? != available_from
        || Range::decode(expected.get("range"))? != range
    {
        return Err(Refuse);
    }

    let tz = text(input, "tz")?;
    let dashboard = req(input.get("dashboard").and_then(Value::as_object))?;
    let inventory = req(dashboard.get("accounts"))?;
    let inventory_available = !inventory.is_null();
    // Without the live inventory, the stored source platform can select desktop Claude history.
    // Omit the other desktop's samples even when both desktops wrote the same identity.
    if !inventory_available {
        let platform = text(query, "platform")?;
        records.retain(|record| record.provider != "claude" || record.platform == platform);
    }
    let table = req(input.get("providerTable").and_then(Value::as_array))?;
    let registry = Registry::new(ctx, dashboard, table)?;
    let all_accounts = if inventory_available {
        req(inventory.as_array())?
            .iter()
            .map(decode_account)
            .collect::<Admit<Vec<_>>>()?
    } else {
        typed_inventory(&records, &registry)
    };
    let provider_filter = text(query, "provider")?;
    let account_filter = text(query, "account")?;
    let field = |account: &Account, key: &str| -> Option<String> {
        account
            .value
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_owned)
    };

    let accounts: Vec<&Account> = all_accounts
        .iter()
        .filter(|account| {
            (provider_filter == "all"
                || field(account, "provider").as_deref() == Some(provider_filter))
                && (account_filter == "all"
                    || field(account, "id").as_deref() == Some(account_filter))
        })
        .collect();
    let mut records_by_identity: HashMap<&str, Vec<&HistoryRecord>> = HashMap::new();
    for record in &records {
        records_by_identity
            .entry(record.identity.as_str())
            .or_default()
            .push(record);
    }
    let mut series = Vec::new();
    let mut sample_count = 0usize;
    let mut stamps = Vec::new();
    for account in &accounts {
        let hidden = registry.hidden(&account.value)?;
        let identity = account_identity(account)?;
        let matching_records = records_by_identity
            .get(identity.as_ref())
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let one = typed_account_series(account, matching_records, &range, hidden)?;
        sample_count += one.count;
        stamps.extend(one.first);
        stamps.extend(one.last);
        series.push(one.value);
    }
    // Default sort: UTF-16 order, which is byte order for the ASCII ISO stamps admitted here.
    stamps.sort();

    // analyticsProviderRows
    let mut latest: HashMap<String, (String, f64)> = HashMap::new();
    for record in &records {
        #[allow(clippy::cast_precision_loss)]
        let sampled = record.sampled_at_ms as f64;
        if sampled < range.from || sampled > range.to {
            continue;
        }
        let newer = latest
            .get(&record.identity)
            .is_none_or(|(_, previous)| *previous < sampled);
        if newer {
            latest.insert(
                record.identity.clone(),
                (record.sampled_at.clone(), sampled),
            );
        }
    }
    let activity: Vec<String> = req(input.get("providersWithActivity").and_then(Value::as_array))?
        .iter()
        .map(|value| req(value.as_str()).map(str::to_owned))
        .collect::<Admit<_>>()?;
    let mut providers = Vec::new();
    for (id, label, order) in &registry.table {
        let all: Vec<&Account> = all_accounts
            .iter()
            .filter(|account| field(account, "provider").as_deref() == Some(id.as_str()))
            .collect();
        let has_activity = activity.iter().any(|provider| provider == id);
        if all.is_empty() && !has_activity {
            continue;
        }
        let matching: Vec<&Account> = all
            .into_iter()
            .filter(|account| {
                account_filter == "all" || field(account, "id").as_deref() == Some(account_filter)
            })
            .collect();
        let mut sampled = Vec::new();
        for account in &matching {
            if let Some(found) = latest.get(account_identity(account)?.as_ref()) {
                sampled.push(found.clone());
            }
        }
        sampled.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(Ordering::Equal));
        providers.push(json!({
            "provider": id,
            "label": label,
            "order": order,
            "visible": registry.visible(id),
            "accountCount": matching.len(),
            "availableAccounts": matching.iter().filter(|a| available(&a.value)).count(),
            "latestSampleAt": sampled.last().map(|(stamp, _)| stamp),
            "hasQuotaHistory": !sampled.is_empty(),
            "hasActivity": has_activity,
        }));
    }

    let active = |provider: &str| -> Value {
        all_accounts
            .iter()
            .find(|account| {
                field(account, "provider").as_deref() == Some(provider)
                    && truthy(account.value.get("isActive"))
            })
            .and_then(|account| account.value.get("id").cloned())
            .unwrap_or(Value::Null)
    };
    let mut active_ids = Object::new();
    for (id, _, _) in &registry.table {
        if id == "codex" || id == "antigravity" {
            active_ids.insert(id.clone(), active(id));
        }
    }

    let stored = req(input.get("stored").and_then(Value::as_bool))?;
    let available_history = req(input.get("available").and_then(Value::as_bool))?;
    let resolution = match input.get("resolution") {
        None | Some(Value::Null) => json!("hour"),
        Some(value @ Value::String(_)) => value.clone(),
        Some(_) => return Err(Refuse),
    };
    let mut range_out = json!({
        "preset": range.preset,
        "from": iso(ctx, range.from)?,
        "to": iso(ctx, range.to)?,
        "bucketMinutes": time(range.bucket_minutes)?,
        "tz": tz,
        "dayBucketTz": tz,
        "availableFrom": iso(ctx, available_from)?,
        "resolution": resolution,
    });
    if range_preset == "custom" {
        let day = |key: &str| {
            query
                .get(key)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        };
        if let (Some(first), Some(last), Some(out)) =
            (day("from"), day("to"), range_out.as_object_mut())
        {
            out.insert("days".into(), json!({ "from": first, "to": last }));
        }
    }
    let collected_since = if stored && oldest_quota.is_finite() {
        iso(ctx, oldest_quota)?
    } else {
        match collected_since {
            None | Some(Value::Null) => Value::Null,
            Some(value) => value,
        }
    };
    let message = if !inventory_available {
        "Current account inventory is unavailable. Stored quota readings are shown where the account can be identified."
    } else if !available_history {
        "Quota history could not be saved or read. Current account usage remains available."
    } else if sample_count == 0 {
        "No measured quota history is available for this selection yet."
    } else if stored {
        "Every changed quota reading is kept for 90 days, and hourly and daily summaries are kept after that. Missing readings remain gaps; percentages and balances are not added or averaged."
    } else {
        "Quota observations are retained for up to 30 days, with older readings downsampled hourly. Missing readings remain gaps; percentages and balances are not added or averaged."
    };
    Ok(json!({
        "schemaVersion": 1,
        "updatedAt": iso(ctx, now)?,
        "range": range_out,
        "filters": {
            "platform": req(query.get("platform"))?,
            "provider": provider_filter,
            "account": account_filter,
        },
        "history": {
            "status": if available_history && inventory_available { "ok" } else { "unavailable" },
            "retentionDays": if stored { STORE_RETENTION_DAYS } else { 30 },
            "collectedSince": collected_since,
            "oldestSampleAt": stamps.first(),
            "newestSampleAt": stamps.last(),
            "sampleCount": sample_count,
            "message": message,
        },
        "summary": {
            "accountCount": accounts.len(),
            "availableAccounts": accounts.iter().filter(|a| available(&a.value)).count(),
            "activeCodexAccountId": active("codex"),
            "activeAccountIds": active_ids,
            "sampleCount": sample_count,
        },
        "providers": providers,
        "accounts": series,
    }))
}
