use aac_api::details::{API_CREDITS_KEY, API_CREDITS_LABEL};
use aac_files::read::{Read as FileRead, ReadPolicy};
use chrono::{DateTime, Datelike, NaiveDate, TimeZone, Utc};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn api_credit_provider(provider: &str) -> bool {
    aac_providers::api_credit_providers().any(|p| p.id.as_str() == provider)
}
const MAX_JSON_BYTES: u64 = 1024 * 1024;
const CACHE_MAX_AGE: Duration = Duration::from_secs(300);
const MAX_LEDGER_FILES: usize = 64;

#[derive(Clone, Debug)]
struct CreditEntry {
    account_id: Option<String>,
    provider: String,
    email: Option<String>,
    window: Value,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ApiCredits {
    entries: Vec<CreditEntry>,
}

impl ApiCredits {
    pub(crate) fn attach_rows(&self, rows: &mut [Value]) {
        if self.entries.is_empty() {
            return;
        }
        let mut email_counts: HashMap<(String, String), usize> = HashMap::new();
        for row in rows.iter() {
            if let Some(provider) = row.get("provider").and_then(Value::as_str)
                && let Some(email) = row
                    .get("email")
                    .and_then(Value::as_str)
                    .or_else(|| row.get("ownerEmail").and_then(Value::as_str))
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            {
                *email_counts
                    .entry((provider.to_owned(), email.to_ascii_lowercase()))
                    .or_insert(0) += 1;
            }
        }
        for row in rows {
            let allow_email_fallback = row
                .get("provider")
                .and_then(Value::as_str)
                .and_then(|provider| {
                    let email = row
                        .get("email")
                        .and_then(Value::as_str)
                        .or_else(|| row.get("ownerEmail").and_then(Value::as_str))
                        .map(str::trim)
                        .filter(|s| !s.is_empty())?;
                    email_counts
                        .get(&(provider.to_owned(), email.to_ascii_lowercase()))
                        .map(|&count| count == 1)
                })
                .unwrap_or(false);
            self.attach_row_inner(row, allow_email_fallback);
        }
    }

    pub(crate) fn attach_row(&self, row: &mut Value) {
        self.attach_row_inner(row, false);
    }

    fn attach_row_inner(&self, row: &mut Value, allow_email_fallback: bool) {
        if self.entries.is_empty() {
            return;
        }
        let Some(obj) = row.as_object_mut() else {
            return;
        };
        let Some(provider) = obj.get("provider").and_then(Value::as_str) else {
            return;
        };
        if !api_credit_provider(provider) {
            return;
        }
        let has_existing = obj
            .get("windows")
            .and_then(Value::as_array)
            .is_some_and(|ws| {
                ws.iter()
                    .any(|w| w.get("key").and_then(Value::as_str) == Some(API_CREDITS_KEY))
            });
        if has_existing {
            return;
        }
        let row_id = obj
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let row_email = obj
            .get("email")
            .and_then(Value::as_str)
            .or_else(|| obj.get("ownerEmail").and_then(Value::as_str))
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let emails_compatible = |entry_email: Option<&str>| match (entry_email, row_email) {
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
            _ => true,
        };
        let matched = self
            .entries
            .iter()
            .find(|entry| {
                entry.provider == provider
                    && entry.account_id.is_some()
                    && row_id.is_some()
                    && entry.account_id.as_deref() == row_id
                    && emails_compatible(entry.email.as_deref())
            })
            .or_else(|| {
                if !allow_email_fallback {
                    return None;
                }
                let email = row_email?;
                let mut matches = self.entries.iter().filter(|entry| {
                    entry.provider == provider
                        && entry.account_id.is_none()
                        && entry
                            .email
                            .as_deref()
                            .is_some_and(|e| e.eq_ignore_ascii_case(email))
                });
                let first = matches.next()?;
                matches.next().is_none().then_some(first)
            });
        let Some(entry) = matched else {
            return;
        };
        if let Some(windows) = obj.get_mut("windows").and_then(Value::as_array_mut) {
            windows.push(entry.window.clone());
        } else {
            obj.insert("windows".into(), json!([entry.window.clone()]));
        }
    }
}

#[derive(Default)]
struct LoaderState {
    in_flight: bool,
    generation: u64,
    last: Option<(ApiCredits, Instant)>,
}

#[derive(Clone)]
pub(crate) struct Loader {
    root: PathBuf,
    state: Arc<Mutex<LoaderState>>,
    notify: Arc<tokio::sync::Notify>,
}

impl Loader {
    pub(crate) fn new(root: PathBuf) -> Self {
        Self {
            root,
            state: Arc::new(Mutex::new(LoaderState::default())),
            notify: Arc::new(tokio::sync::Notify::new()),
        }
    }

    pub(crate) async fn load_bounded(&self, now_ms: i64, max_wait: Duration) -> ApiCredits {
        let (target_gen, should_spawn) = {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let spawn = !guard.in_flight;
            if spawn {
                guard.in_flight = true;
            }
            (guard.generation.saturating_add(1), spawn)
        };
        if should_spawn {
            let root = self.root.clone();
            let state = Arc::clone(&self.state);
            let notify = Arc::clone(&self.notify);
            struct InFlightGuard {
                state: Arc<Mutex<LoaderState>>,
                notify: Arc<tokio::sync::Notify>,
            }
            impl Drop for InFlightGuard {
                fn drop(&mut self) {
                    let mut guard = self
                        .state
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if guard.in_flight {
                        guard.in_flight = false;
                        guard.generation = guard.generation.saturating_add(1);
                        drop(guard);
                        self.notify.notify_waiters();
                    }
                }
            }
            tokio::task::spawn_blocking(move || {
                let _panic_guard = InFlightGuard {
                    state: Arc::clone(&state),
                    notify: Arc::clone(&notify),
                };
                let loaded = load(&root, now_ms);
                let mut guard = state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                guard.last = Some((loaded, Instant::now()));
                guard.generation = guard.generation.saturating_add(1);
                guard.in_flight = false;
                drop(guard);
                notify.notify_waiters();
            });
        }

        let deadline = tokio::time::Instant::now() + max_wait;
        loop {
            let notified = self.notify.notified();
            {
                let guard = self
                    .state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if guard.generation >= target_gen && !guard.in_flight {
                    return guard
                        .last
                        .as_ref()
                        .map(|(credits, _)| credits.clone())
                        .unwrap_or_default();
                }
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                let guard = self
                    .state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                return guard
                    .last
                    .as_ref()
                    .filter(|(_, at)| at.elapsed() <= CACHE_MAX_AGE)
                    .map(|(credits, _)| credits.clone())
                    .unwrap_or_default();
            }
        }
    }
}

pub(crate) fn load(root: &Path, now_ms: i64) -> ApiCredits {
    let Some(dir) = resolve_dir(root) else {
        return ApiCredits::default();
    };
    load_from_dir(&dir, now_ms)
}

fn resolve_dir(root: &Path) -> Option<PathBuf> {
    if let Some(env_dir) = std::env::var_os("AAC_API_CREDITS_DIR").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(env_dir));
    }
    if let Some(settings) = crate::registered::snapshot_settings(root) {
        let trimmed = settings.directory.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    let fallback = root.join("api-credits");
    fallback.is_dir().then_some(fallback)
}

fn read_bounded_json(path: &Path) -> Option<Value> {
    let policy = ReadPolicy::capped(MAX_JSON_BYTES);
    let FileRead::Bytes(bytes, _) = aac_files::read::read(path, &policy) else {
        return None;
    };
    serde_json::from_slice(&bytes).ok()
}

fn parse_rfc3339_utc(raw: Option<&Value>) -> Option<DateTime<Utc>> {
    let text = raw?.as_str()?.trim();
    if text.is_empty() {
        return None;
    }
    DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

fn finite_non_neg(raw: Option<&Value>) -> Option<f64> {
    raw?.as_f64().filter(|v| v.is_finite() && *v >= 0.0)
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn last_day_of_month(year: i32, month: u32) -> u32 {
    let (ny, nm) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    NaiveDate::from_ymd_opt(ny, nm, 1)
        .and_then(|d| d.pred_opt())
        .map_or(28, |d| d.day())
}

fn utc_midnight(year: i32, month: u32, reset_day: u32) -> Option<DateTime<Utc>> {
    let day = reset_day.clamp(1, last_day_of_month(year, month));
    Utc.with_ymd_and_hms(year, month, day, 0, 0, 0).single()
}

fn cycle_bounds(now: DateTime<Utc>, reset_day: u32) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
    let this_month = utc_midnight(now.year(), now.month(), reset_day)?;
    if now >= this_month {
        let (ny, nm) = if now.month() == 12 {
            (now.year() + 1, 1)
        } else {
            (now.year(), now.month() + 1)
        };
        Some((this_month, utc_midnight(ny, nm, reset_day)?))
    } else {
        let (py, pm) = if now.month() == 1 {
            (now.year() - 1, 12)
        } else {
            (now.year(), now.month() - 1)
        };
        Some((utc_midnight(py, pm, reset_day)?, this_month))
    }
}

fn active_grant_cycles(start_ym: &str, cycle_start: DateTime<Utc>) -> Option<u32> {
    let mut parts = start_ym.split('-');
    let sy = parts.next()?.parse::<i32>().ok()?;
    let sm = parts.next()?.parse::<i32>().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&sm) || !(2000..=3000).contains(&sy) {
        return None;
    }
    let diff = (cycle_start.year() - sy) * 12 + (cycle_start.month() as i32 - sm) + 1;
    if diff < 1 {
        return None;
    }
    u32::try_from(diff).ok()
}

fn subtract_months_date(
    cycle_start: DateTime<Utc>,
    months_back: u32,
    reset_day: u32,
) -> Option<NaiveDate> {
    let total = cycle_start.year() * 12 + (cycle_start.month() as i32 - 1) - months_back as i32;
    let year = total.div_euclid(12);
    let month = u32::try_from(total.rem_euclid(12) + 1).ok()?;
    NaiveDate::from_ymd_opt(
        year,
        month,
        reset_day.clamp(1, last_day_of_month(year, month)),
    )
}

#[derive(Default)]
struct LedgerAggregate {
    daily_cost: HashMap<NaiveDate, f64>,
    exhausted_until: Option<DateTime<Utc>>,
    exhausted_at: Option<DateTime<Utc>>,
    exhausted_time_unknown: bool,
}

fn load_ledgers(dir: &Path, now: DateTime<Utc>) -> Option<HashMap<String, LedgerAggregate>> {
    let mut out: HashMap<String, LedgerAggregate> = HashMap::new();
    let ledger_dir = dir.join("api-credits-ledger");
    match std::fs::symlink_metadata(&ledger_dir) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Some(out),
        Err(_) => return None,
        Ok(meta) if !meta.file_type().is_dir() => return None,
        Ok(_) => {}
    }
    let read_dir = std::fs::read_dir(&ledger_dir).ok()?;
    let mut files = Vec::new();
    for entry in read_dir {
        let entry = entry.ok()?;
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) == Some("json") {
            files.push(path);
        }
    }
    if files.len() > MAX_LEDGER_FILES {
        return None;
    }
    files.sort();
    for path in files {
        let doc = read_bounded_json(&path)?;
        let obj = doc.as_object()?;
        let ex_at = obj.get("exhaustedAt").and_then(Value::as_object);
        if let Some(ex_map) = obj.get("exhaustedUntil").and_then(Value::as_object) {
            for (key_name, val) in ex_map {
                if let Some(until) = parse_rfc3339_utc(Some(val))
                    && until > now
                {
                    let agg = out.entry(key_name.clone()).or_default();
                    if agg.exhausted_until.is_none_or(|cur| until > cur) {
                        agg.exhausted_until = Some(until);
                    }
                    match ex_at
                        .and_then(|map| map.get(key_name))
                        .and_then(|value| parse_rfc3339_utc(Some(value)))
                        .filter(|at| *at <= now)
                    {
                        Some(mark_at) if !agg.exhausted_time_unknown => {
                            if agg.exhausted_at.is_none_or(|cur| mark_at > cur) {
                                agg.exhausted_at = Some(mark_at);
                            }
                        }
                        _ => {
                            agg.exhausted_time_unknown = true;
                        }
                    }
                }
            }
        }
        if let Some(accts) = obj.get("accounts").and_then(Value::as_object) {
            for (key_name, adata) in accts {
                let Some(daily) = adata.get("daily").and_then(Value::as_object) else {
                    continue;
                };
                let agg = out.entry(key_name.clone()).or_default();
                for (day_str, bucket) in daily {
                    let Some(parsed_day) = NaiveDate::parse_from_str(day_str, "%Y-%m-%d").ok()
                    else {
                        continue;
                    };
                    if let Some(cost) = finite_non_neg(bucket.get("costUsd")) {
                        *agg.daily_cost.entry(parsed_day).or_insert(0.0) += cost;
                    }
                }
            }
        }
    }
    Some(out)
}

pub(crate) fn load_from_dir(dir: &Path, now_ms: i64) -> ApiCredits {
    let Some(now) = DateTime::from_timestamp_millis(now_ms) else {
        return ApiCredits::default();
    };
    let today_utc = now.date_naive();
    let Some(cfg) = read_bounded_json(&dir.join("api-credits-config.json")) else {
        return ApiCredits::default();
    };
    let Some(accounts) = cfg.get("accounts").and_then(Value::as_array) else {
        return ApiCredits::default();
    };
    let Some(ledgers) = load_ledgers(dir, now) else {
        return ApiCredits::default();
    };
    let mut entries = Vec::new();
    for acct in accounts {
        let Some(obj) = acct.as_object() else {
            continue;
        };
        let Some(provider) = obj
            .get("provider")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|p| api_credit_provider(p))
        else {
            continue;
        };
        let Some(key_name) = obj
            .get("keyName")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|k| !k.is_empty())
        else {
            continue;
        };
        let configured_reset_day = obj
            .get("resetDayOfMonth")
            .and_then(Value::as_u64)
            .and_then(|d| u32::try_from(d).ok())
            .filter(|d| (1..=31).contains(d));
        let reset_day = configured_reset_day.unwrap_or(1);
        let rollover_months = obj
            .get("rolloverMonths")
            .and_then(Value::as_u64)
            .and_then(|m| u32::try_from(m).ok())
            .unwrap_or(0);
        let Some((cycle_start, cycle_end)) = cycle_bounds(now, reset_day) else {
            continue;
        };
        let monthly_limit = finite_non_neg(obj.get("monthlyLimitUsd"));
        let prorated_limit = finite_non_neg(obj.get("proratedLimitUsd"));
        let prorated_until = parse_rfc3339_utc(obj.get("proratedUntil"));

        let prorated_active =
            prorated_limit.is_some() && prorated_until.is_some_and(|until| now < until);

        let (effective_limit, window_start_date) = if prorated_active {
            (prorated_limit, cycle_start.date_naive())
        } else if rollover_months > 0 {
            let default_ym = cycle_start.format("%Y-%m").to_string();
            let start_ym = obj
                .get("grantStartMonth")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&default_ym);
            let Some(grant_cycles) = active_grant_cycles(start_ym, cycle_start) else {
                continue;
            };
            let active_cycles = rollover_months.min(grant_cycles);
            let Some(win_start) =
                subtract_months_date(cycle_start, active_cycles.saturating_sub(1), reset_day)
            else {
                continue;
            };
            (
                monthly_limit.map(|m| m * f64::from(active_cycles)),
                win_start,
            )
        } else {
            (monthly_limit, cycle_start.date_naive())
        };

        let manual_rem = finite_non_neg(obj.get("manualRemainingUsd"));
        let manual_as_of = parse_rfc3339_utc(obj.get("manualAsOf"));
        let (spend_since_date, base_remaining) = if let (Some(rem), Some(as_of)) =
            (manual_rem, manual_as_of)
            && as_of <= now
            && as_of.date_naive() >= window_start_date
        {
            let next_day = as_of.date_naive().succ_opt();
            (next_day, Some(rem))
        } else {
            (Some(window_start_date), None)
        };

        let agg = ledgers.get(key_name);
        let mark = agg.is_some_and(|a| a.exhausted_until.is_some());
        let manual_wins = mark
            && base_remaining.is_some()
            && manual_as_of.is_some_and(|as_of| {
                agg.is_some_and(|a| {
                    !a.exhausted_time_unknown
                        && a.exhausted_at.is_some_and(|mark_at| as_of > mark_at)
                })
            });
        let exhausted = mark && !manual_wins;
        if effective_limit.is_none() && base_remaining.is_none() && !exhausted {
            continue;
        }

        let used_usd: f64 = match (agg, spend_since_date) {
            (Some(a), Some(since)) => a
                .daily_cost
                .iter()
                .filter(|(day, _)| **day >= since && **day <= today_utc)
                .map(|(_, cost)| *cost)
                .sum(),
            _ => 0.0,
        };
        let remaining_usd = if let Some(base) = base_remaining {
            Some((base - used_usd).max(0.0))
        } else {
            effective_limit.map(|limit| (limit - used_usd).max(0.0))
        };
        let limit_out = effective_limit.map(round2);
        let used_out: Option<f64> = if exhausted {
            None
        } else if base_remaining.is_some()
            && let Some(lim) = effective_limit
        {
            remaining_usd.map(|remaining| round2((lim - remaining).max(used_usd)))
        } else {
            Some(round2(used_usd))
        };
        let remaining_out = if exhausted {
            Some(0.0)
        } else {
            remaining_usd.map(round2)
        };
        let emit_reset = configured_reset_day.is_some() && effective_limit.is_some();
        let reset_at = emit_reset.then(|| cycle_end.format("%Y-%m-%dT%H:%M:%SZ").to_string());

        let mut window = Map::new();
        window.insert("key".into(), json!(API_CREDITS_KEY));
        window.insert("label".into(), json!(API_CREDITS_LABEL));
        window.insert("usedPercent".into(), Value::Null);
        window.insert("remainingPercent".into(), Value::Null);
        window.insert("resetAt".into(), json!(reset_at));
        window.insert("windowMinutes".into(), Value::Null);
        window.insert("used".into(), json!(used_out));
        window.insert("limit".into(), json!(limit_out));
        window.insert("unit".into(), json!("USD"));
        window.insert("kind".into(), json!("balance"));
        window.insert("remaining".into(), json!(remaining_out));
        window.insert("estimated".into(), json!(!exhausted));
        if exhausted {
            window.insert("exhausted".into(), json!(true));
        }
        if rollover_months == 0
            && let Some(ref exp) = reset_at
        {
            window.insert("expiresAt".into(), json!(exp));
        }

        entries.push(CreditEntry {
            account_id: obj
                .get("accountId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            provider: provider.to_owned(),
            email: obj
                .get("email")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            window: Value::Object(window),
        });
    }
    ApiCredits { entries }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aac_test_support::Heartbeat;
    use tempfile::tempdir;

    fn utc_ms(iso: &str) -> i64 {
        DateTime::parse_from_rfc3339(iso)
            .map(|dt| dt.timestamp_millis())
            .unwrap_or(0)
    }

    fn row(id: &str, provider: &str, email: &str) -> Value {
        json!({
            "id": id,
            "provider": provider,
            "email": email,
            "windows": [
                {"key": "five_hour", "label": "5-hour", "usedPercent": 12.0, "kind": "rate_limit"}
            ]
        })
    }

    #[tokio::test(flavor = "current_thread")]
    async fn zero_wait_returns_cached_credits_at_once_and_empty_without_cache() {
        let dir = tempdir().ok();
        let Some(dir) = dir else {
            panic!("tempdir failed");
        };
        let credits_dir = dir.path().join("api-credits");
        assert!(std::fs::create_dir_all(credits_dir.join("api-credits-ledger")).is_ok());
        let config = json!({
            "version": 1,
            "accounts": [
                {
                    "keyName": "claude_party",
                    "accountId": "claude:party",
                    "provider": "claude",
                    "email": "party@example.test",
                    "monthlyLimitUsd": 200.0,
                    "rolloverMonths": 0,
                    "resetDayOfMonth": 1
                }
            ]
        });
        assert!(
            std::fs::write(
                credits_dir.join("api-credits-config.json"),
                serde_json::to_vec(&config).unwrap_or_default()
            )
            .is_ok()
        );
        let now_ms = utc_ms("2026-12-09T12:00:00Z");
        let cold_dir = tempdir().ok();
        let Some(cold_dir) = cold_dir else {
            panic!("tempdir failed");
        };
        let cold = Loader::new(cold_dir.path().to_path_buf());
        tokio::time::pause();
        let started = tokio::time::Instant::now();
        let heartbeat = Heartbeat::start();
        let empty = cold.load_bounded(now_ms, Duration::ZERO).await;
        heartbeat.assert_never_blocked("a zero wait with no cache");
        let waited = started.elapsed();
        tokio::time::resume();
        assert!(
            waited < Duration::from_millis(50),
            "zero wait with no cache took {waited:?}"
        );
        assert!(empty.entries.is_empty());
        let warm = Loader::new(dir.path().to_path_buf());
        let loaded = warm.load_bounded(now_ms, Duration::from_secs(30)).await;
        assert_eq!(loaded.entries.len(), 1);
        {
            let mut guard = warm
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.in_flight = true;
        }
        tokio::time::pause();
        let started = tokio::time::Instant::now();
        let heartbeat = Heartbeat::start();
        let cached = warm.load_bounded(now_ms, Duration::ZERO).await;
        heartbeat.assert_never_blocked("a zero wait with a read in flight");
        let waited = started.elapsed();
        tokio::time::resume();
        assert!(
            waited < Duration::from_millis(50),
            "zero wait with a read in flight took {waited:?}"
        );
        assert_eq!(cached.entries.len(), 1);
        assert_eq!(
            cached.entries[0].account_id.as_deref(),
            Some("claude:party")
        );
    }

    #[test]
    fn attaches_tracked_api_credits_for_claude_codex_antigravity_and_muse() {
        let dir = tempdir().ok();
        let Some(dir) = dir else {
            panic!("tempdir failed");
        };
        let ledger_dir = dir.path().join("api-credits-ledger");
        assert!(std::fs::create_dir_all(&ledger_dir).is_ok());

        let config = json!({
            "version": 1,
            "accounts": [
                {
                    "keyName": "claude_party",
                    "accountId": "claude:party",
                    "provider": "claude",
                    "email": "party@example.test",
                    "monthlyLimitUsd": 200.0,
                    "rolloverMonths": 0,
                    "resetDayOfMonth": 1
                },
                {
                    "keyName": "openai_gmail",
                    "accountId": "codex:gmail",
                    "provider": "codex",
                    "email": "owner@gmail.example.test",
                    "monthlyLimitUsd": 200.0,
                    "proratedLimitUsd": 145.0,
                    "proratedUntil": "2027-01-01T00:00:00Z",
                    "rolloverMonths": 0,
                    "resetDayOfMonth": 1
                },
                {
                    "keyName": "gemini_gmail",
                    "accountId": "antigravity:profile:gmail",
                    "provider": "antigravity",
                    "email": "owner@gmail.example.test",
                    "monthlyLimitUsd": 100.0,
                    "rolloverMonths": 12,
                    "grantStartMonth": "2026-11",
                    "resetDayOfMonth": 1
                },
                {
                    "keyName": "muse_main",
                    "accountId": "muse:usage",
                    "provider": "muse",
                    "email": "owner@gmail.example.test",
                    "monthlyLimitUsd": 50.0,
                    "rolloverMonths": 0,
                    "resetDayOfMonth": 1
                }
            ]
        });
        assert!(
            std::fs::write(
                dir.path().join("api-credits-config.json"),
                serde_json::to_vec(&config).unwrap_or_default()
            )
            .is_ok()
        );
        let host_a = json!({
            "version": 1,
            "host": "odroid",
            "accounts": {
                "claude_party": {
                    "daily": {
                        "2026-12-09": {"costUsd": 12.34},
                        "2026-11-28": {"costUsd": 99.0},
                        "2026-12-20": {"costUsd": 50.0},
                        "not-a-date": {"costUsd": 25.0}
                    }
                },
                "openai_gmail": {"daily": {"2026-12-09": {"costUsd": 5.0}}},
                "gemini_gmail": {
                    "daily": {
                        "2026-10-25": {"costUsd": 40.0},
                        "2026-11-20": {"costUsd": 10.0},
                        "2026-12-09": {"costUsd": 2.5}
                    }
                },
                "muse_main": {"daily": {"2026-12-09": {"costUsd": 1.25}}}
            },
            "exhaustedUntil": {}
        });
        let host_b = json!({
            "version": 1,
            "host": "ubuntuserver",
            "accounts": {
                "claude_party": {"daily": {"2026-12-09": {"costUsd": 0.66}}}
            },
            "exhaustedUntil": {}
        });
        assert!(
            std::fs::write(
                ledger_dir.join("odroid.json"),
                serde_json::to_vec(&host_a).unwrap_or_default()
            )
            .is_ok()
        );
        assert!(
            std::fs::write(
                ledger_dir.join("ubuntuserver.json"),
                serde_json::to_vec(&host_b).unwrap_or_default()
            )
            .is_ok()
        );

        let now = utc_ms("2026-12-09T18:00:00Z");
        let credits = load_from_dir(dir.path(), now);
        let mut rows = vec![
            row("claude:party", "claude", "party@example.test"),
            row("claude:gmail", "claude", "owner@gmail.example.test"),
            row("codex:gmail", "codex", "owner@gmail.example.test"),
            row(
                "antigravity:profile:gmail",
                "antigravity",
                "owner@gmail.example.test",
            ),
            row("muse:usage", "muse", "owner@gmail.example.test"),
        ];
        credits.attach_rows(&mut rows);

        let claude_win = rows[0]["windows"]
            .as_array()
            .and_then(|w| w.iter().find(|x| x["key"] == "api_credits"));
        let Some(claude_win) = claude_win else {
            panic!("missing claude api_credits");
        };
        assert_eq!(claude_win["kind"], "balance");
        assert_eq!(claude_win["unit"], "USD");
        assert_eq!(claude_win["limit"], 200.0);
        assert_eq!(claude_win["used"], 13.0);
        assert_eq!(claude_win["remaining"], 187.0);
        assert_eq!(claude_win["estimated"], true);
        assert_eq!(claude_win["resetAt"], "2027-01-01T00:00:00Z");
        assert_eq!(claude_win["expiresAt"], "2027-01-01T00:00:00Z");

        assert!(
            rows[1]["windows"]
                .as_array()
                .is_some_and(|w| !w.iter().any(|x| x["key"] == "api_credits"))
        );

        let codex_win = rows[2]["windows"]
            .as_array()
            .and_then(|w| w.iter().find(|x| x["key"] == "api_credits"));
        let Some(codex_win) = codex_win else {
            panic!("missing codex api_credits");
        };
        assert_eq!(codex_win["limit"], 145.0);
        assert_eq!(codex_win["used"], 5.0);
        assert_eq!(codex_win["remaining"], 140.0);

        let agy_win = rows[3]["windows"]
            .as_array()
            .and_then(|w| w.iter().find(|x| x["key"] == "api_credits"));
        let Some(agy_win) = agy_win else {
            panic!("missing antigravity api_credits");
        };
        assert_eq!(agy_win["limit"], 200.0);
        assert_eq!(agy_win["used"], 12.5);
        assert_eq!(agy_win["remaining"], 187.5);
        assert_eq!(agy_win["resetAt"], "2027-01-01T00:00:00Z");
        assert!(agy_win.get("expiresAt").is_none());

        let muse_win = rows[4]["windows"]
            .as_array()
            .and_then(|w| w.iter().find(|x| x["key"] == "api_credits"));
        let Some(muse_win) = muse_win else {
            panic!("missing muse api_credits");
        };
        assert_eq!(muse_win["limit"], 50.0);
        assert_eq!(muse_win["used"], 1.25);
        assert_eq!(muse_win["remaining"], 48.75);
    }

    #[test]
    fn strict_matching_proration_manual_boundaries_and_degraded_ledger_safety() {
        let dir = tempdir().ok();
        let Some(dir) = dir else {
            panic!("tempdir failed");
        };
        let ledger_dir = dir.path().join("api-credits-ledger");
        assert!(std::fs::create_dir_all(&ledger_dir).is_ok());

        let config = json!({
            "version": 1,
            "accounts": [
                {
                    "keyName": "claude_pinned",
                    "accountId": "claude:party",
                    "provider": "claude",
                    "email": "party@example.test",
                    "monthlyLimitUsd": 200.0,
                    "proratedLimitUsd": 80.0,
                    "proratedUntil": null,
                    "rolloverMonths": 0,
                    "resetDayOfMonth": 1
                },
                {
                    "keyName": "codex_manual",
                    "accountId": "codex:gmail",
                    "provider": "codex",
                    "email": "owner@gmail.example.test",
                    "monthlyLimitUsd": 200.0,
                    "manualRemainingUsd": 150.0,
                    "manualAsOf": "2026-12-08T15:00:00Z",
                    "rolloverMonths": 0,
                    "resetDayOfMonth": 1
                },
                {
                    "keyName": "codex_future_manual",
                    "accountId": "codex:party",
                    "provider": "codex",
                    "email": "party@example.test",
                    "monthlyLimitUsd": 200.0,
                    "manualRemainingUsd": 10.0,
                    "manualAsOf": "2026-12-20T00:00:00Z",
                    "rolloverMonths": 0,
                    "resetDayOfMonth": 1
                },
                {
                    "keyName": "agy_capped_rollover",
                    "accountId": "antigravity:profile:gmail",
                    "provider": "antigravity",
                    "email": "owner@gmail.example.test",
                    "monthlyLimitUsd": 100.0,
                    "rolloverMonths": 2,
                    "grantStartMonth": "2026-01",
                    "resetDayOfMonth": 1
                }
            ]
        });
        assert!(
            std::fs::write(
                dir.path().join("api-credits-config.json"),
                serde_json::to_vec(&config).unwrap_or_default()
            )
            .is_ok()
        );
        let ledger = json!({
            "version": 1,
            "host": "odroid",
            "accounts": {
                "codex_manual": {
                    "daily": {
                        "2026-12-08": {"costUsd": 20.0},
                        "2026-12-09": {"costUsd": 4.0}
                    }
                },
                "codex_future_manual": {
                    "daily": {"2026-12-09": {"costUsd": 3.0}}
                },
                "agy_capped_rollover": {
                    "daily": {
                        "2026-10-15": {"costUsd": 50.0},
                        "2026-11-15": {"costUsd": 10.0},
                        "2026-12-09": {"costUsd": 5.0}
                    }
                }
            },
            "exhaustedUntil": {}
        });
        assert!(
            std::fs::write(
                ledger_dir.join("odroid.json"),
                serde_json::to_vec(&ledger).unwrap_or_default()
            )
            .is_ok()
        );

        let now = utc_ms("2026-12-09T18:00:00Z");
        let credits = load_from_dir(dir.path(), now);

        let mut other_id = row("claude:other", "claude", "party@example.test");
        let mut wrong_email = row("claude:party", "claude", "someone@else.com");
        let mut exact_claude = row("claude:party", "claude", "party@example.test");
        credits.attach_row(&mut other_id);
        credits.attach_row(&mut wrong_email);
        credits.attach_row(&mut exact_claude);
        assert!(
            other_id["windows"]
                .as_array()
                .is_some_and(|ws| !ws.iter().any(|w| w["key"] == "api_credits"))
        );
        assert!(
            wrong_email["windows"]
                .as_array()
                .is_some_and(|ws| !ws.iter().any(|w| w["key"] == "api_credits"))
        );
        let c_win = exact_claude["windows"]
            .as_array()
            .and_then(|ws| ws.iter().find(|w| w["key"] == "api_credits"));
        assert_eq!(c_win.map(|w| &w["limit"]), Some(&json!(200.0)));

        let mut codex_manual = row("codex:gmail", "codex", "owner@gmail.example.test");
        credits.attach_row(&mut codex_manual);
        let cm = codex_manual["windows"]
            .as_array()
            .and_then(|ws| ws.iter().find(|w| w["key"] == "api_credits"));
        assert_eq!(cm.map(|w| &w["remaining"]), Some(&json!(146.0)));

        let mut codex_future = row("codex:party", "codex", "party@example.test");
        credits.attach_row(&mut codex_future);
        let cf = codex_future["windows"]
            .as_array()
            .and_then(|ws| ws.iter().find(|w| w["key"] == "api_credits"));
        assert_eq!(cf.map(|w| &w["remaining"]), Some(&json!(197.0)));

        let mut agy = row(
            "antigravity:profile:gmail",
            "antigravity",
            "owner@gmail.example.test",
        );
        credits.attach_row(&mut agy);
        let aw = agy["windows"]
            .as_array()
            .and_then(|ws| ws.iter().find(|w| w["key"] == "api_credits"));
        assert_eq!(aw.map(|w| &w["limit"]), Some(&json!(200.0)));
        assert_eq!(aw.map(|w| &w["used"]), Some(&json!(15.0)));
        assert_eq!(aw.map(|w| &w["remaining"]), Some(&json!(185.0)));

        assert!(std::fs::write(ledger_dir.join("broken.json"), b"{not json").is_ok());
        let degraded = load_from_dir(dir.path(), now);
        let mut fresh = row("claude:party", "claude", "party@example.test");
        degraded.attach_row(&mut fresh);
        assert!(
            fresh["windows"]
                .as_array()
                .is_some_and(|ws| !ws.iter().any(|w| w["key"] == "api_credits"))
        );
    }

    #[test]
    fn provider_reported_window_wins_and_exhaustion_reads_used_up() {
        let dir = tempdir().ok();
        let Some(dir) = dir else {
            panic!("tempdir failed");
        };
        let ledger_dir = dir.path().join("api-credits-ledger");
        assert!(std::fs::create_dir_all(&ledger_dir).is_ok());

        let config = json!({
            "version": 1,
            "accounts": [
                {
                    "keyName": "muse_main",
                    "accountId": "muse:usage",
                    "provider": "muse",
                    "email": "owner@gmail.example.test",
                    "monthlyLimitUsd": 50.0,
                    "rolloverMonths": 0,
                    "resetDayOfMonth": 1
                },
                {
                    "keyName": "claude_me",
                    "accountId": "claude:me",
                    "provider": "claude",
                    "email": "owner@me.example.test",
                    "monthlyLimitUsd": 200.0,
                    "rolloverMonths": 0,
                    "resetDayOfMonth": 1
                }
            ]
        });
        assert!(
            std::fs::write(
                dir.path().join("api-credits-config.json"),
                serde_json::to_vec(&config).unwrap_or_default()
            )
            .is_ok()
        );
        let ledger = json!({
            "version": 1,
            "host": "odroid",
            "accounts": {},
            "exhaustedUntil": {
                "claude_me": "2027-01-01T00:00:00Z"
            }
        });
        assert!(
            std::fs::write(
                ledger_dir.join("odroid.json"),
                serde_json::to_vec(&ledger).unwrap_or_default()
            )
            .is_ok()
        );

        let credits = load_from_dir(dir.path(), utc_ms("2026-12-09T18:00:00Z"));
        let mut muse_row = json!({
            "id": "muse:usage",
            "provider": "muse",
            "email": "owner@gmail.example.test",
            "windows": [
                {"key": "api_credits", "label": "API credits", "kind": "balance", "unit": "USD", "remaining": 77.5}
            ]
        });
        let mut claude_row = row("claude:me", "claude", "owner@me.example.test");
        credits.attach_row(&mut muse_row);
        credits.attach_row(&mut claude_row);

        let muse_wins: Vec<&Value> = muse_row["windows"]
            .as_array()
            .map(|ws| ws.iter().filter(|w| w["key"] == "api_credits").collect())
            .unwrap_or_default();
        assert_eq!(muse_wins.len(), 1);
        assert_eq!(muse_wins[0]["remaining"], 77.5);

        let claude_win = claude_row["windows"]
            .as_array()
            .and_then(|ws| ws.iter().find(|w| w["key"] == "api_credits"));
        let Some(claude_win) = claude_win else {
            panic!("missing exhausted claude api_credits");
        };
        assert_eq!(
            claude_win,
            &json!({
                "key": "api_credits",
                "label": "API credits",
                "usedPercent": null,
                "remainingPercent": null,
                "resetAt": "2027-01-01T00:00:00Z",
                "windowMinutes": null,
                "used": null,
                "limit": 200.0,
                "unit": "USD",
                "kind": "balance",
                "remaining": 0.0,
                "estimated": false,
                "exhausted": true,
                "expiresAt": "2027-01-01T00:00:00Z"
            }),
            "{claude_win}"
        );
    }

    #[test]
    fn a_newer_manual_amount_after_a_timed_exhaustion_mark_ends_exhausted() {
        let cases = [
            (
                "after mark",
                Some("2026-12-10T04:15:00Z"),
                "2026-12-10T12:00:00Z",
                false,
                150.0,
                true,
            ),
            (
                "before mark",
                Some("2026-12-10T04:15:00Z"),
                "2026-12-10T04:00:00Z",
                true,
                0.0,
                false,
            ),
            (
                "mark without a time",
                None,
                "2026-12-10T12:00:00Z",
                true,
                0.0,
                false,
            ),
            (
                "mark time in the future",
                Some("2026-12-11T00:00:00Z"),
                "2026-12-10T12:00:00Z",
                true,
                0.0,
                false,
            ),
            (
                "mark time unreadable",
                Some("not a time"),
                "2026-12-10T12:00:00Z",
                true,
                0.0,
                false,
            ),
            (
                "exactly at mark time",
                Some("2026-12-10T12:00:00Z"),
                "2026-12-10T12:00:00Z",
                true,
                0.0,
                false,
            ),
        ];
        for (label, exhausted_at, manual_as_of, want_exhausted, want_remaining, want_estimated) in
            cases
        {
            let dir = tempdir().expect("tempdir");
            let ledger_dir = dir.path().join("api-credits-ledger");
            std::fs::create_dir_all(&ledger_dir).expect("ledger");
            let config = json!({
                "version": 1,
                "accounts": [{
                    "keyName": "codex_me",
                    "accountId": "codex:me",
                    "provider": "codex",
                    "email": "owner@example.test",
                    "monthlyLimitUsd": 200.0,
                    "manualRemainingUsd": 150.0,
                    "manualAsOf": manual_as_of,
                    "rolloverMonths": 0,
                    "resetDayOfMonth": 1
                }]
            });
            std::fs::write(
                dir.path().join("api-credits-config.json"),
                serde_json::to_vec(&config).expect("config"),
            )
            .expect("write config");
            let mut ledger = json!({
                "version": 1,
                "host": "odroid",
                "accounts": {},
                "exhaustedUntil": {"codex_me": "2027-01-01T00:00:00Z"}
            });
            if let Some(at) = exhausted_at {
                ledger["exhaustedAt"] = json!({"codex_me": at});
            }
            std::fs::write(
                ledger_dir.join("odroid.json"),
                serde_json::to_vec(&ledger).expect("ledger"),
            )
            .expect("write ledger");
            let credits = load_from_dir(dir.path(), utc_ms("2026-12-10T18:00:00Z"));
            let mut target = row("codex:me", "codex", "owner@example.test");
            credits.attach_row(&mut target);
            let Some(window) = target["windows"]
                .as_array()
                .and_then(|windows| windows.iter().find(|w| w["key"] == API_CREDITS_KEY))
            else {
                panic!("{label}: missing api_credits: {target}");
            };
            assert_eq!(
                window["exhausted"] == json!(true),
                want_exhausted,
                "{label}: {window}"
            );
            assert_eq!(
                window["remaining"],
                json!(want_remaining),
                "{label}: {window}"
            );
            assert_eq!(
                window["estimated"],
                json!(want_estimated),
                "{label}: {window}"
            );
            if !want_exhausted {
                assert!(window.get("exhausted").is_none(), "{label}: {window}");
            }
        }
    }

    #[test]
    fn a_passed_mark_estimates_again_and_no_limit_marks_remaining_zero() {
        let dir = tempdir().expect("tempdir");
        let ledger_dir = dir.path().join("api-credits-ledger");
        std::fs::create_dir_all(&ledger_dir).expect("ledger");
        let config = json!({
            "version": 1,
            "accounts": [
                {"keyName": "codex_passed", "accountId": "codex:passed", "provider": "codex",
                 "email": "passed@example.test", "monthlyLimitUsd": 200.0,
                 "manualRemainingUsd": 150.0, "manualAsOf": "2026-12-10T12:00:00Z",
                 "rolloverMonths": 0, "resetDayOfMonth": 1},
                {"keyName": "claude_marked", "accountId": "claude:marked", "provider": "claude",
                 "email": "marked@example.test", "rolloverMonths": 0, "resetDayOfMonth": 1}
            ]
        });
        std::fs::write(
            dir.path().join("api-credits-config.json"),
            serde_json::to_vec(&config).expect("config"),
        )
        .expect("write config");
        std::fs::write(
            ledger_dir.join("odroid.json"),
            serde_json::to_vec(&json!({
                "version": 1, "host": "odroid", "accounts": {},
                "exhaustedUntil": {
                    "codex_passed": "2026-12-09T00:00:00Z",
                    "claude_marked": "2027-01-01T00:00:00Z"
                },
                "exhaustedAt": {
                    "codex_passed": "2026-12-08T00:00:00Z",
                    "claude_marked": "2026-12-10T04:15:00Z"
                }
            }))
            .expect("ledger"),
        )
        .expect("write ledger");
        let credits = load_from_dir(dir.path(), utc_ms("2026-12-10T18:00:00Z"));
        let mut passed = row("codex:passed", "codex", "passed@example.test");
        credits.attach_row(&mut passed);
        let passed_win = passed["windows"]
            .as_array()
            .and_then(|w| w.iter().find(|w| w["key"] == API_CREDITS_KEY))
            .expect("passed window");
        assert_eq!(passed_win["remaining"], 150.0, "{passed_win}");
        assert_eq!(passed_win["estimated"], true, "{passed_win}");
        assert!(passed_win.get("exhausted").is_none(), "{passed_win}");
        let mut marked = row("claude:marked", "claude", "marked@example.test");
        credits.attach_row(&mut marked);
        let marked_win = marked["windows"]
            .as_array()
            .and_then(|w| w.iter().find(|w| w["key"] == API_CREDITS_KEY))
            .expect("marked window");
        assert_eq!(marked_win["remaining"], 0.0, "{marked_win}");
        assert_eq!(marked_win["limit"], Value::Null, "{marked_win}");
        assert_eq!(marked_win["exhausted"], true, "{marked_win}");
        assert_eq!(marked_win["estimated"], false, "{marked_win}");
        assert!(marked_win["used"].is_null(), "{marked_win}");
    }

    #[test]
    fn several_running_marks_use_the_latest_time_and_one_without_a_time_is_unknown() {
        for (second_has_time, manual_as_of, want_exhausted) in [
            (true, "2026-12-10T04:45:00Z", true),
            (true, "2026-12-10T06:00:00Z", false),
            (false, "2026-12-10T12:00:00Z", true),
        ] {
            let dir = tempdir().expect("tempdir");
            let ledger_dir = dir.path().join("api-credits-ledger");
            std::fs::create_dir_all(&ledger_dir).expect("ledger");
            let config = json!({
                "version": 1,
                "accounts": [{
                    "keyName": "codex_me",
                    "accountId": "codex:me",
                    "provider": "codex",
                    "email": "owner@example.test",
                    "monthlyLimitUsd": 200.0,
                    "manualRemainingUsd": 150.0,
                    "manualAsOf": manual_as_of,
                    "rolloverMonths": 0,
                    "resetDayOfMonth": 1
                }]
            });
            std::fs::write(
                dir.path().join("api-credits-config.json"),
                serde_json::to_vec(&config).expect("config"),
            )
            .expect("config write");
            std::fs::write(
                ledger_dir.join("odroid.json"),
                serde_json::to_vec(&json!({
                    "version": 1, "host": "odroid", "accounts": {},
                    "exhaustedUntil": {"codex_me": "2027-01-01T00:00:00Z"},
                    "exhaustedAt": {"codex_me": "2026-12-10T04:00:00Z"}
                }))
                .expect("ledger"),
            )
            .expect("odroid ledger");
            let mut second = json!({
                "version": 1, "host": "ubuntuserver", "accounts": {},
                "exhaustedUntil": {"codex_me": "2027-01-01T00:00:00Z"}
            });
            if second_has_time {
                second["exhaustedAt"] = json!({"codex_me": "2026-12-10T05:00:00Z"});
            }
            std::fs::write(
                ledger_dir.join("ubuntuserver.json"),
                serde_json::to_vec(&second).expect("ledger"),
            )
            .expect("ubuntuserver ledger");
            let credits = load_from_dir(dir.path(), utc_ms("2026-12-10T18:00:00Z"));
            let mut target = row("codex:me", "codex", "owner@example.test");
            credits.attach_row(&mut target);
            let window = target["windows"]
                .as_array()
                .and_then(|windows| windows.iter().find(|w| w["key"] == API_CREDITS_KEY))
                .expect("api_credits");
            assert_eq!(
                window["exhausted"] == json!(true),
                want_exhausted,
                "{second_has_time} {manual_as_of}: {window}"
            );
        }
    }
}
