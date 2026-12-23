//! Dashboard snapshot publication shared by Accounts, Home, the usage hub and store sampling.
pub(crate) mod api_credits;
pub(crate) mod contract;
pub mod coordinator;
pub(crate) mod cursor;
pub(crate) mod cursor_billing;
pub mod dashboard;
pub mod failover;
pub mod producer;
pub mod provider_caches;
mod rows;
pub mod sampler;
pub mod sources;

use crate::feed::{Feeds, Generation, HOME_DASHBOARD};
use aac_views::decline::Decline;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};

/// The dashboard's desktop selector. It names the view, even when a reading came from another host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Desktop {
    /// The Mac dashboard and tray.
    Mac,
    /// The Windows dashboard and tray.
    Windows,
}

impl Desktop {
    fn word(self) -> &'static str {
        match self {
            Self::Mac => "mac",
            Self::Windows => "windows",
        }
    }

    /// The selector a dashboard query names; the renderer's default is the Mac view.
    pub fn from_query(uri: &axum::http::Uri) -> Self {
        let platform = uri.query().and_then(|query| {
            url::form_urlencoded::parse(query.as_bytes())
                .find(|(key, _)| key == "platform")
                .map(|(_, value)| value.into_owned())
        });
        match platform.as_deref() {
            Some("windows") => Self::Windows,
            _ => Self::Mac,
        }
    }
}

/// Where the readings of one published dashboard come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Showing {
    /// The disk, before anyone was asked.
    Saved,
    /// A completed collection.
    Live,
}

/// The exact same immutable dashboard generations the private Home and Accounts routes render.
/// Standalone producers publish a complete public dashboard DTO for each selector and transport.
#[derive(Clone)]
pub struct AccountUsageCache {
    pub(crate) feeds: Feeds,
    refresh: Arc<tokio::sync::Notify>,
    last_refresh: Arc<std::sync::atomic::AtomicU64>,
    published: Arc<tokio::sync::Notify>,
    live: Arc<Mutex<HashSet<String>>>,
    replaced: Arc<Mutex<HashMap<String, Arc<Generation>>>>,
}

/// The published dashboards that hold a completed collection. Whatever records a reading as
/// new takes this, so a view of saved readings cannot reach it.
#[derive(Clone, Copy)]
pub struct LiveReadings<'a> {
    cache: &'a AccountUsageCache,
}

pub(crate) struct LiveSnapshot(Value);

impl LiveSnapshot {
    pub(crate) fn from_feed(snapshot: Value) -> Self {
        Self(snapshot)
    }

    pub(crate) fn value(&self) -> &Value {
        &self.0
    }
}

impl Default for AccountUsageCache {
    fn default() -> Self {
        Self {
            feeds: Feeds::new(),
            refresh: Arc::default(),
            last_refresh: Arc::default(),
            published: Arc::default(),
            live: Arc::default(),
            replaced: Arc::default(),
        }
    }
}

impl AccountUsageCache {
    /// Publish one dashboard. Generation IDs must increase per selector, and a late generation
    /// cannot replace a more recent one. Date epochs and sort ranks use the existing Home contract.
    pub fn publish(
        &self,
        desktop: Desktop,
        secure: bool,
        generation: u64,
        dashboard: Value,
        facts: Value,
        showing: Showing,
    ) -> Result<bool, Decline> {
        let held = self.put(desktop, secure, generation, dashboard, facts)?;
        if held && showing == Showing::Live {
            self.live_sources().insert(source(desktop.word(), secure));
        }
        Ok(held)
    }

    fn live_sources(&self) -> std::sync::MutexGuard<'_, HashSet<String>> {
        self.live
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The readings of a completed collection. None while only saved readings are shown.
    pub fn live(&self) -> Option<LiveReadings<'_>> {
        (!self.live_sources().is_empty()).then_some(LiveReadings { cache: self })
    }

    fn put(
        &self,
        desktop: Desktop,
        secure: bool,
        generation: u64,
        mut dashboard: Value,
        facts: Value,
    ) -> Result<bool, Decline> {
        let row = dashboard.as_object_mut().ok_or(Decline::Shape)?;
        if row.get("schemaVersion") != Some(&json!(1))
            || !row.get("accounts").is_some_and(Value::is_array)
            || !row.get("updatedAt").is_some_and(Value::is_string)
        {
            return Err(Decline::Shape);
        }
        row.insert("updatedAt".into(), json!(""));
        let generation = generation.to_string();
        let source = source(desktop.word(), secure);
        let body = aac_views::js_json::write(&json!({
            "generation": generation,
            "data": dashboard,
            "facts": facts,
        }));
        let before = self.feeds.latest(&source).ok();
        let held = self.feeds.put_dashboard(&source, &body)?;
        let accepted = held["generation"] == generation;
        if accepted && let Some(before) = before.filter(|before| before.id != generation) {
            self.replaced_generations().insert(source, before);
        }
        self.published.notify_waiters();
        Ok(accepted)
    }

    fn replaced_generations(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Generation>>> {
        self.replaced
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn dashboard_at(
        &self,
        desktop: Desktop,
        secure: bool,
        updated_at: &str,
        now: i64,
    ) -> Option<Value> {
        let source = source(desktop.word(), secure);
        let shown = |generation: &Arc<Generation>| {
            updated(generation).is_some_and(|stamp| stamp == updated_at)
        };
        let latest = self.feeds.latest(&source).ok()?;
        let bytes = if shown(&latest) {
            prepared(&self.feeds, &source, &latest)
                .ok()?
                .render(updated_at, now)
        } else {
            let before = self
                .replaced_generations()
                .get(&source)
                .filter(|before| shown(before))
                .cloned()?;
            aac_views::home::fed::prepare_dashboard(
                before.payload_text()?.as_bytes(),
                before.facts_payload_text()?.as_bytes(),
            )
            .ok()?
            .render(updated_at, now)
        };
        serde_json::from_slice(&bytes).ok()
    }

    /// Wait, bounded, for a selector's first generation. A reader that comes before the first
    /// publication after a start gets that one instead of an error. Every waiting reader wakes.
    pub async fn await_generation(
        &self,
        desktop: Desktop,
        secure: bool,
        timeout: std::time::Duration,
    ) -> bool {
        let source = source(desktop.word(), secure);
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let wait = self.published.notified();
            if self.feeds.latest(&source).is_ok() {
                return true;
            }
            tokio::select! {
                _ = wait => {}
                _ = tokio::time::sleep_until(deadline) => {
                    return self.feeds.latest(&source).is_ok();
                }
            }
        }
    }

    /// Ask the native sampler to start a fresh generation, with the dashboard's
    /// five-second debounce. Provider cooldowns still apply.
    pub fn request_refresh(&self) -> bool {
        use std::sync::atomic::Ordering;
        let Ok(now) = aac_core::UtcMs::now() else {
            return false;
        };
        let now = now.get();
        if self
            .last_refresh
            .try_update(Ordering::AcqRel, Ordering::Acquire, |last| {
                (now.saturating_sub(last) >= 5000).then_some(now)
            })
            .is_err()
        {
            return false;
        }
        self.refresh.notify_one();
        true
    }

    /// Replace one account row inside the latest held generation for a selector
    /// (a per-account Re-check), keeping every unrelated row of a concurrently
    /// published generation. The stored visibility settings redecorate the row
    /// and the Home facts are rebuilt from the final rows, so the patched
    /// generation is byte-equivalent to a full pass that collected this row.
    /// A selector without a held generation, or one that does not list the id,
    /// keeps its generation unchanged, like the TS row replacement.
    pub fn replace_row(
        &self,
        desktop: Desktop,
        secure: bool,
        id: &str,
        row: Value,
        lifecycle: &dashboard::Lifecycle,
    ) -> Result<bool, Decline> {
        let word = desktop.word();
        let held = match self.feeds.latest(&source(word, secure)) {
            Ok(held) => held,
            Err(Decline::Stale) => return Ok(false),
            Err(reason) => return Err(reason),
        };
        let payload = held.payload_text().ok_or(Decline::Shape)?;
        let mut dashboard: Value = serde_json::from_str(&payload).map_err(|_| Decline::Shape)?;
        let settings = dashboard["settings"].clone();
        let accounts = dashboard["accounts"].as_array_mut().ok_or(Decline::Shape)?;
        let replaced = accounts.iter_mut().find(|row| row["id"] == id);
        let Some(target) = replaced else {
            return Ok(false);
        };
        *target = dashboard::decorate(row, &settings, lifecycle)?;
        let accounts = dashboard["accounts"].as_array().ok_or(Decline::Shape)?;
        let signins = dashboard.get("claudeSignIns");
        let facts = dashboard::facts(accounts, signins)?;
        let Ok(now) = aac_core::UtcMs::now() else {
            return Err(Decline::Date);
        };
        let generation = held
            .id
            .parse::<u64>()
            .map_or(now.get(), |held| held.saturating_add(1))
            .max(now.get());
        self.put(desktop, secure, generation, dashboard, facts)
    }

    /// Show a saved name and owner email at once: patch the display fields of the row
    /// the held generations already carry, for every selector, and republish each one.
    /// A full pass reads the same registry, so a patched generation names the account as
    /// it was just saved instead of waiting for that pass. `label` and `owner_email` are
    /// the route's change: `None` leaves the field alone, `Some(None)` clears it.
    pub fn rename(
        &self,
        id: &str,
        label: Option<Option<&str>>,
        owner_email: Option<Option<&str>>,
    ) -> Result<bool, Decline> {
        let mut patched = false;
        for desktop in [Desktop::Mac, Desktop::Windows] {
            for secure in [false, true] {
                patched |= self.rename_in(desktop, secure, id, label, owner_email)?;
            }
        }
        Ok(patched)
    }

    fn rename_in(
        &self,
        desktop: Desktop,
        secure: bool,
        id: &str,
        label: Option<Option<&str>>,
        owner_email: Option<Option<&str>>,
    ) -> Result<bool, Decline> {
        self.patch_rows(desktop, secure, |accounts| {
            let Some(row) = accounts
                .iter_mut()
                .find(|row| row["id"] == id)
                .filter(|row| row.is_object())
            else {
                return false;
            };
            if let Some(label) = label {
                let name = label
                    .map(str::to_owned)
                    .or_else(|| {
                        row["email"]
                            .as_str()
                            .filter(|email| !email.is_empty())
                            .map(str::to_owned)
                    })
                    .or_else(|| row["providerLabel"].as_str().map(str::to_owned))
                    .unwrap_or_else(|| id.to_owned());
                row["label"] = json!(name);
            }
            match owner_email {
                Some(Some(email)) if row["email"].as_str().is_none_or(str::is_empty) => {
                    row["ownerEmail"] = json!(email);
                }
                Some(_) => {
                    row.as_object_mut().map(|row| row.remove("ownerEmail"));
                }
                None => {}
            }
            true
        })
    }

    pub(crate) fn first_read_failed(&self) -> bool {
        let mut patched = false;
        for desktop in [Desktop::Mac, Desktop::Windows] {
            for secure in [false, true] {
                patched |= self
                    .patch_rows(desktop, secure, |accounts| {
                        accounts
                            .iter_mut()
                            .filter_map(|row| {
                                producer::reading::first_read_failed(row).then_some(())
                            })
                            .count()
                            > 0
                    })
                    .unwrap_or(false);
            }
        }
        patched
    }

    fn patch_rows(
        &self,
        desktop: Desktop,
        secure: bool,
        patch: impl FnOnce(&mut Vec<Value>) -> bool,
    ) -> Result<bool, Decline> {
        let held = match self.feeds.latest(&source(desktop.word(), secure)) {
            Ok(held) => held,
            Err(Decline::Stale) => return Ok(false),
            Err(reason) => return Err(reason),
        };
        let payload = held.payload_text().ok_or(Decline::Shape)?;
        let mut dashboard: Value = serde_json::from_str(&payload).map_err(|_| Decline::Shape)?;
        let accounts = dashboard["accounts"].as_array_mut().ok_or(Decline::Shape)?;
        if !patch(accounts) {
            return Ok(false);
        }
        let accounts = dashboard["accounts"].as_array().ok_or(Decline::Shape)?;
        let signins = dashboard.get("claudeSignIns");
        let facts = dashboard::facts(accounts, signins)?;
        let Ok(now) = aac_core::UtcMs::now() else {
            return Err(Decline::Date);
        };
        let generation = held
            .id
            .parse::<u64>()
            .map_or(now.get(), |held| held.saturating_add(1))
            .max(now.get());
        self.put(desktop, secure, generation, dashboard, facts)
    }

    /// Generation to send to the private Home renderer. Both listeners share
    /// the same cache, so this needs no intermediate TypeScript feed.
    pub fn generation(&self, desktop: Desktop, secure: bool) -> Option<String> {
        Some(
            self.feeds
                .latest(&source(desktop.word(), secure))
                .ok()?
                .id
                .clone(),
        )
    }

    /// Render the latest prepared dashboard. A missing selector declines so the caller can
    /// keep serving its existing source while the first collection is pending.
    pub fn render(
        &self,
        desktop: Desktop,
        secure: bool,
        updated_at: &str,
        now: i64,
    ) -> Result<Vec<u8>, Decline> {
        let source = source(desktop.word(), secure);
        let generation = self.feeds.latest(&source)?;
        Ok(prepared(&self.feeds, &source, &generation)?.render(updated_at, now))
    }

    /// Cache-only dashboards in Mac then Windows order for the hub. The transport-neutral
    /// publications never offer secure sign-in actions to a different consumer.
    pub fn hub_dashboards(&self, updated_at: &str, now: i64) -> Vec<Value> {
        self.rendered(updated_at, now, |_| true)
            .into_iter()
            .map(|(_, dashboard)| dashboard)
            .collect()
    }

    fn rendered(
        &self,
        updated_at: &str,
        now: i64,
        wanted: impl Fn(&str) -> bool,
    ) -> Vec<(Desktop, Value)> {
        [Desktop::Mac, Desktop::Windows]
            .into_iter()
            .filter_map(|desktop| {
                let source = source(desktop.word(), false);
                if !wanted(&source) {
                    return None;
                }
                let generation = self.feeds.latest(&source).ok()?;
                let bytes = prepared_batch(&self.feeds, &source, &generation)
                    .ok()?
                    .render(updated_at, now);
                Some((desktop, serde_json::from_slice(&bytes).ok()?))
            })
            .collect()
    }

    pub(crate) fn snapshot(&self, updated_at: &str, now: i64) -> Option<Value> {
        labeled(self.rendered(updated_at, now, |_| true))
    }

    /// The unique accounts shown now, from saved or live readings.
    pub fn merged_accounts(&self, updated_at: &str, now: i64) -> Result<Vec<Value>, Decline> {
        merged(self.hub_dashboards(updated_at, now))
    }
}

fn labeled(dashboards: Vec<(Desktop, Value)>) -> Option<Value> {
    let dashboards: Vec<Value> = dashboards
        .into_iter()
        .map(|(desktop, dashboard)| json!({ "platform": desktop.word(), "dashboard": dashboard }))
        .collect();
    (!dashboards.is_empty()).then(|| json!({ "dashboards": dashboards }))
}

/// Choose the same unique accounts as the TS sampler: available wins, then the newer
/// `sampledAt`/`fetchedAt`, in first-seen order.
fn merged(dashboards: Vec<Value>) -> Result<Vec<Value>, Decline> {
    let mut indices = HashMap::new();
    let mut rows: Vec<(Value, Option<i64>, bool)> = Vec::new();
    for dashboard in dashboards {
        let Some(accounts) = dashboard["accounts"].as_array() else {
            return Err(Decline::Shape);
        };
        for account in accounts {
            let key = crate::dashboard_observations::identity(account)?;
            let measured = account["sampledAt"]
                .as_str()
                .or_else(|| account["fetchedAt"].as_str());
            let measured = measured
                .map(aac_views::js::parse_date)
                .transpose()
                .map_err(|_| Decline::Date)?
                .flatten();
            let available = account["status"] == "ok" || account["status"] == "cached";
            match indices.entry(key) {
                std::collections::hash_map::Entry::Vacant(slot) => {
                    slot.insert(rows.len());
                    rows.push((account.clone(), measured, available));
                }
                std::collections::hash_map::Entry::Occupied(slot) => {
                    let prior = &mut rows[*slot.get()];
                    if (available && !prior.2)
                        || (available == prior.2 && measured.is_some() && measured >= prior.1)
                    {
                        *prior = (account.clone(), measured, available);
                    }
                }
            }
        }
    }
    Ok(rows.into_iter().map(|row| row.0).collect())
}

impl LiveReadings<'_> {
    fn rendered(&self, updated_at: &str, now: i64) -> Vec<(Desktop, Value)> {
        let live = self.cache.live_sources().clone();
        self.cache
            .rendered(updated_at, now, |source| live.contains(source))
    }

    pub(crate) fn snapshot(&self, updated_at: &str, now: i64) -> Option<LiveSnapshot> {
        labeled(self.rendered(updated_at, now)).map(LiveSnapshot)
    }

    /// The unique accounts of the live dashboards.
    pub fn merged_accounts(&self, updated_at: &str, now: i64) -> Result<Vec<Value>, Decline> {
        merged(
            self.rendered(updated_at, now)
                .into_iter()
                .map(|(_, dashboard)| dashboard)
                .collect(),
        )
    }

    /// The unique accounts as store observations (before projecting them).
    pub fn store_observations(
        &self,
        updated_at: &str,
        now: i64,
        cutoff: i64,
    ) -> Result<Vec<aac_store::usage::Sampled>, Decline> {
        let rows = self.merged_accounts(updated_at, now)?;
        crate::dashboard_observations::observations(&rows, now, cutoff)
    }
}

pub(crate) fn source(platform: &str, secure: bool) -> String {
    format!("{HOME_DASHBOARD}{platform}-{}", u8::from(secure))
}

pub(crate) fn updated(generation: &Generation) -> Option<String> {
    aac_num::ecma::to_iso_string(generation.id.parse::<i64>().ok()? / 1000)
}

pub(crate) fn prepared(
    feeds: &Feeds,
    source: &str,
    generation: &Arc<Generation>,
) -> Result<Arc<aac_views::home::fed::Dashboard>, Decline> {
    feeds.dashboard(source, &generation.id)
}

pub(crate) fn prepared_batch(
    feeds: &Feeds,
    source: &str,
    generation: &Arc<Generation>,
) -> Result<Arc<aac_views::home::fed::Dashboard>, Decline> {
    feeds.dashboard_batch(source, &generation.id)
}

#[cfg(test)]
mod tests {
    use super::*;
    const TS: i64 = 1_767_225_600_000;
    const ISO: &str = "2026-01-01T00:00:00.000Z";

    fn row(status: &str, source: &str, pct: u32) -> Value {
        json!({
            "id": "codex:fixture", "provider": "codex", "email": "User@example.test",
            "source": source, "platform": "mac", "host": "alexis",
            "plan": "pro", "status": status, "isActive": true, "sampledAt": ISO,
            "windows": [{
                "key":"five_hour", "kind":"rate_limit", "label":"Five hours", "unit":"tokens",
                "usedPercent":pct, "resetAt": ISO, "poolId":"pool:fixture",
                "poolIdSource":"provider-id", "poolLabel":" Example pool ",
                "modelIds":["gpt-5", "https://fixture.invalid", "sk-fixture"]
            }]
        })
    }

    fn dashboard(account: Value) -> Value {
        json!({"schemaVersion":1, "updatedAt":ISO, "accounts":[account]})
    }

    fn facts() -> Value {
        json!({"order":{}, "epochs":{ISO: TS}})
    }

    #[test]
    fn latest_snapshot_keeps_the_transport_scope_and_store_prefers_usable_desktop_quota() {
        let cache = AccountUsageCache::default();
        let publish = |desktop, secure, generation, row| {
            cache
                .publish(
                    desktop,
                    secure,
                    generation,
                    dashboard(row),
                    facts(),
                    Showing::Live,
                )
                .expect("fixture dashboard")
        };
        assert!(publish(
            Desktop::Mac,
            false,
            2,
            row("ok", "Fixture Mac", 25)
        ));
        assert!(!publish(Desktop::Mac, false, 1, row("ok", "Old Mac", 33)));
        assert!(publish(Desktop::Mac, true, 3, row("ok", "Secure Mac", 30)));
        assert!(publish(
            Desktop::Windows,
            false,
            3,
            row("unavailable", "Fixture Windows", 75)
        ));

        let pair = cache.hub_dashboards(ISO, TS);
        assert_eq!(pair.len(), 2);
        assert_eq!(pair[0]["accounts"][0]["source"], "Fixture Mac");
        assert_eq!(pair[1]["accounts"][0]["source"], "Fixture Windows");
        let observations = cache
            .live()
            .expect("live readings")
            .store_observations(ISO, TS, TS - 1000)
            .expect("observations");
        assert_eq!(observations.len(), 1);
        let observation = &observations[0];
        assert_eq!(observation.account.source, "Fixture Mac");
        assert_eq!(observation.account.platform, "windows");
        assert_eq!(observation.sampled_at_ms, TS);
        assert_eq!(observation.windows[0].used_pct, Some(25.0));
        assert_eq!(
            observation.windows[0].identity,
            r#"["five_hour","rate_limit","tokens","pool:fixture"]"#
        );
        assert_eq!(
            observation.windows[0].pool_label.as_deref(),
            Some("Example pool")
        );
        assert_eq!(observation.windows[0].model_ids, Some(vec!["gpt-5".into()]));
    }

    #[test]
    fn a_saved_name_patches_the_held_generations_without_a_collect() {
        let cache = AccountUsageCache::default();
        let rows = vec![
            row("ok", "Fixture Mac", 25),
            json!({"id":"zai:usage","provider":"zai","providerLabel":"Z.ai","label":"Z.ai",
                "email":null,"platform":"ubuntu","source":"fixture","status":"ok",
                "sampledAt":ISO,"windows":[]}),
        ];
        for desktop in [Desktop::Mac, Desktop::Windows] {
            for secure in [false, true] {
                cache
                    .publish(
                        desktop,
                        secure,
                        10,
                        json!({"schemaVersion":1, "updatedAt":ISO, "accounts":rows.clone()}),
                        facts(),
                        Showing::Live,
                    )
                    .expect("fixture dashboard");
            }
        }
        let held = |desktop: Desktop, secure: bool| -> Value {
            let bytes = cache.render(desktop, secure, ISO, TS).expect("rendered");
            serde_json::from_slice(&bytes).expect("dashboard")
        };
        let account = |desktop: Desktop, secure: bool, id: &str| -> Value {
            held(desktop, secure)["accounts"]
                .as_array()
                .and_then(|accounts| accounts.iter().find(|row| row["id"] == id))
                .cloned()
                .expect("a held row")
        };
        assert_eq!(account(Desktop::Mac, false, "zai:usage")["label"], "Z.ai");

        assert_eq!(
            cache.rename(
                "zai:usage",
                Some(Some("Work")),
                Some(Some("me@example.test"))
            ),
            Ok(true)
        );
        let saved = account(Desktop::Windows, true, "zai:usage");
        assert_eq!(
            (saved["label"].as_str(), saved["ownerEmail"].as_str()),
            (Some("Work"), Some("me@example.test"))
        );
        assert!(
            cache
                .generation(Desktop::Mac, false)
                .and_then(|id| id.parse::<u64>().ok())
                .is_some_and(|id| id > 10)
        );
        assert_eq!(
            cache.rename("codex:fixture", None, Some(Some("me@example.test"))),
            Ok(true)
        );
        let fixture = account(Desktop::Mac, false, "codex:fixture");
        assert_eq!(fixture["email"], "User@example.test");
        assert!(fixture.get("ownerEmail").is_none());
        assert_eq!(cache.rename("zai:usage", Some(None), Some(None)), Ok(true));
        let cleared = account(Desktop::Mac, false, "zai:usage");
        assert!(cleared.get("ownerEmail").is_none());
        assert_eq!(cleared["label"], "Z.ai");
        assert_eq!(
            cache.rename("codex:unknown", Some(Some("X")), None),
            Ok(false)
        );
        assert_eq!(
            AccountUsageCache::default().rename("codex:fixture", Some(Some("X")), None),
            Ok(false)
        );
    }

    #[test]
    fn saved_readings_are_shown_but_never_reach_a_recorder() {
        const LATER: u64 = 1 << 52;
        let cache = AccountUsageCache::default();
        let publish = |desktop, generation, showing| {
            cache
                .publish(
                    desktop,
                    false,
                    generation,
                    dashboard(row("cached", "saved", 25)),
                    facts(),
                    showing,
                )
                .expect("fixture dashboard")
        };
        assert!(cache.live().is_none(), "nothing is published yet");
        assert!(publish(Desktop::Mac, 1, Showing::Saved));
        assert!(publish(Desktop::Windows, 1, Showing::Saved));
        assert_eq!(cache.hub_dashboards(ISO, TS).len(), 2, "both are shown");
        assert!(cache.live().is_none(), "a saved view is not a collection");
        assert_eq!(
            cache.rename("codex:fixture", Some(Some("Work")), None),
            Ok(true)
        );
        assert!(cache.live().is_none(), "a new name reads nothing");
        assert!(crate::analytics_route::snapshot(&cache, TS).is_some());
        assert!(crate::analytics_route::live_snapshot(&cache, TS).is_none());

        assert!(publish(Desktop::Mac, LATER, Showing::Live));
        let recorded = |cache: &AccountUsageCache| {
            crate::analytics_route::live_snapshot(cache, TS)
                .and_then(|live| live.value()["dashboards"].as_array().map(Vec::len))
        };
        assert_eq!(recorded(&cache), Some(1), "only what was collected");
        assert!(publish(Desktop::Windows, LATER, Showing::Live));
        assert_eq!(recorded(&cache), Some(2));
    }

    #[test]
    fn a_page_can_open_the_details_of_the_dashboard_it_was_just_given() {
        let cache = AccountUsageCache::default();
        let start = 1_795_280_400_000_u64;
        let at = |step: u64| {
            aac_num::ecma::to_iso_string((start + step * 1000) as i64).expect("fixture time")
        };
        let publish = |step: u64, showing| {
            cache
                .publish(
                    Desktop::Mac,
                    false,
                    (start + step * 1000) * 1000,
                    dashboard(row("cached", &format!("step {step}"), 25)),
                    facts(),
                    showing,
                )
                .expect("fixture dashboard")
        };
        let source = |stamp: &str| {
            cache
                .dashboard_at(Desktop::Mac, false, stamp, TS)
                .map(|shown| {
                    assert_eq!(shown["updatedAt"], stamp, "{shown}");
                    shown["accounts"][0]["source"].clone()
                })
        };
        assert!(publish(1, Showing::Saved));
        assert_eq!(source(&at(1)), Some(json!("step 1")));
        assert!(publish(2, Showing::Live));
        assert_eq!(source(&at(1)), Some(json!("step 1")), "the page's own view");
        assert_eq!(source(&at(2)), Some(json!("step 2")));
        assert!(publish(3, Showing::Live));
        assert_eq!(source(&at(1)), None, "only the replaced one is kept");
        assert_eq!(source(&at(2)), Some(json!("step 2")));
        assert_eq!(source("stale"), None);
        assert_eq!(
            cache.dashboard_at(Desktop::Windows, false, &at(2), TS),
            None
        );
    }
}
