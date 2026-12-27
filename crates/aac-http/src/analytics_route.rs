use aac_store::engine::Engine;
use aac_views::decline::Decline;
use serde_json::{Map, Value, json};
use std::path::Path;
use std::sync::Arc;

const DEFAULT_ZONE: &str = "America/New_York";
const DAY_MS: f64 = 86_400_000.0;
const RETAINED_MS: f64 = 31.0 * DAY_MS;

pub(crate) type Answer = Result<Value, Decline>;

pub(crate) const INVALID_RANGE: &str = "Select whole days from the oldest stored day through today, with the start date on or before the end date.";

pub(crate) fn encode(result: Answer, query: Option<&str>) -> Result<(u16, Vec<u8>), Decline> {
    let (status, value) = match result {
        Ok(mut value) => {
            let body = value.as_object_mut().ok_or(Decline::Shape)?;
            let as_of = body.get("updatedAt").cloned().ok_or(Decline::Shape)?;
            let activity = body.get("activity").ok_or(Decline::Shape)?;
            let refreshing = activity["refreshing"] == true || activity["status"] == "loading";
            body.insert("asOf".to_owned(), as_of);
            let stale = body["history"]["status"] == "unavailable";
            body.insert("stale".to_owned(), json!(stale));
            body.insert("refreshing".to_owned(), json!(refreshing));
            (200, value)
        }
        Err(Decline::Unsupported)
            if url::form_urlencoded::parse(query.unwrap_or("").as_bytes())
                .any(|(key, value)| key == "range" && value == "custom") =>
        {
            (
                400,
                json!({"error": INVALID_RANGE, "code": "invalid_range"}),
            )
        }
        Err(reason) => return Err(reason),
    };
    let mut writer = aac_views::js_json::Writer::plain(64 * 1024);
    writer.value(&value);
    Ok((status, writer.into_bytes()))
}

pub(crate) fn snapshot(cache: &crate::account_usage::AccountUsageCache, now: i64) -> Option<Value> {
    let timestamp = aac_num::ecma::to_iso_string(now)?;
    let dashboards = cache.labeled_dashboards(&timestamp, now);
    (!dashboards.is_empty()).then(|| json!({ "dashboards": dashboards }))
}

pub(crate) fn capture_cwd(root: &Path) -> bool {
    crate::registered::file(root, "analytics-capture")
        .and_then(|(file, policy)| {
            let policy = policy.ancestors(aac_files::read::Ancestors::NoLinkBelow(root));
            if let aac_files::read::Read::Bytes(bytes, _) = aac_files::read::read(&file, &policy) {
                serde_json::from_slice::<Value>(&bytes).ok()
            } else {
                None
            }
        })
        .and_then(|value| value.get("cwd").and_then(Value::as_bool))
        .unwrap_or(true)
}

fn query_object(raw: Option<&str>) -> Result<Map<String, Value>, Decline> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    for (key, value) in url::form_urlencoded::parse(raw.unwrap_or("").as_bytes()) {
        let key = key.into_owned();
        if pairs.iter().any(|(seen, _)| *seen == key) {
            return Err(Decline::Shape);
        }
        pairs.push((key, value.into_owned()));
    }
    let get = |key: &str| {
        pairs
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.clone())
    };
    let mut query = Map::new();
    query.insert(
        "platform".into(),
        json!(get("platform").unwrap_or("mac".into())),
    );
    query.insert("range".into(), json!(get("range").unwrap_or("7d".into())));
    query.insert(
        "provider".into(),
        json!(get("provider").unwrap_or("all".into())),
    );
    query.insert(
        "account".into(),
        json!(get("account").unwrap_or("all".into())),
    );
    if let Some(refresh) = get("refresh") {
        query.insert("refresh".into(), json!(refresh == "true"));
    }
    for key in ["tz", "from", "to"] {
        if let Some(value) = get(key) {
            query.insert(key.into(), json!(value));
        }
    }
    Ok(query)
}

fn saved_zone(root: &Path) -> String {
    let file = aac_files::registry::row("dashboard-preferences")
        .ok()
        .filter(|row| row.root == aac_files::registry::Root::Ccs)
        .and_then(|row| Some(root.join(row.file(None).ok()?)));
    file.and_then(|file| {
        let policy = aac_files::read::ReadPolicy::capped(64 * 1024)
            .ancestors(aac_files::read::Ancestors::NoLinkBelow(root));
        let aac_files::read::Read::Bytes(bytes, _) = aac_files::read::read(&file, &policy) else {
            return None;
        };
        serde_json::from_slice::<Value>(&bytes).ok()
    })
    .and_then(|value| {
        value
            .get("timeZone")
            .and_then(Value::as_str)
            .map(str::to_owned)
    })
    .unwrap_or_else(|| DEFAULT_ZONE.to_owned())
}

fn dashboard_entries(dashboard: &Value) -> Result<Map<String, Value>, Decline> {
    let mut out = Map::new();
    let accounts = dashboard
        .get("accounts")
        .and_then(Value::as_array)
        .ok_or(Decline::Shape)?;
    let mut rows = Vec::with_capacity(accounts.len());
    for account in accounts {
        let account = account.as_object().ok_or(Decline::Shape)?;
        let provider = account.get("provider").and_then(Value::as_str);
        let id = account.get("id").and_then(Value::as_str);
        let email_ok = match account.get("email") {
            None | Some(Value::Null) => true,
            Some(Value::String(_)) => true,
            Some(_) => false,
        };
        if provider.is_none() || id.is_none() || !email_ok {
            return Err(Decline::Shape);
        }
        let Some(windows) = account.get("windows").and_then(Value::as_array) else {
            return Err(Decline::Shape);
        };
        let mut entries: Vec<Value> = Vec::with_capacity(account.len());
        for (key, value) in account {
            if key == "windows" {
                let mut lists = Vec::with_capacity(windows.len());
                for window in windows {
                    if window["key"] == aac_store::usage::API_CREDITS_KEY {
                        continue;
                    }
                    let window = window.as_object().ok_or(Decline::Shape)?;
                    lists.push(Value::Array(
                        window
                            .iter()
                            .map(|(key, value)| json!([key, value]))
                            .collect(),
                    ));
                }
                entries.push(json!(["windows", lists]));
            } else {
                entries.push(json!([key, value]));
            }
        }
        rows.push(Value::Array(entries));
    }
    out.insert("accounts".into(), Value::Array(rows));
    for key in ["providers", "settings"] {
        if let Some(value) = dashboard.get(key) {
            out.insert(key.into(), value.clone());
        }
    }
    Ok(out)
}

fn platform_label(entry: &Value) -> Option<&str> {
    entry.get("platform").and_then(Value::as_str)
}

fn dashboard_of<'a>(snapshot: Option<&'a Value>, platform: &str) -> Option<&'a Value> {
    let list = snapshot?.get("dashboards")?.as_array()?;
    if list.iter().any(|entry| platform_label(entry).is_some()) {
        list.iter()
            .find(|entry| platform_label(entry) == Some(platform))
            .and_then(|entry| entry.get("dashboard"))
    } else {
        match (list.len(), platform) {
            (2, "mac") => list.first(),
            (2, _) => list.get(1),
            _ => None,
        }
    }
    .filter(|dashboard| !dashboard.is_null())
}

pub(crate) fn approved_time_zone(value: &str) -> Option<&'static str> {
    if !aac_files::zoneinfo::valid_name(value) {
        return None;
    }
    value
        .parse::<chrono_tz::Tz>()
        .ok()
        .or_else(|| {
            chrono_tz::TZ_VARIANTS
                .iter()
                .copied()
                .find(|zone| zone.name().eq_ignore_ascii_case(value))
        })
        .map(chrono_tz::Tz::name)
}

#[allow(clippy::cast_precision_loss)]
pub(crate) fn compose(
    engine: Arc<Engine>,
    root: &Path,
    snapshot: Option<&Value>,
    live: &crate::analytics_live::Live,
    raw_query: Option<&str>,
    now: i64,
) -> Answer {
    compose_mode(engine, root, snapshot, live, raw_query, now, false)
}

#[cfg(test)]
pub(crate) fn compose_json(
    engine: Arc<Engine>,
    root: &Path,
    snapshot: Option<&Value>,
    live: &crate::analytics_live::Live,
    raw_query: Option<&str>,
    now: i64,
) -> Answer {
    compose_mode(engine, root, snapshot, live, raw_query, now, true)
}

fn compose_mode(
    engine: Arc<Engine>,
    root: &Path,
    snapshot: Option<&Value>,
    live: &crate::analytics_live::Live,
    raw_query: Option<&str>,
    now: i64,
    json_history: bool,
) -> Answer {
    let mut query = query_object(raw_query)?;
    let refresh = query.get("refresh").and_then(Value::as_bool) == Some(true);
    if refresh {
        live.request_refresh();
    }
    let scanning = live.refreshing();
    let platform = query
        .get("platform")
        .and_then(Value::as_str)
        .ok_or(Decline::Shape)?
        .to_owned();
    if !matches!(platform.as_str(), "mac" | "windows") {
        return Err(Decline::Shape);
    }
    let saved;
    let requested = match query.get("tz").and_then(Value::as_str) {
        Some(tz) => tz,
        None => {
            saved = saved_zone(root);
            &saved
        }
    };
    let tz = approved_time_zone(requested)
        .map(crate::zone_facts::canonical_name)
        .ok_or(Decline::Zone)?;
    query.insert("tz".into(), json!(tz.clone()));

    let dashboard = if let Some(dashboard) = dashboard_of(snapshot, &platform) {
        dashboard_entries(dashboard)?
    } else {
        Map::from_iter([
            ("accounts".to_owned(), Value::Null),
            (
                "settings".to_owned(),
                crate::account_reads::visibility(root)
                    .and_then(|mut value| value.get_mut("visibility").map(Value::take))
                    .unwrap_or(Value::Null),
            ),
        ])
    };
    let now = now as f64;
    let store_engine = Arc::clone(&engine);
    let with_store = |store: &mut EngineStore| {
        let span = if query["range"] == "90d" {
            90.0 * DAY_MS
        } else {
            RETAINED_MS
        };
        let models = aac_store::activity::models(&store_engine).unwrap_or_else(|_| json!({}));
        let names = |key: &str| -> Vec<String> {
            models
                .get(key)
                .and_then(Value::as_array)
                .map(|rows| {
                    rows.iter()
                        .filter_map(|row| row.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default()
        };
        let pricing = {
            static RESOLVERS: std::sync::OnceLock<
                std::sync::Mutex<
                    std::collections::HashMap<std::path::PathBuf, aac_views::pricing::Resolver>,
                >,
            > = std::sync::OnceLock::new();
            let map = RESOLVERS.get_or_init(Default::default);
            let mut guard = map.lock().unwrap_or_else(|p| p.into_inner());
            let resolver = guard
                .entry(root.to_path_buf())
                .or_insert_with(|| aac_views::pricing::Resolver::new(root));
            resolver.facts_table(&names("models"), &names("routes"))
        };
        drop(models);
        let table = aac_providers::analytics_provider_table()
            .into_iter()
            .map(|(id, label, order)| json!({ "id": id, "label": label, "order": order }))
            .collect();
        let input = aac_views::analytics_owned::NativeInput {
            query,
            now,
            tz,
            dashboard,
            live_sources: Value::Array(Vec::new()),
            refreshing: scanning,
            pricing: Value::Object(pricing),
            table,
        };
        let zone_for = |oldest: f64, tz: &str| {
            #[allow(clippy::cast_possible_truncation)]
            let (window_from, window_now) = (oldest.min(now - span).max(0.0) as i64, now as i64);
            (tz != "UTC")
                .then(|| {
                    aac_files::zoneinfo::zone_for_window(tz, window_from, window_now)
                        .or_else(|| crate::zone_facts::analytics_zone(tz, window_from, window_now))
                })
                .flatten()
        };
        if json_history {
            aac_views::analytics_owned::compose_native_json(input, store, zone_for)
        } else {
            aac_views::analytics_owned::compose_native(input, store, zone_for)
        }
    };
    let mut store = EngineStore::new(engine);
    let mut answer = with_store(&mut store)?;
    if live.collection_stopped()
        && let Some(map) = answer.as_object_mut()
    {
        map.insert("refreshError".into(), json!(COLLECTION_STOPPED));
    }
    Ok(answer)
}

const COLLECTION_STOPPED: &str =
    "AAC's history store can't be written, so Analytics collection has stopped.";

pub(crate) struct EngineStore {
    engine: std::sync::Arc<aac_store::engine::Engine>,
}

impl EngineStore {
    pub(crate) fn new(engine: std::sync::Arc<aac_store::engine::Engine>) -> Self {
        Self { engine }
    }
}

impl aac_views::analytics_owned::AnalyticsStore for EngineStore {
    fn activity_oldest(&mut self) -> Result<Option<u64>, aac_views::decline::Decline> {
        let value = aac_store::ops::call(&self.engine, "activityOldest", "{}")
            .map_err(|_| aac_views::decline::Decline::Internal)?;
        Ok(value.as_u64())
    }
    fn quota_oldest(&mut self) -> Result<Option<u64>, aac_views::decline::Decline> {
        let value = aac_store::ops::call(&self.engine, "oldest", "{}")
            .map_err(|_| aac_views::decline::Decline::Internal)?;
        Ok(value.as_u64())
    }
    fn activity_range(&mut self, query: Value) -> Result<Value, aac_views::decline::Decline> {
        aac_store::ops::call(&self.engine, "activityRange", &query.to_string())
            .map_err(|_| aac_views::decline::Decline::Internal)
    }
    fn activity_sources(
        &mut self,
        from_ms: u64,
        to_ms: u64,
    ) -> Result<Value, aac_views::decline::Decline> {
        let args = json!({ "fromMs": from_ms, "toMs": to_ms });
        aac_store::ops::call(&self.engine, "activitySources", &args.to_string())
            .map_err(|_| aac_views::decline::Decline::Internal)
    }
    fn history_records(&mut self, query: Value) -> Result<Value, aac_views::decline::Decline> {
        let query = serde_json::from_value(query).map_err(|_| Decline::Shape)?;
        aac_store::usage::history_records_with_provider(&self.engine, &query)
            .map_err(|_| aac_views::decline::Decline::Internal)
    }
    fn history_typed(
        &mut self,
        query: Value,
    ) -> Result<Vec<aac_views::analytics::HistoryRecord>, aac_views::decline::Decline> {
        let query: aac_store::usage::HistoryQuery =
            serde_json::from_value(query).map_err(|_| Decline::Shape)?;
        let mut rows: Vec<(i64, aac_views::analytics::HistoryRecord)> = Vec::new();
        aac_store::usage::visit_history_records(&self.engine, &query, |visit| {
            let windows = visit
                .readings
                .iter()
                .map(|(index, row)| {
                    let (_, window, series, _) = &visit.windows[*index];
                    let vals = &row.vals;
                    aac_views::analytics::HistoryWindow {
                        key: window.key.clone(),
                        kind: window.kind.clone(),
                        unit: window.unit.clone(),
                        pool_id: window.pool_id.clone(),
                        label: series.label.clone(),
                        used_percent: vals.used_pct,
                        remaining_percent: vals.remaining_pct,
                        reset_at: vals.reset_at.map(aac_store::usage::iso),
                        window_minutes: vals.window_minutes,
                        used: vals.used,
                        limit: vals.limit,
                        remaining: vals.remaining,
                        expires_at: vals.expires_at.map(aac_store::usage::iso),
                        unlimited: vals.unlimited,
                        enabled: vals.enabled,
                        cached_sampled_at: vals.cached_sampled_at.map(aac_store::usage::iso),
                        cached_sampled_at_ms: vals.cached_sampled_at,
                        pool_id_source: series.pool_id_source.clone(),
                        pool_label: series.pool_label.clone(),
                        model_ids: series.model_ids.clone(),
                    }
                })
                .collect();
            let at = visit.at as i64;
            rows.push((
                at,
                aac_views::analytics::HistoryRecord {
                    identity: visit.account.identity.clone(),
                    account_id: visit.account.account_id.clone(),
                    provider: visit.account.provider.clone(),
                    sampled_at_ms: at,
                    sampled_at: aac_store::usage::iso(at),
                    observed_at: aac_store::usage::iso(visit.observed),
                    platform: visit.state.platform.clone(),
                    source: visit.state.source.clone(),
                    status: visit.state.status.clone(),
                    is_active: visit.state.is_active,
                    windows,
                },
            ));
        })
        .map_err(|_| aac_views::decline::Decline::Internal)?;
        rows.sort_by_key(|(at, _)| *at);
        Ok(rows.into_iter().map(|(_, row)| row).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_analytics_reads_quota_history_from_the_hosted_store() {
        let root = tempfile::tempdir().expect("fixture root");
        let store = root.path().join("store");
        let engine = aac_store::ops::open_engine(store.to_str().expect("store path"), None, None)
            .expect("open fixture store");
        let engine = Arc::new(engine);
        let empty_inventory =
            json!({"dashboards":[{"platform":"windows","dashboard":{"accounts":[]}}]});
        let answer = compose(
            Arc::clone(&engine),
            root.path(),
            Some(&empty_inventory),
            &crate::analytics_live::Live::default(),
            Some("platform=windows&range=7d&tz=UTC"),
            1_795_046_400_000,
        )
        .expect("compose with the real store method schema");
        assert_eq!(answer["range"]["preset"], "7d");
        assert_eq!(answer["range"]["tz"], "UTC");
        assert_eq!(answer["accounts"], json!([]));
        assert_eq!(answer["history"]["status"], "ok");
        let answer = compose(
            engine,
            root.path(),
            Some(&empty_inventory),
            &crate::analytics_live::Live::default(),
            Some("platform=mac&range=7d&tz=UTC"),
            1_795_046_400_000,
        )
        .expect("missing platform leaves coverage unavailable");
        assert_eq!(answer["history"]["status"], "unavailable");
    }

    #[test]
    fn a_stopped_collection_is_said_in_the_answer() {
        let root = tempfile::tempdir().expect("fixture root");
        let store = root.path().join("store");
        let engine = aac_store::ops::open_engine(store.to_str().expect("store path"), None, None)
            .expect("open fixture store");
        let engine = Arc::new(engine);
        let live = crate::analytics_live::Live::default();
        let query = Some("range=7d&tz=UTC");
        let now = 1_795_046_400_000;
        let running = compose(Arc::clone(&engine), root.path(), None, &live, query, now)
            .expect("compose while collecting");
        assert!(running.get("refreshError").is_none_or(Value::is_null));
        live.set_collection_stopped(true);
        let stopped = compose(Arc::clone(&engine), root.path(), None, &live, query, now)
            .expect("compose after collection stopped");
        assert_eq!(stopped["refreshError"], json!(COLLECTION_STOPPED));
        live.set_collection_stopped(false);
        let resumed = compose(engine, root.path(), None, &live, query, now)
            .expect("compose after collection resumed");
        assert!(resumed.get("refreshError").is_none_or(Value::is_null));
    }

    #[test]
    fn devin_hours_in_the_store_count_in_the_totals_models_and_days_unpriced() {
        let root = tempfile::tempdir().expect("fixture root");
        let store = root.path().join("store");
        let engine = aac_store::ops::open_engine(store.to_str().expect("store path"), None, None)
            .expect("open fixture store");
        let engine = Arc::new(engine);
        let now: i64 = 1_795_046_400_000;
        let hour: i64 = 3_600_000;
        let day: i64 = 24 * hour;
        let unpriced_cell = |at: i64, model: &str, input: u64, output: u64, fallback: f64| {
            json!({"hour": aac_store::usage::iso(at), "sessionKey": Value::Null, "route": "",
                "modelRaw": model, "inputTokens": input, "outputTokens": output,
                "cacheCreationTokens": 0, "cacheReadTokens": 0,
                "costUsd": fallback, "fallbackCostUsd": fallback, "events": 2})
        };
        let ingested = aac_store::ops::call(
            &engine,
            "activityIngest",
            &json!({"reports": [{
                "schema": "aac.usage-report.v1", "computer": "ubuntu", "tool": "devin",
                "readAt": aac_store::usage::iso(now), "state": "ok", "complete": true,
                "coverFrom": aac_store::usage::iso(now - 30 * day),
                "cells": [
                    unpriced_cell(now - 2 * day, "swe-9-9-max", 1_200_000, 30_000, 4.05),
                    unpriced_cell(now - 2 * day + 5 * hour, "swe-9-9-high", 400_000, 10_000, 1.35),
                    unpriced_cell(now - day + 3 * hour, "swe-9-9-max", 800_000, 20_000, 2.7),
                ],
            }]})
            .to_string(),
        )
        .expect("ingest the Devin report");
        assert_eq!(ingested["put"], 3, "{ingested}");

        let answer = compose(
            engine,
            root.path(),
            None,
            &crate::analytics_live::Live::default(),
            Some("range=7d&tz=UTC"),
            now,
        )
        .expect("compose with Devin hours");
        let activity = &answer["activity"];
        assert_eq!(activity["totals"]["inputTokens"], json!(2_400_000));
        assert_eq!(activity["totals"]["outputTokens"], json!(60_000));

        let providers = activity["providers"].as_array().expect("providers");
        assert_eq!(providers.len(), 1, "{providers:?}");
        assert_eq!(providers[0]["provider"], "other");
        assert_eq!(providers[0]["tools"], json!(["devin"]));
        assert_eq!(providers[0]["totals"]["inputTokens"], json!(2_400_000));

        let models = activity["models"].as_array().expect("models");
        let model = |name: &str| {
            models
                .iter()
                .find(|row| row["model"] == name)
                .unwrap_or_else(|| panic!("{name} listed in {models:?}"))
        };
        for (name, input) in [("swe-9-9-max", 2_000_000), ("swe-9-9-high", 400_000)] {
            let row = model(name);
            assert_eq!(row["provider"], "other", "{name}");
            assert_eq!(row["tools"], json!(["devin"]), "{name}");
            assert_eq!(row["inputTokens"], json!(input), "{name}");
            let estimate = row["estimatedCostUsd"].as_f64().expect("estimate");
            assert!(
                estimate > 0.0,
                "{name}: an unpriced model is not a zero cost"
            );
            assert_eq!(row["fallbackCostUsd"].as_f64(), Some(estimate), "{name}");
            assert_eq!(
                aac_views::analytics_usage::not_logged_part(Some(row), Some(estimate)),
                estimate,
                "{name}: the page shows the whole cost as not logged"
            );
            assert_eq!(
                aac_views::analytics_usage::listed_rate(row.get("rates")),
                None,
                "{name}: no listed rate"
            );
        }

        let days: Vec<(&str, u64)> = activity["byDay"]
            .as_array()
            .expect("byDay")
            .iter()
            .map(|row| {
                assert_eq!(row["provider"], "other");
                (
                    row["date"].as_str().expect("date"),
                    row["inputTokens"].as_u64().expect("input"),
                )
            })
            .collect();
        assert_eq!(days, [("2026-11-17", 1_600_000), ("2026-11-18", 800_000)]);
    }

    const ARGON_DAY: i64 = 86_400_000;

    fn instant(text: &str) -> i64 {
        aac_num::ecma::parse_instant(text).expect("an instant")
    }

    fn argon_store(
        cells: &[(i64, &str, u64, Option<f64>)],
        now: i64,
    ) -> (tempfile::TempDir, Arc<Engine>) {
        let root = tempfile::tempdir().expect("fixture root");
        let store = root.path().join("store");
        let engine = aac_store::ops::open_engine(store.to_str().expect("store path"), None, None)
            .expect("open fixture store");
        let engine = Arc::new(engine);
        let rows: Vec<Value> = cells
            .iter()
            .map(|(at, model, input, cost)| {
                json!({"hour": aac_store::usage::iso(*at), "sessionKey": Value::Null, "route": "",
                    "modelRaw": model, "inputTokens": input, "outputTokens": 0,
                    "cacheCreationTokens": 0, "cacheReadTokens": 0,
                    "costUsd": cost, "events": 2})
            })
            .collect();
        let cover_from = cells.iter().map(|(at, ..)| *at).min().expect("a cell") - ARGON_DAY;
        let ingested = aac_store::ops::call(
            &engine,
            "activityIngest",
            &json!({"reports": [{
                "schema": "aac.usage-report.v1", "computer": "ubuntu", "tool": "devin",
                "readAt": aac_store::usage::iso(now), "state": "ok", "complete": true,
                "coverFrom": aac_store::usage::iso(cover_from),
                "cells": rows,
            }]})
            .to_string(),
        )
        .expect("ingest the priced hours");
        assert_eq!(ingested["put"], cells.len(), "{ingested}");
        (root, engine)
    }

    fn argon_row(answer: &Value) -> Value {
        let models = answer["activity"]["models"]
            .as_array()
            .unwrap_or_else(|| panic!("models in {answer}"));
        models
            .iter()
            .find(|row| row["model"] == "gemini-4-argon")
            .cloned()
            .unwrap_or_else(|| panic!("argon in {models:?}"))
    }

    fn usd(value: &Value) -> Option<f64> {
        value.as_f64().map(|v| (v * 1_000.0).round() / 1_000.0)
    }

    fn all_time_of(cells: &[(i64, &str, u64, Option<f64>)], tz: &str, now: i64) -> Value {
        let (root, engine) = argon_store(cells, now);
        let query = format!("range=all&tz={tz}");
        compose(
            engine,
            root.path(),
            None,
            &crate::analytics_live::Live::default(),
            Some(&query),
            now,
        )
        .expect("the all-time view")
    }

    #[test]
    fn a_day_whose_price_changed_counts_its_own_hours_in_the_all_time_view() {
        let now = instant("2026-12-26T00:00:00Z");
        let old = now - 200 * ARGON_DAY;
        let end = instant("2026-12-01T10:00:00Z");
        for saved in [Some(8.0), None] {
            let cells = [
                (old, "swe-9-9-max", 1_000_000, None),
                (end, "gemini-4-argon", 2_000_000, saved),
            ];
            let row = argon_row(&all_time_of(&cells, "UTC", now));
            assert_eq!(
                usd(&row["costByType"]["input"]),
                Some(8.0),
                "saved {saved:?}: {row}"
            );
            assert_eq!(
                row["costByTypeReconciled"],
                json!(true),
                "saved {saved:?}: {row}"
            );
            assert_eq!(
                usd(&row["estimatedCostUsd"]),
                Some(8.0),
                "saved {saved:?}: {row}"
            );
            assert_eq!(
                usd(&row["rates"]["inputPerMillion"]),
                Some(4.0),
                "saved {saved:?}: {row}"
            );
        }
    }

    #[test]
    fn a_day_whose_price_changed_counts_its_own_hours_in_tokyo() {
        let now = instant("2026-12-26T00:00:00Z");
        let old = now - 200 * ARGON_DAY;
        let cells = [
            (old, "swe-9-9-max", 1_000_000, None),
            (
                instant("2026-12-01T12:00:00Z"),
                "gemini-4-argon",
                2_000_000,
                None,
            ),
        ];
        let row = argon_row(&all_time_of(&cells, "Asia/Tokyo", now));
        assert_eq!(usd(&row["estimatedCostUsd"]), Some(8.0), "{row}");
        assert_eq!(usd(&row["costByType"]["input"]), Some(8.0), "{row}");
    }

    #[test]
    fn a_half_hour_zone_counts_the_hours_of_the_day_the_price_changed_in() {
        let now = instant("2026-12-26T00:00:00Z");
        let old = now - 200 * ARGON_DAY;
        let cells = [
            (old, "swe-9-9-max", 1_000_000, None),
            (
                instant("2026-12-01T10:00:00Z"),
                "gemini-4-argon",
                2_000_000,
                None,
            ),
        ];
        let row = argon_row(&all_time_of(&cells, "Asia/Kolkata", now));
        assert_eq!(usd(&row["estimatedCostUsd"]), Some(8.0), "{row}");
        assert_eq!(usd(&row["costByType"]["input"]), Some(8.0), "{row}");
    }

    #[test]
    fn the_days_beside_the_change_are_priced_as_one_day() {
        let now = instant("2026-12-26T00:00:00Z");
        let old = now - 200 * ARGON_DAY;
        let cells = [
            (old, "swe-9-9-max", 1_000_000, None),
            (
                instant("2026-12-02T10:00:00Z"),
                "gemini-4-argon",
                2_000_000,
                None,
            ),
        ];
        let row = argon_row(&all_time_of(&cells, "UTC", now));
        assert_eq!(usd(&row["costByType"]["input"]), Some(8.0), "Dec 2: {row}");
        let cells = [
            (old, "swe-9-9-max", 1_000_000, None),
            (
                instant("2026-12-01T10:00:00Z"),
                "gemini-4-argon",
                2_000_000,
                None,
            ),
        ];
        let (root, engine) = argon_store(&cells, now);
        let month = compose(
            engine,
            root.path(),
            None,
            &crate::analytics_live::Live::default(),
            Some("range=30d&tz=UTC"),
            now,
        )
        .expect("the 30-day view");
        let row = argon_row(&month);
        assert_eq!(usd(&row["costByType"]["input"]), Some(8.0), "30d: {row}");
    }

    #[test]
    fn the_change_day_as_the_last_day_of_the_range_counts_its_own_hours() {
        let now = instant("2026-12-26T00:00:00Z");
        let old = instant("2026-06-09T00:00:00Z");
        let cells = [
            (old, "swe-9-9-max", 1_000_000, None),
            (
                instant("2026-12-01T10:00:00Z"),
                "gemini-4-argon",
                2_000_000,
                None,
            ),
        ];
        let (root, engine) = argon_store(&cells, now);
        let answer = compose(
            engine,
            root.path(),
            None,
            &crate::analytics_live::Live::default(),
            Some("range=custom&from=2026-06-10&to=2026-12-01&tz=UTC"),
            now,
        )
        .expect("the range that ends on the change day");
        let row = argon_row(&answer);
        assert_eq!(usd(&row["costByType"]["input"]), Some(8.0), "{row}");
        assert_eq!(usd(&row["rates"]["inputPerMillion"]), Some(4.0), "{row}");
    }

    fn encoded(result: Answer, query: &str) -> Value {
        let (_, bytes) = encode(result, Some(query)).expect("encode");
        serde_json::from_slice(&bytes).expect("json")
    }

    #[test]
    fn a_pending_analytics_refresh_stays_queued_until_the_pass_completes() {
        let root = tempfile::tempdir().expect("fixture root");
        let store = root.path().join("store");
        let engine = aac_store::ops::open_engine(store.to_str().expect("store path"), None, None)
            .expect("open fixture store");
        let engine = Arc::new(engine);
        let live = crate::analytics_live::Live::default();
        let now = 1_795_046_400_000;
        let first = encoded(
            compose(
                Arc::clone(&engine),
                root.path(),
                None,
                &live,
                Some("range=7d&tz=UTC&refresh=true"),
                now,
            ),
            "range=7d&tz=UTC&refresh=true",
        );
        let fetched = first["activity"]["fetchedAt"].clone();
        assert_eq!(first["refreshing"], json!(true));
        assert_eq!(first["activity"]["refreshing"], json!(true));
        let queued = encoded(
            compose(
                Arc::clone(&engine),
                root.path(),
                None,
                &live,
                Some("range=7d&tz=UTC"),
                now,
            ),
            "range=7d&tz=UTC",
        );
        assert_eq!(queued["refreshing"], json!(true));
        assert_eq!(queued["activity"]["refreshing"], json!(true));
        assert_eq!(queued["activity"]["fetchedAt"], fetched);
        let live = std::sync::Arc::new(live);
        drop(live.pass());
        let later = 1_795_046_460_000;
        let done = encoded(
            compose(
                engine,
                root.path(),
                None,
                &live,
                Some("range=7d&tz=UTC"),
                later,
            ),
            "range=7d&tz=UTC",
        );
        assert_eq!(done["refreshing"], json!(false));
        assert_eq!(done["activity"]["refreshing"], json!(false));
    }

    mod the_price_over_a_change {
        use super::*;

        const M: u64 = 1_000_000;
        const HOUR: i64 = 3_600_000;
        const DEVIN: (&str, &str) = ("devin", "");
        const AGY: (&str, &str) = ("antigravity", "");
        const OMP: (&str, &str) = ("omp", "google");
        const UNLISTED: &str =
            "Some of its usage has no listed price; that cost was logged with the usage.";
        const UNLOGGED: &str = "Some of its usage has no listed price and no logged cost.";

        #[derive(Clone)]
        struct Used {
            at: i64,
            by: (&'static str, &'static str),
            model: &'static str,
            tokens: [u64; 4],
            saved: Option<f64>,
            stand_in: Option<f64>,
        }

        fn used(at: &str, by: (&'static str, &'static str), model: &'static str) -> Used {
            Used {
                at: instant(at),
                by,
                model,
                tokens: [M, M / 10, 0, 10 * M],
                saved: None,
                stand_in: None,
            }
        }

        fn long_ago(now: i64) -> Used {
            let mut old = used("2026-05-01T00:00:00Z", DEVIN, "claude-sonnet-4-6");
            old.at = (now - 200 * ARGON_DAY).div_euclid(HOUR) * HOUR;
            old
        }

        fn stocked(cells: &[Used], now: i64) -> (tempfile::TempDir, Arc<Engine>) {
            let root = tempfile::tempdir().expect("fixture root");
            let store = root.path().join("store");
            let engine = Arc::new(
                aac_store::ops::open_engine(store.to_str().expect("store path"), None, None)
                    .expect("open fixture store"),
            );
            let from = cells.iter().map(|cell| cell.at).min().expect("a cell") - ARGON_DAY;
            let mut tools: Vec<&str> = cells.iter().map(|cell| cell.by.0).collect();
            tools.sort_unstable();
            tools.dedup();
            let reports: Vec<Value> = tools
                .iter()
                .map(|tool| {
                    let rows: Vec<Value> = cells
                        .iter()
                        .filter(|cell| cell.by.0 == *tool)
                        .map(|cell| {
                            json!({"hour": aac_store::usage::iso(cell.at), "sessionKey": Value::Null,
                                "route": cell.by.1, "modelRaw": cell.model,
                                "inputTokens": cell.tokens[0], "outputTokens": cell.tokens[1],
                                "cacheCreationTokens": cell.tokens[2], "cacheReadTokens": cell.tokens[3],
                                "costUsd": cell.saved, "fallbackCostUsd": cell.stand_in, "events": 1})
                        })
                        .collect();
                    json!({"schema": "aac.usage-report.v1", "computer": "ubuntu", "tool": tool,
                        "readAt": aac_store::usage::iso(now), "state": "ok", "complete": true,
                        "coverFrom": aac_store::usage::iso(from), "cells": rows})
                })
                .collect();
            let ingested = aac_store::ops::call(
                &engine,
                "activityIngest",
                &json!({ "reports": reports }).to_string(),
            )
            .expect("ingest");
            assert_eq!(ingested["accepted"], reports.len(), "{ingested}");
            assert_eq!(ingested["refused"], json!([]), "{ingested}");
            (root, engine)
        }

        fn lists(root: &Path, rows: &[(&str, &str, [f64; 4])]) {
            let mut providers = Map::new();
            for (provider, model, price) in rows {
                let entry = providers
                    .entry((*provider).to_owned())
                    .or_insert_with(|| json!({"models": {}}));
                entry["models"][*model] = json!({"id": model, "cost": {
                    "input": price[0], "output": price[1],
                    "cache_write": price[2], "cache_read": price[3]}});
            }
            let file = aac_views::pricing::models_dev::cache_path(root);
            aac_views::pricing::models_dev::RegistryCache::new(file).write(&providers, 0.0);
        }

        fn view(engine: &Arc<Engine>, root: &Path, query: &str, now: i64) -> Value {
            compose(
                Arc::clone(engine),
                root,
                None,
                &crate::analytics_live::Live::default(),
                Some(query),
                now,
            )
            .unwrap_or_else(|reason| panic!("{query}: {reason:?}"))
        }

        fn page(
            answer: &Value,
            tz: &str,
            now: i64,
        ) -> (Value, aac_views::analytics_usage::ActivityData) {
            let state = aac_views::analytics_usage::PageState {
                range: answer["range"]["preset"]
                    .as_str()
                    .unwrap_or("30d")
                    .to_owned(),
                from: answer["range"]["from"].as_str().map(instant),
                to: answer["range"]["to"].as_str().map(instant),
                prov: "all".into(),
                heat: "cost".into(),
                donut: "cost".into(),
                cbm_sort: "cost".into(),
                donut_open: Vec::new(),
                split: true,
                cache: true,
            };
            let zone = if tz == "UTC" {
                aac_num::intl::Zone::proven(0, aac_num::ecma::MAX_TIME, &[[0, 0]])
            } else {
                aac_files::zoneinfo::zone_for_window(
                    tz,
                    now - 400 * ARGON_DAY,
                    now + 60 * ARGON_DAY,
                )
            }
            .expect("the zone");
            let (usage, _, data) = aac_views::analytics_usage_view::usage_view_with_data(
                answer,
                &state,
                now,
                tz,
                &zone,
                aac_num::intl::STYLES[0],
                &aac_views::analytics_usage_view::Sizes {
                    trend: None,
                    daily: None,
                    heat: None,
                },
            )
            .expect("the page");
            (usage, data)
        }

        fn money(rows: &Value, at: &str) -> f64 {
            rows.as_array()
                .unwrap_or_else(|| panic!("rows of {at}: {rows}"))
                .iter()
                .map(|row| {
                    let row = if row.get("totals").is_some_and(Value::is_object) {
                        &row["totals"]
                    } else {
                        row
                    };
                    row["estimatedCostUsd"].as_f64().unwrap_or(0.0)
                })
                .sum()
        }

        fn places(answer: &Value, tz: &str, now: i64) -> Vec<(&'static str, f64)> {
            let activity = &answer["activity"];
            let (_, data) = page(answer, tz, now);
            let state = aac_views::analytics_usage::PageState {
                range: "30d".into(),
                from: None,
                to: None,
                prov: "all".into(),
                heat: "cost".into(),
                donut: "cost".into(),
                cbm_sort: "cost".into(),
                donut_open: Vec::new(),
                split: false,
                cache: false,
            };
            let cards = aac_views::analytics_usage_models::models_shown(&data, &state);
            let unknown: f64 = activity["totals"]["fallbackCostUsd"]
                .as_f64()
                .unwrap_or(0.0);
            vec![
                (
                    "totals",
                    activity["totals"]["estimatedCostUsd"]
                        .as_f64()
                        .expect("the total"),
                ),
                ("providers", money(&activity["providers"], "providers")),
                ("byDay", money(&activity["byDay"], "byDay")),
                ("byHour", money(&activity["byHour"], "byHour")),
                ("models", money(&activity["models"], "models")),
                ("byDayModel", money(&activity["byDayModel"], "byDayModel")),
                (
                    "page chart",
                    data.hours.iter().map(|hour| hour.cost).sum::<f64>() + unknown,
                ),
                (
                    "page cards",
                    cards.iter().map(|card| card.logged).sum::<f64>() + unknown,
                ),
                (
                    "page card parts",
                    cards.iter().map(|card| card.cost.total()).sum::<f64>() + unknown,
                ),
                (
                    "page providers",
                    data.sessions.iter().filter_map(|row| row.cost).sum::<f64>() + unknown,
                ),
            ]
        }

        fn own_price(cell: &Used) -> [f64; 4] {
            let before = |moment: &str| cell.at < instant(moment);
            match cell.model {
                "gemini-4-argon" if before("2026-12-01T08:00:00Z") => [2.0, 10.0, 0.0, 0.1],
                "gemini-4-argon" => [4.0, 20.0, 0.0, 0.2],
                "gemini-3.8-flash" if before("2027-01-01T08:00:00Z") => [0.75, 3.75, 0.0, 0.075],
                "gemini-3.8-flash" => [1.5, 7.5, 0.0, 0.15],
                "swe-2-1" if before("2027-01-31T08:00:00Z") => [0.5, 2.5, 0.0, 0.05],
                "swe-2-1" => [2.0, 10.0, 0.0, 0.2],
                "claude-sonnet-4-6" | "swe-9-9-max" => [3.0, 15.0, 3.75, 0.3],
                other => panic!("no price for {other}"),
            }
        }

        fn owed_with(cells: &[Used], from: i64, to: i64, price: &dyn Fn(&Used) -> [f64; 4]) -> f64 {
            cells
                .iter()
                .filter(|cell| cell.at >= from && cell.at < to)
                .map(|cell| {
                    cell.saved.unwrap_or_else(|| {
                        cell.tokens
                            .iter()
                            .zip(price(cell))
                            .map(|(tokens, price)| *tokens as f64 / 1e6 * price)
                            .sum()
                    })
                })
                .sum()
        }

        fn owed(cells: &[Used], from: i64, to: i64) -> f64 {
            cells
                .iter()
                .filter(|cell| cell.at >= from && cell.at < to)
                .map(|cell| {
                    cell.saved.unwrap_or_else(|| {
                        cell.tokens
                            .iter()
                            .zip(own_price(cell))
                            .map(|(tokens, price)| *tokens as f64 / 1e6 * price)
                            .sum()
                    })
                })
                .sum()
        }

        fn agrees(
            cells: &[Used],
            answer: &Value,
            tz: &str,
            now: i64,
            what: &str,
            wrong: &mut Vec<String>,
        ) {
            agrees_with(cells, answer, tz, now, what, wrong, &own_price);
        }

        fn agrees_with(
            cells: &[Used],
            answer: &Value,
            tz: &str,
            now: i64,
            what: &str,
            wrong: &mut Vec<String>,
            price: &dyn Fn(&Used) -> [f64; 4],
        ) {
            let from = instant(answer["range"]["from"].as_str().expect("from"));
            let to = instant(answer["range"]["to"].as_str().expect("to"));
            let owed = owed_with(cells, from, to.max(from + 1), price);
            for (place, shown) in places(answer, tz, now) {
                if (shown - owed).abs() > 0.005 {
                    wrong.push(format!("{what}, {place}: {shown} beside {owed}"));
                }
            }
        }

        fn mixed() -> Vec<Used> {
            let mut cells = vec![
                used("2026-11-20T10:00:00Z", AGY, "gemini-4-argon"),
                used("2026-11-30T21:00:00Z", OMP, "gemini-4-argon"),
                used("2026-12-01T06:00:00Z", AGY, "gemini-4-argon"),
                used("2026-12-01T07:00:00Z", OMP, "gemini-4-argon"),
                used("2026-12-01T08:00:00Z", AGY, "gemini-4-argon"),
                used("2026-12-01T09:00:00Z", OMP, "gemini-4-argon"),
                used("2026-12-10T10:00:00Z", AGY, "gemini-4-argon"),
                used("2026-12-20T10:00:00Z", DEVIN, "swe-9-9-max"),
                used("2026-12-28T10:00:00Z", AGY, "gemini-3.8-flash"),
                used("2027-01-01T07:00:00Z", OMP, "gemini-3.8-flash"),
                used("2027-01-01T08:00:00Z", AGY, "gemini-3.8-flash"),
                used("2027-01-15T08:00:00Z", OMP, "gemini-3.8-flash"),
                used("2027-01-31T07:00:00Z", DEVIN, "swe-2-1"),
                used("2027-01-31T08:00:00Z", DEVIN, "swe-2-1"),
                used("2027-02-05T08:00:00Z", DEVIN, "swe-2-1"),
                used("2027-02-05T09:00:00Z", DEVIN, "claude-sonnet-4-6"),
            ];
            for index in [0, 4, 9, 13] {
                cells[index].saved = Some(own_price(&cells[index]).iter().sum::<f64>() * 2.0);
            }
            cells
        }

        #[test]
        fn every_place_that_sums_money_agrees_to_the_cent() {
            let now = instant("2026-12-02T00:00:00Z");
            let mut cells = mixed();
            cells.retain(|cell| cell.at <= now);
            cells.push(long_ago(now));
            let (root, engine) = stocked(&cells, now);
            let _ = root;
            let unit = [1.0, 5.0, 0.0, 0.05];
            let mut prices = Map::new();
            for cell in &cells {
                for held in [
                    cell.by.1,
                    cell.by.0,
                    "",
                    "antigravity",
                    "google",
                    "google-antigravity",
                ] {
                    prices.insert(
                        format!("{}\0{held}", cell.model),
                        json!({
                            "inputPerMillion": unit[0], "outputPerMillion": unit[1],
                            "cacheCreationPerMillion": unit[2], "cacheReadPerMillion": unit[3],
                            "source": "builtin",
                        }),
                    );
                }
            }
            let prices = Value::Object(prices);
            let price = |_: &Used| unit;
            let mut wrong = Vec::new();
            let mut views = 0;
            for tz in ["UTC", "America/Los_Angeles", "Asia/Kolkata"] {
                for range in [
                    "range=7d",
                    "range=30d",
                    "range=90d",
                    "range=all",
                    "range=custom&from=2026-11-19&to=2026-12-05",
                    "range=custom&from=2026-11-10&to=2026-12-01",
                    "range=custom&from=2026-01-01&to=2026-06-01",
                    "range=custom&from=2026-05-01&to=2026-05-31",
                ] {
                    let query = format!("{range}&tz={tz}");
                    let answer = view_at_prices(&engine, range, tz, now, &prices);
                    agrees_with(&cells, &answer, tz, now, &query, &mut wrong, &price);
                    views += 1;
                }
            }
            assert_eq!(views, 24);
            assert!(wrong.is_empty(), "{wrong:#?}");
        }

        fn days(answer: &Value) -> std::collections::BTreeMap<String, i64> {
            let mut out = std::collections::BTreeMap::new();
            for row in answer["activity"]["byDay"].as_array().expect("byDay") {
                let cents = row["estimatedCostUsd"].as_f64().unwrap_or(0.0) * 1_000.0;
                *out.entry(row["date"].as_str().expect("date").to_owned())
                    .or_insert(0) += cents.round() as i64;
            }
            out
        }

        const ZONES: [&str; 12] = [
            "UTC",
            "America/Los_Angeles",
            "America/New_York",
            "America/St_Johns",
            "Asia/Tokyo",
            "Asia/Kolkata",
            "Asia/Kathmandu",
            "Pacific/Kiritimati",
            "Pacific/Pago_Pago",
            "Australia/Lord_Howe",
            "America/Havana",
            "Europe/Berlin",
        ];

        #[cfg(unix)]
        #[test]
        fn the_day_of_each_change_costs_its_hours_in_twelve_zones() {
            let mut wrong = Vec::new();
            let mut views = 0;
            for (model, change, nows) in [
                (
                    "gemini-4-argon",
                    "2026-12-01T08:00:00Z",
                    ["2026-12-26T00:00:00Z", "2026-12-02T12:30:00Z"],
                ),
                (
                    "gemini-3.8-flash",
                    "2026-12-01T08:00:00Z",
                    ["2026-12-20T00:00:00Z", "2026-12-01T15:30:00Z"],
                ),
                (
                    "swe-2-1",
                    "2026-12-20T08:00:00Z",
                    ["2026-12-27T00:00:00Z", "2026-12-20T20:30:00Z"],
                ),
            ] {
                let change = instant(change);
                for now in nows.map(instant) {
                    for saved in [false, true] {
                        let mut cells = vec![long_ago(now)];
                        for step in -40..40 {
                            let at = change + step * HOUR;
                            if at + HOUR > now {
                                continue;
                            }
                            let mut cell = used("2026-12-01T00:00:00Z", DEVIN, model);
                            cell.at = at;
                            if saved && step % 3 == 0 {
                                cell.saved = Some(
                                    own_price(&cell)[0]
                                        + own_price(&cell)[1] / 10.0
                                        + own_price(&cell)[3] * 10.0,
                                );
                            }
                            cells.push(cell);
                        }
                        let (root, engine) = stocked(&cells, now);
                        for tz in ZONES {
                            let all =
                                view(&engine, root.path(), &format!("range=all&tz={tz}"), now);
                            let month =
                                view(&engine, root.path(), &format!("range=30d&tz={tz}"), now);
                            let what = format!("{model} at {now} in {tz}, saved {saved}");
                            agrees(&cells, &all, tz, now, &format!("all, {what}"), &mut wrong);
                            agrees(&cells, &month, tz, now, &format!("30d, {what}"), &mut wrong);
                            let long = days(&all);
                            for (day, cents) in days(&month) {
                                if long.get(&day) != Some(&cents) {
                                    wrong.push(format!(
                                        "{what}: {day} is {cents} in 30d and {:?} in all",
                                        long.get(&day)
                                    ));
                                }
                            }
                            views += 1;
                        }
                    }
                }
            }
            assert_eq!(views, 144);
            assert!(
                wrong.is_empty(),
                "{} wrong: {:#?}",
                wrong.len(),
                &wrong[..wrong.len().min(20)]
            );
        }

        fn view_at_prices(
            engine: &Arc<Engine>,
            range: &str,
            tz: &str,
            now: i64,
            pricing: &Value,
        ) -> Value {
            let query = query_object(Some(&format!("{range}&tz={tz}"))).expect("the query");
            let input = aac_views::analytics_owned::NativeInput {
                query,
                now: now as f64,
                tz: tz.to_owned(),
                dashboard: Map::from_iter([
                    ("accounts".to_owned(), Value::Null),
                    ("settings".to_owned(), Value::Null),
                ]),
                live_sources: Value::Array(Vec::new()),
                refreshing: false,
                pricing: pricing.clone(),
                table: aac_providers::analytics_provider_table()
                    .into_iter()
                    .map(|(id, label, order)| json!({"id": id, "label": label, "order": order}))
                    .collect(),
            };
            let mut store = EngineStore::new(Arc::clone(engine));
            aac_views::analytics_owned::compose_native(input, &mut store, |oldest, tz| {
                aac_files::zoneinfo::zone_for_window(
                    tz,
                    (oldest as i64).min(now - 40 * ARGON_DAY),
                    now,
                )
            })
            .unwrap_or_else(|reason| panic!("{range} {tz}: {reason:?}"))
        }

        #[cfg(unix)]
        #[test]
        fn a_change_on_the_day_the_clocks_change_costs_its_hours() {
            let mut wrong = Vec::new();
            let mut views = 0;
            for (tz, clocks) in [
                ("America/New_York", "2026-11-01T06:00:00Z"),
                ("America/New_York", "2026-03-08T07:00:00Z"),
                ("America/Havana", "2026-03-08T05:00:00Z"),
                ("America/Havana", "2026-11-01T05:00:00Z"),
                ("Australia/Lord_Howe", "2026-10-03T15:00:00Z"),
                ("Europe/Berlin", "2026-03-29T01:00:00Z"),
            ] {
                let clocks = instant(clocks);
                let now = clocks + 20 * ARGON_DAY;
                for shift in [-12, -2, -1, 0, 1, 2, 12] {
                    let change = clocks + shift * HOUR;
                    let price = |input: f64| {
                        json!({"inputPerMillion": input, "outputPerMillion": 0.0,
                            "cacheCreationPerMillion": 0.0, "cacheReadPerMillion": 0.0})
                    };
                    let mut row = price(1.0);
                    row["source"] = json!("builtin");
                    let mut later = price(3.0);
                    later["at"] = json!(change);
                    row["holdsFrom"] = json!([later]);
                    let mut old = price(1.0);
                    old["source"] = json!("builtin");
                    let pricing = json!({"model-nine\0": row, "claude-sonnet-4-6\0": old});
                    let mut cells = vec![long_ago(now)];
                    let mut owed = 0.0;
                    for step in -40..40 {
                        let mut cell = used("2026-12-01T00:00:00Z", DEVIN, "model-nine");
                        cell.at = clocks + step * HOUR;
                        cell.tokens = [M, 0, 0, 0];
                        owed += if cell.at < change { 1.0 } else { 3.0 };
                        cells.push(cell);
                    }
                    let (_root, engine) = stocked(&cells, now);
                    let all = view_at_prices(&engine, "range=all", tz, now, &pricing);
                    let month = view_at_prices(&engine, "range=30d", tz, now, &pricing);
                    for (name, answer) in [("all", &all), ("30d", &month)] {
                        let shown = answer["activity"]["models"]
                            .as_array()
                            .expect("models")
                            .iter()
                            .find(|row| row["model"] == "model-nine")
                            .and_then(|row| row["estimatedCostUsd"].as_f64())
                            .expect("the model's cost");
                        if (shown - owed).abs() > 0.005 {
                            wrong.push(format!("{tz} {shift:+} h, {name}: {shown} beside {owed}"));
                        }
                    }
                    let long = days(&all);
                    for (day, cents) in days(&month) {
                        if long.get(&day) != Some(&cents) {
                            wrong.push(format!(
                                "{tz} {shift:+} h: {day} is {cents} in 30d and {:?} in all",
                                long.get(&day)
                            ));
                        }
                    }
                    views += 1;
                }
            }
            assert_eq!(views, 42);
            assert!(
                wrong.is_empty(),
                "{} wrong: {:#?}",
                wrong.len(),
                &wrong[..wrong.len().min(20)]
            );
        }

        fn sonnet(listed: [f64; 4], listed_at: &str, other_at: &str, logged: bool) -> String {
            let now = instant("2026-12-26T00:00:00Z");
            let mut other = used(other_at, DEVIN, "claude-sonnet-4.6");
            if logged {
                other.saved = Some(7.5);
            }
            let cells = [
                used(listed_at, ("omp", "openrouter"), "claude-sonnet-4.6"),
                other,
            ];
            let (root, engine) = stocked(&cells, now);
            lists(
                root.path(),
                &[
                    ("openrouter", "claude-sonnet-4.6", listed),
                    (
                        "poe",
                        "claude-sonnet-4.6",
                        [2.5758, 12.8788, 3.2197, 0.2576],
                    ),
                ],
            );
            let answer = view(&engine, root.path(), "range=30d&tz=UTC", now);
            let rates = answer["activity"]["models"][0]["rates"].clone();
            let (usage, _) = page(&answer, "UTC", now);
            let text = usage.to_string();
            let shown = text
                .split('"')
                .find(|part| {
                    part.contains("per million tokens")
                        || part.contains("CCS lists no rate")
                        || part.contains("Part of this cost")
                })
                .unwrap_or("no words about the price")
                .to_owned();
            format!("{rates} | {shown}")
        }

        #[test]
        fn real_road_a_listed_sonnet_price_stays_beside_an_unlisted_tool() {
            let mut wrong = Vec::new();
            for (listed_at, other_at) in [
                ("2026-12-10T12:00:00Z", "2026-12-11T12:00:00Z"),
                ("2026-12-11T12:00:00Z", "2026-12-10T12:00:00Z"),
            ] {
                for logged in [true, false] {
                    let said = sonnet([3.0, 15.0, 3.75, 0.3], listed_at, other_at, logged);
                    let sentence = if logged { UNLISTED } else { UNLOGGED };
                    if !said.contains("$3.00 in") || !said.contains(sentence) {
                        wrong.push(format!(
                            "listed {listed_at}, unlisted {other_at}, logged {logged}: {said}"
                        ));
                    }
                }
            }
            assert!(wrong.is_empty(), "{wrong:#?}");
        }

        #[test]
        fn real_road_a_listed_price_with_other_numbers_stays() {
            for (listed_at, other_at) in [
                ("2026-12-10T12:00:00Z", "2026-12-11T12:00:00Z"),
                ("2026-12-11T12:00:00Z", "2026-12-10T12:00:00Z"),
            ] {
                for logged in [true, false] {
                    let said = sonnet([3.5, 17.5, 4.0, 0.35], listed_at, other_at, logged);
                    let sentence = if logged { UNLISTED } else { UNLOGGED };
                    assert!(
                        said.contains("$3.50 in") && said.contains(sentence),
                        "listed {listed_at}, unlisted {other_at}, logged {logged}: {said}"
                    );
                }
            }
        }

        fn two_lists(first_at: &str, second_at: &str, range: &str) -> Value {
            let now = instant("2026-12-26T00:00:00Z");
            let cells = [
                long_ago(now),
                used(first_at, ("omp", "openrouter"), "model-nine"),
                used(second_at, ("omp", "poe"), "model-nine"),
            ];
            let (root, engine) = stocked(&cells, now);
            lists(
                root.path(),
                &[
                    ("openrouter", "model-nine", [5.0, 25.0, 6.25, 0.5]),
                    ("poe", "model-nine", [2.0, 10.0, 2.5, 0.2]),
                ],
            );
            let answer = view(&engine, root.path(), &format!("range={range}&tz=UTC"), now);
            answer["activity"]["models"]
                .as_array()
                .expect("models")
                .iter()
                .find(|row| row["model"] == "model-nine")
                .expect("the model")["rates"]["inputPerMillion"]
                .clone()
        }

        #[test]
        fn real_road_the_long_view_and_the_month_show_one_price() {
            let hours = ("2026-12-10T09:00:00Z", "2026-12-10T17:00:00Z");
            assert_eq!(
                two_lists(hours.0, hours.1, "all"),
                two_lists(hours.0, hours.1, "30d")
            );
        }

        #[test]
        fn real_road_two_days_show_one_price() {
            let hours = ("2026-12-10T09:00:00Z", "2026-12-11T17:00:00Z");
            assert_eq!(two_lists(hours.0, hours.1, "all"), json!(2.0));
            assert_eq!(two_lists(hours.0, hours.1, "30d"), json!(2.0));
        }

        #[test]
        fn a_view_kept_open_over_the_change_prices_the_next_hours_anew() {
            let change = instant("2026-12-01T08:00:00Z");
            let cells = [
                used("2026-12-01T07:00:00Z", AGY, "gemini-3.8-flash"),
                used("2026-12-01T08:00:00Z", AGY, "gemini-3.8-flash"),
            ];
            let (root, engine) = stocked(&cells, change + HOUR);
            let _ = root;
            let prices = json!({
                "gemini-3.8-flash\0": {
                    "inputPerMillion": 0.75, "outputPerMillion": 3.75,
                    "cacheCreationPerMillion": 0.0, "cacheReadPerMillion": 0.075,
                    "source": "builtin",
                    "holdsFrom": [{
                        "at": change,
                        "inputPerMillion": 1.5, "outputPerMillion": 7.5,
                        "cacheCreationPerMillion": 0.0, "cacheReadPerMillion": 0.15,
                    }],
                }
            });
            let before = view_at_prices(&engine, "range=7d", "UTC", change - 60_000, &prices);
            let after = view_at_prices(&engine, "range=7d", "UTC", change + HOUR, &prices);
            let rate = |answer: &Value| {
                answer["activity"]["models"][0]["rates"]["inputPerMillion"].clone()
            };
            assert_eq!(rate(&before), json!(0.75));
            assert_eq!(rate(&after), json!(1.5));
            let price = |cell: &Used| {
                if cell.at >= change {
                    [1.5, 7.5, 0.0, 0.15]
                } else {
                    [0.75, 3.75, 0.0, 0.075]
                }
            };
            let mut wrong = Vec::new();
            agrees_with(
                &cells,
                &after,
                "UTC",
                change + HOUR,
                "after the change",
                &mut wrong,
                &price,
            );
            assert!(wrong.is_empty(), "{wrong:#?}");
        }
    }
}

#[cfg(test)]
mod measured {
    use super::*;
    use aac_store::{ops, sampler};

    const MINUTE: i64 = 60_000;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;
    const NOW: i64 = 1_795_176_000_000;

    fn iso(ms: i64) -> String {
        aac_num::ecma::to_iso_string(ms).expect("iso")
    }

    #[allow(clippy::too_many_arguments)]
    fn window(
        key: &str,
        label: &str,
        kind: &str,
        unit: Option<&str>,
        minutes: i64,
        at: i64,
        seed: i64,
        cached: bool,
    ) -> Value {
        let period = minutes * MINUTE;
        let slot = at.div_euclid(period);
        let used = (slot.rem_euclid(100)) as f64 + seed as f64 * 0.25 + 0.5;
        let reset = (slot + 1) * period;
        let mut out = json!({
            "key": key, "label": label, "kind": kind,
            "usedPercent": used, "windowMinutes": minutes,
            "resetAt": iso(reset),
        });
        if let Some(unit) = unit {
            out["unit"] = json!(unit);
            out["used"] = json!(used);
            out["limit"] = json!(100.0);
            out["remaining"] = json!(100.0 - used);
        }
        if cached {
            out["status"] = json!("cached");
            out["sampledAt"] = json!(iso(at - 7 * MINUTE));
        }
        out
    }

    fn row(
        id: &str,
        provider: &str,
        label: &str,
        at: i64,
        seed: i64,
        windows: Vec<Value>,
        cached: bool,
    ) -> Value {
        let sampled = if cached { at - 3 * MINUTE } else { at };
        json!({
            "id": id, "provider": provider, "providerLabel": label,
            "email": format!("{id}@example.test"), "label": id,
            "status": if cached { "cached" } else { "ok" },
            "source": "cli", "host": "ubuntu", "platform": "ubuntu",
            "isActive": seed == 0, "sampledAt": iso(sampled), "fetchedAt": iso(at),
            "windows": windows,
        })
    }

    fn accounts_at(at: i64) -> Vec<Value> {
        let cached = at.div_euclid(HOUR) % 3 == 0;
        let mut out = Vec::new();
        for i in 0..8 {
            let mut windows = vec![
                window(
                    "five_hour",
                    "5-hour limit",
                    "rate_limit",
                    None,
                    300,
                    at,
                    i,
                    cached,
                ),
                window(
                    "seven_day",
                    "Weekly",
                    "rate_limit",
                    None,
                    10080,
                    at,
                    i,
                    cached,
                ),
            ];
            if i % 2 == 0 {
                windows.push(window(
                    "seven_day_opus",
                    "Weekly (Opus)",
                    "rate_limit",
                    None,
                    10080,
                    at,
                    i,
                    cached,
                ));
            } else {
                windows.push(window(
                    "seven_day_sonnet",
                    "Weekly (Sonnet)",
                    "rate_limit",
                    None,
                    10080,
                    at,
                    i,
                    cached,
                ));
            }
            out.push(row(
                &format!("claude-{i}"),
                "claude",
                "Claude",
                at,
                i,
                windows,
                cached,
            ));
        }
        for i in 0..4 {
            let windows = vec![
                window(
                    "five_hour",
                    "5-hour limit",
                    "rate_limit",
                    None,
                    300,
                    at,
                    i,
                    cached,
                ),
                window("weekly", "Weekly", "rate_limit", None, 10080, at, i, cached),
            ];
            out.push(row(
                &format!("codex-{i}"),
                "codex",
                "Codex",
                at,
                i,
                windows,
                cached,
            ));
        }
        for i in 0..3 {
            let windows = vec![
                window(
                    "cli-gemini-weekly",
                    "Gemini CLI weekly",
                    "rate_limit",
                    None,
                    10080,
                    at,
                    i,
                    cached,
                ),
                window(
                    "gemini-weekly",
                    "Gemini weekly",
                    "rate_limit",
                    None,
                    10080,
                    at,
                    i,
                    cached,
                ),
                window(
                    "gemini-five-hour",
                    "Gemini 5-hour",
                    "rate_limit",
                    None,
                    300,
                    at,
                    i,
                    cached,
                ),
                window(
                    "gemini-daily",
                    "Gemini daily",
                    "rate_limit",
                    None,
                    1440,
                    at,
                    i,
                    cached,
                ),
                window(
                    "credits",
                    "Credits",
                    "balance",
                    Some("usd"),
                    43200,
                    at,
                    i,
                    cached,
                ),
            ];
            out.push(row(
                &format!("antigravity-{i}"),
                "antigravity",
                "Antigravity",
                at,
                i,
                windows,
                cached,
            ));
        }
        for i in 0..3 {
            let windows = vec![
                window(
                    "monthly",
                    "Monthly",
                    "rate_limit",
                    None,
                    43200,
                    at,
                    i,
                    cached,
                ),
                window("weekly", "Weekly", "rate_limit", None, 10080, at, i, cached),
                window(
                    "five_hour",
                    "5-hour limit",
                    "rate_limit",
                    None,
                    300,
                    at,
                    i,
                    cached,
                ),
            ];
            out.push(row(
                &format!("opencode-{i}"),
                "opencode-go",
                "OpenCode Go",
                at,
                i,
                windows,
                cached,
            ));
        }
        out
    }

    fn filled(
        name: &str,
        days: i64,
        step: i64,
    ) -> (tempfile::TempDir, std::sync::Arc<aac_store::engine::Engine>) {
        let dir = tempfile::Builder::new()
            .prefix(name)
            .tempdir()
            .expect("temp");
        let engine =
            ops::open_engine(dir.path().to_str().expect("path"), None, None).expect("open");
        let mut at = NOW - days * DAY;
        while at <= NOW {
            sampler::record_sample(&engine, &accounts_at(at), at).expect("record");
            at += step;
        }
        (dir, std::sync::Arc::new(engine))
    }

    fn filled_engine(name: &str) -> (tempfile::TempDir, std::sync::Arc<aac_store::engine::Engine>) {
        filled(name, 8, 5 * MINUTE)
    }

    fn dashboard() -> Value {
        json!({
            "dashboards": [{
                "platform": "mac",
                "dashboard": {
                    "accounts": accounts_at(NOW),
                    "providers": [
                        {"id": "claude", "label": "Claude", "order": 0, "visible": true},
                        {"id": "codex", "label": "Codex", "order": 1, "visible": true},
                        {"id": "antigravity", "label": "Antigravity", "order": 2, "visible": true},
                        {"id": "opencode-go", "label": "OpenCode Go", "order": 3, "visible": true},
                    ],
                    "settings": {},
                }
            }]
        })
    }

    #[test]
    fn typed_and_json_store_reads_answer_the_same_bytes() {
        let (root, engine) = filled("analytics-parity", 3, 10 * MINUTE);
        let root = root.path().to_path_buf();
        let live = crate::analytics_live::Live::default();
        let snapshot = dashboard();
        for (query, now) in [
            ("platform=mac&range=24h&tz=UTC", NOW),
            ("platform=mac&range=7d&tz=UTC", NOW),
            ("platform=mac&range=7d&tz=UTC", NOW + 5 * HOUR),
            ("platform=windows&range=7d&tz=UTC", NOW),
            ("platform=mac&range=7d&provider=claude&tz=UTC", NOW),
            ("platform=mac&range=7d&account=claude-1&tz=UTC", NOW),
        ] {
            let typed = encode(
                compose(
                    std::sync::Arc::clone(&engine),
                    &root,
                    Some(&snapshot),
                    &live,
                    Some(query),
                    now,
                ),
                Some(query),
            )
            .expect("typed answer");
            let reference = encode(
                compose_json(
                    std::sync::Arc::clone(&engine),
                    &root,
                    Some(&snapshot),
                    &live,
                    Some(query),
                    now,
                ),
                Some(query),
            )
            .expect("json answer");
            assert_eq!(typed, reference, "{query} at {now}");
        }
    }

    #[test]
    #[ignore = "measured read; run on a build machine with --release --nocapture"]
    fn measured_seven_day_read() {
        let (root, engine) = filled_engine("analytics-speed");
        let root = root.path().to_path_buf();
        let query = "platform=mac&range=7d&tz=UTC";
        let history_query = json!({
            "fromMs": NOW - 7 * DAY, "toMs": NOW, "nowMs": NOW,
            "thinning": { "kind": "bucket", "bucketMs": 3_600_000u64 },
        });
        let mut store = EngineStore::new(std::sync::Arc::clone(&engine));
        let start = std::time::Instant::now();
        let records = aac_views::analytics_owned::AnalyticsStore::history_records(
            &mut store,
            history_query.clone(),
        )
        .expect("history");
        let history_ms = start.elapsed();
        let start = std::time::Instant::now();
        let typed = aac_views::analytics_owned::AnalyticsStore::history_typed(
            &mut store,
            history_query.clone(),
        )
        .expect("typed history");
        let typed_ms = start.elapsed();
        println!(
            "typed history: {} records, {} windows, {:.1} ms",
            typed.len(),
            typed.iter().map(|row| row.windows.len()).sum::<usize>(),
            typed_ms.as_secs_f64() * 1e3
        );
        println!(
            "history: {} records, {} windows, {:.1} ms",
            records.as_array().map_or(0, Vec::len),
            records
                .as_array()
                .map(|rows| rows
                    .iter()
                    .filter_map(|r| r["windows"].as_array())
                    .map(Vec::len)
                    .sum::<usize>())
                .unwrap_or(0),
            history_ms.as_secs_f64() * 1e3
        );
        let snapshot = dashboard();
        let live = crate::analytics_live::Live::default();
        let mut times = Vec::new();
        let mut digest = String::new();
        for _ in 0..8 {
            let start = std::time::Instant::now();
            let answer = compose(
                std::sync::Arc::clone(&engine),
                &root,
                Some(&snapshot),
                &live,
                Some(query),
                NOW,
            )
            .expect("compose");
            let composed = start.elapsed();
            let start = std::time::Instant::now();
            let (status, bytes) = encode(Ok(answer), Some(query)).expect("encode");
            let encoded = start.elapsed();
            assert_eq!(status, 200);
            digest = aac_core::sha256_hex(&bytes);
            times.push((
                composed.as_secs_f64() * 1e3,
                encoded.as_secs_f64() * 1e3,
                bytes.len(),
            ));
            println!(
                "read: {:.1} ms compose, {:.1} ms encode, {} bytes, sha256 {}",
                times.last().expect("read").0,
                times.last().expect("read").1,
                times.last().expect("read").2,
                digest
            );
        }
        let mut composed: Vec<f64> = times.iter().map(|t| t.0).collect();
        composed.sort_by(|a, b| a.partial_cmp(b).expect("order"));
        println!(
            "compose median {:.1} ms, min {:.1}, max {:.1}; sha256 {}",
            composed[composed.len() / 2],
            composed[0],
            composed[composed.len() - 1],
            digest
        );
    }
}
