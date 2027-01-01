//! Dashboard snapshot publication shared by Accounts, Home, the usage hub and store sampling.
pub(crate) mod api_credits;
pub(crate) mod banked;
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
use std::{collections::HashMap, sync::Arc};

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

/// The exact same immutable dashboard generations the private Home and Accounts routes render.
/// Standalone producers publish a complete public dashboard DTO for each selector and transport.
#[derive(Clone)]
pub struct AccountUsageCache {
    pub(crate) feeds: Feeds,
    refresh: Arc<tokio::sync::Notify>,
    last_refresh: Arc<std::sync::atomic::AtomicU64>,
    published: Arc<tokio::sync::Notify>,
}

impl Default for AccountUsageCache {
    fn default() -> Self {
        Self {
            feeds: Feeds::new(),
            refresh: Arc::default(),
            last_refresh: Arc::default(),
            published: Arc::default(),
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
        let held = self.feeds.put_dashboard(&source, &body)?;
        self.published.notify_one();
        Ok(held["generation"] == generation)
    }

    /// Wait, bounded, for a selector's first generation after a refresh request. A cold
    /// reader asks for one so the Accounts page does not answer before the first pass.
    pub async fn await_generation(
        &self,
        desktop: Desktop,
        secure: bool,
        timeout: std::time::Duration,
    ) -> bool {
        let source = source(desktop.word(), secure);
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if self.feeds.latest(&source).is_ok() {
                return true;
            }
            let wait = self.published.notified();
            tokio::pin!(wait);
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
        self.publish(desktop, secure, generation, dashboard, facts)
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
        let held = match self.feeds.latest(&source(desktop.word(), secure)) {
            Ok(held) => held,
            Err(Decline::Stale) => return Ok(false),
            Err(reason) => return Err(reason),
        };
        let payload = held.payload_text().ok_or(Decline::Shape)?;
        let mut dashboard: Value = serde_json::from_str(&payload).map_err(|_| Decline::Shape)?;
        let accounts = dashboard["accounts"].as_array_mut().ok_or(Decline::Shape)?;
        let Some(row) = accounts.iter_mut().find(|row| row["id"] == id) else {
            return Ok(false);
        };
        if !row.is_object() {
            return Ok(false);
        }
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
        if let Some(email) = owner_email {
            match email {
                Some(email) if row["email"].as_str().is_none_or(str::is_empty) => {
                    row["ownerEmail"] = json!(email);
                }
                _ => {
                    row.as_object_mut()
                        .ok_or(Decline::Shape)?
                        .remove("ownerEmail");
                }
            }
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
        self.publish(desktop, secure, generation, dashboard, facts)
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
        [Desktop::Mac, Desktop::Windows]
            .into_iter()
            .filter_map(|desktop| {
                let source = source(desktop.word(), false);
                let generation = self.feeds.latest(&source).ok()?;
                let bytes = prepared_batch(&self.feeds, &source, &generation)
                    .ok()?
                    .render(updated_at, now);
                serde_json::from_slice(&bytes).ok()
            })
            .collect()
    }

    /// The same generation named by platform, for the Analytics read's dashboard input.
    pub fn labeled_dashboards(&self, updated_at: &str, now: i64) -> Vec<Value> {
        [Desktop::Mac, Desktop::Windows]
            .into_iter()
            .filter_map(|desktop| {
                let source = source(desktop.word(), false);
                let generation = self.feeds.latest(&source).ok()?;
                let bytes = prepared_batch(&self.feeds, &source, &generation)
                    .ok()?
                    .render(updated_at, now);
                let dashboard = serde_json::from_slice::<Value>(&bytes).ok()?;
                Some(json!({ "platform": desktop.word(), "dashboard": dashboard }))
            })
            .collect()
    }

    /// Choose the same unique accounts as the TS sampler: available wins, then the newer
    /// `sampledAt`/`fetchedAt`, in first-seen order.
    pub fn merged_accounts(&self, updated_at: &str, now: i64) -> Result<Vec<Value>, Decline> {
        let dashboards = self.hub_dashboards(updated_at, now);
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

pub(crate) fn prepared(
    feeds: &Feeds,
    source: &str,
    generation: &Arc<Generation>,
) -> Result<Arc<aac_views::home::fed::Dashboard>, Decline> {
    feeds.dashboard_of(source, generation, true)
}

pub(crate) fn prepared_batch(
    feeds: &Feeds,
    source: &str,
    generation: &Arc<Generation>,
) -> Result<Arc<aac_views::home::fed::Dashboard>, Decline> {
    feeds.dashboard_of(source, generation, false)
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
                .publish(desktop, secure, generation, dashboard(row), facts())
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
    fn cached_row_outranks_a_newer_unavailable_row_until_a_fresh_ok_row_arrives() {
        const SAVED: &str = "2025-12-31T00:00:00.000Z";
        let facts = json!({"order":{}, "epochs":{ISO: TS, SAVED: TS - 86_400_000}});
        for (held, held_name, other, other_name) in [
            (Desktop::Windows, "Windows", Desktop::Mac, "Mac"),
            (Desktop::Mac, "Mac", Desktop::Windows, "Windows"),
        ] {
            let cache = AccountUsageCache::default();
            let held_source = format!("Verified quota on {held_name}");
            let fresh_source = format!("Verified quota on {other_name}");
            let mut cached = row("cached", &held_source, 42);
            cached["sampledAt"] = json!(SAVED);
            cached["fetchedAt"] = json!(SAVED);
            let mut unavailable = row("unavailable", &format!("Claude desktop on {other_name}"), 0);
            unavailable["sampledAt"] = Value::Null;
            unavailable["fetchedAt"] = json!(ISO);
            unavailable["windows"] = json!([]);
            let fresh = row("ok", &fresh_source, 55);
            let publish = |desktop, generation, value: &Value| {
                cache
                    .publish(
                        desktop,
                        false,
                        generation,
                        dashboard(value.clone()),
                        facts.clone(),
                    )
                    .expect("fixture dashboard")
            };
            let winner = || {
                let merged = cache.merged_accounts(ISO, TS).expect("merged");
                assert_eq!(merged.len(), 1, "{merged:?}");
                merged[0].clone()
            };

            assert!(publish(other, 2, &unavailable));
            assert!(publish(held, 3, &cached));
            assert!(publish(other, 4, &unavailable));
            let kept = winner();
            assert_eq!(kept["status"], "cached", "{held_name}: {kept}");
            assert_eq!(kept["source"], held_source, "{kept}");
            assert_eq!(kept["windows"][0]["usedPercent"], 42, "{kept}");
            assert_eq!(kept["sampledAt"], SAVED, "{kept}");

            assert!(publish(other, 5, &fresh));
            let replaced = winner();
            assert_eq!(replaced["status"], "ok", "{held_name}: {replaced}");
            assert_eq!(replaced["source"], fresh_source, "{replaced}");
            assert_eq!(replaced["windows"][0]["usedPercent"], 55, "{replaced}");
            assert_eq!(replaced["sampledAt"], ISO, "{replaced}");
        }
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
    fn a_reading_taken_before_a_newer_publish_still_renders_that_reading() {
        let cache = AccountUsageCache::default();
        let source = source("mac", false);
        cache
            .publish(
                Desktop::Mac,
                false,
                10,
                dashboard(row("ok", "fixture", 10)),
                facts(),
            )
            .expect("first publish");
        let taken = cache.feeds.latest(&source).expect("the taken generation");
        cache
            .publish(
                Desktop::Mac,
                false,
                11,
                dashboard(row("ok", "fixture", 90)),
                facts(),
            )
            .expect("second publish");
        let rendered = prepared(&cache.feeds, &source, &taken)
            .expect("the taken generation still prepares")
            .render(ISO, TS);
        let value: Value = serde_json::from_slice(&rendered).expect("rendered dashboard");
        assert_eq!(value["accounts"][0]["windows"][0]["usedPercent"], json!(10));
    }
}
