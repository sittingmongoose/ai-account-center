//! R5/A2 live: the native Analytics read. The public front door forwards the admitted query; the
//! service builds the whole owned envelope itself — the platform's dashboard from the same
//! generation Accounts and Home render, the activity collector's live flag, the display zone's
//! offsets from the host zoneinfo, the pricing facts over the store dictionary and the provider
//! table — then composes through [`aac_views::analytics_owned::compose_native`]. Every input is an
//! existing owner's answer. `analytics_saved` caches final response bytes around this composition.
use aac_store::engine::Engine;
use aac_views::decline::Decline;
use serde_json::{Map, Value, json};
use std::path::Path;
use std::sync::Arc;

/// The display zone's default when no preference is saved (`DEFAULT_DASHBOARD_TIME_ZONE`).
const DEFAULT_ZONE: &str = "America/New_York";
const DAY_MS: f64 = 86_400_000.0;
const RETAINED_MS: f64 = 31.0 * DAY_MS;

/// The free answer: the whole body, or a named decline.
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

/// One parsed route query with the service defaults, in the route's own object order.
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

/// The saved display zone (`readDashboardPreferences(scope).timeZone`), default America/New_York.
/// Read through the registry row, the one dashboard-preferences file; a pending transaction
/// leaves the last committed value in force, as the TS reader's refusal does.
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

/// `rustAnalyticsOwnedDashboard`: the dashboard's accounts as ordered entry lists.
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

/// The platform a fed dashboard entry names, when it carries the newer labeled form.
fn platform_label(entry: &Value) -> Option<&str> {
    entry.get("platform").and_then(Value::as_str)
}

/// The platform's dashboard from the fed document (`analytics-dashboard`), when the host has one.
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

/// IANA admission and case normalization use the same table as dashboard preferences.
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

/// The native Analytics answer for one admitted query.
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

/// The parity reference: the same answer read through the store's JSON history. Used by the
/// typed pipeline's byte-parity test and nowhere on a route.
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

/// The hosted Engine as the owned composition's store reads: the one writer's own method contract.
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
    /// The same records as typed rows: the store's visitor builds them in `windowJson`'s shape
    /// without a JSON tree, and they are ordered by sample time exactly as `historyRecords` sorts.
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
}

/// The measured seven-day read on a synthetic store shaped like the live one (18 accounts,
/// ~90 windows, a week of hourly-changing samples): quota records, the route's composition and
/// the encoded bytes. Ignored by default; run on a build machine with
/// `cargo test --release -p aac-http --lib measured_seven_day -- --ignored --nocapture`.
#[cfg(test)]
mod measured {
    use super::*;
    use aac_store::{ops, sampler};

    const MINUTE: i64 = 60_000;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;
    /// 2026-11-20T12:00:00Z.
    const NOW: i64 = 1_795_176_000_000;

    fn iso(ms: i64) -> String {
        aac_num::ecma::to_iso_string(ms).expect("iso")
    }

    /// One window, changing once an hour and resetting at its period's next boundary. A cached
    /// window keeps a seven-minute-old sample time, as a stalled provider row does.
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

    /// The inventory at `at`: claude (two shared limits plus two pooled weekly ones), codex,
    /// antigravity (five windows) and opencode-go — 18 accounts, 56 windows.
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

    /// The typed pipeline against the JSON composer on a real fixture store, byte for byte.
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
