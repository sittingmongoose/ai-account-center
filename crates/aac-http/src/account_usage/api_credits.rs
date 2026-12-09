//! Tracked monthly API credit balances attached to account detail windows.
//!
//! Reads the non-secret `api-credits-config.json` grant list and per-host spend ledgers
//! under `api-credits-ledger/*.json` from the configured usage-snapshot directory (or
//! `AAC_API_CREDITS_DIR` in tests, or `<root>/api-credits`). Provider-reported
//! `api_credits` windows always take precedence; unconfigured accounts emit nothing.

use chrono::{DateTime, Datelike, TimeZone, Utc};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const SUPPORTED_PROVIDERS: [&str; 4] = ["claude", "codex", "antigravity", "muse"];
const MAX_JSON_BYTES: u64 = 256 * 1024;
const MAX_LEDGER_FILES: usize = 64;

#[derive(Clone, Debug)]
struct CreditEntry {
    account_id: Option<String>,
    provider: String,
    email: Option<String>,
    window: Value,
}

/// Resolved API credit windows ready to attach to matching dashboard account rows.
#[derive(Clone, Debug, Default)]
pub(crate) struct ApiCredits {
    entries: Vec<CreditEntry>,
}

impl ApiCredits {
    /// Attach matching `api_credits` balance windows to every supported account row.
    pub(crate) fn attach_rows(&self, rows: &mut [Value]) {
        if self.entries.is_empty() {
            return;
        }
        for row in rows {
            self.attach_row(row);
        }
    }

    /// Attach a matching `api_credits` balance window to a single account row unless it
    /// already carries a provider-reported `api_credits` window.
    pub(crate) fn attach_row(&self, row: &mut Value) {
        if self.entries.is_empty() {
            return;
        }
        let Some(obj) = row.as_object_mut() else {
            return;
        };
        let Some(provider) = obj.get("provider").and_then(Value::as_str) else {
            return;
        };
        if !SUPPORTED_PROVIDERS.contains(&provider) {
            return;
        }
        let has_existing = obj
            .get("windows")
            .and_then(Value::as_array)
            .is_some_and(|ws| {
                ws.iter()
                    .any(|w| w.get("key").and_then(Value::as_str) == Some("api_credits"))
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
        let matched = self
            .entries
            .iter()
            .find(|entry| {
                entry.provider == provider
                    && row_id.is_some()
                    && entry.account_id.as_deref() == row_id
            })
            .or_else(|| {
                let email = row_email?;
                self.entries.iter().find(|entry| {
                    entry.provider == provider
                        && entry
                            .email
                            .as_deref()
                            .is_some_and(|e| e.eq_ignore_ascii_case(email))
                })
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

/// Load tracked API credit balances for `now_ms` from the active snapshot/credits folder.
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
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() || meta.len() > MAX_JSON_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() as u64 > MAX_JSON_BYTES {
        return None;
    }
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

fn utc_midnight(year: i32, month: u32, day: u32) -> Option<DateTime<Utc>> {
    Utc.with_ymd_and_hms(year, month, day, 0, 0, 0).single()
}

fn cycle_bounds(now: DateTime<Utc>, reset_day: u32) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
    let day = reset_day.clamp(1, 28);
    let this_month = utc_midnight(now.year(), now.month(), day)?;
    if now >= this_month {
        let (ny, nm) = if now.month() == 12 {
            (now.year() + 1, 1)
        } else {
            (now.year(), now.month() + 1)
        };
        Some((this_month, utc_midnight(ny, nm, day)?))
    } else {
        let (py, pm) = if now.month() == 1 {
            (now.year() - 1, 12)
        } else {
            (now.year(), now.month() - 1)
        };
        Some((utc_midnight(py, pm, day)?, this_month))
    }
}

fn months_between(start_ym: &str, cycle_start: DateTime<Utc>) -> u32 {
    let mut parts = start_ym.split('-');
    let sy = parts.next().and_then(|s| s.parse::<i32>().ok());
    let sm = parts.next().and_then(|s| s.parse::<i32>().ok());
    match (sy, sm) {
        (Some(sy), Some(sm)) if (1..=12).contains(&sm) => {
            let diff = (cycle_start.year() - sy) * 12 + (cycle_start.month() as i32 - sm) + 1;
            u32::try_from(diff.max(1)).unwrap_or(1)
        }
        _ => 1,
    }
}

fn rolling_window_start_day(
    cycle_start: DateTime<Utc>,
    rollover_months: u32,
    reset_day: u32,
) -> String {
    let mut back_m = cycle_start.month() as i32 - rollover_months as i32;
    let mut back_y = cycle_start.year();
    while back_m <= 0 {
        back_m += 12;
        back_y -= 1;
    }
    let day = reset_day.clamp(1, 28);
    format!("{back_y:04}-{back_m:02}-{day:02}")
}

#[derive(Default)]
struct LedgerAggregate {
    daily_cost: HashMap<String, f64>,
    exhausted_until: Option<DateTime<Utc>>,
}

fn load_ledgers(dir: &Path, now: DateTime<Utc>) -> HashMap<String, LedgerAggregate> {
    let mut out: HashMap<String, LedgerAggregate> = HashMap::new();
    let ledger_dir = dir.join("api-credits-ledger");
    let Ok(read_dir) = std::fs::read_dir(&ledger_dir) else {
        return out;
    };
    let mut files: Vec<PathBuf> = read_dir
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("json"))
        .collect();
    files.sort();
    for path in files.into_iter().take(MAX_LEDGER_FILES) {
        let Some(doc) = read_bounded_json(&path) else {
            continue;
        };
        if let Some(ex_map) = doc.get("exhaustedUntil").and_then(Value::as_object) {
            for (key_name, val) in ex_map {
                if let Some(until) = parse_rfc3339_utc(Some(val))
                    && until > now
                {
                    let agg = out.entry(key_name.clone()).or_default();
                    if agg.exhausted_until.is_none_or(|cur| until > cur) {
                        agg.exhausted_until = Some(until);
                    }
                }
            }
        }
        if let Some(accts) = doc.get("accounts").and_then(Value::as_object) {
            for (key_name, adata) in accts {
                let Some(daily) = adata.get("daily").and_then(Value::as_object) else {
                    continue;
                };
                let agg = out.entry(key_name.clone()).or_default();
                for (day, bucket) in daily {
                    if let Some(cost) = finite_non_neg(bucket.get("costUsd")) {
                        *agg.daily_cost.entry(day.clone()).or_insert(0.0) += cost;
                    }
                }
            }
        }
    }
    out
}

/// Load tracked API credit windows directly from a folder containing
/// `api-credits-config.json` and optional `api-credits-ledger/*.json`.
pub(crate) fn load_from_dir(dir: &Path, now_ms: i64) -> ApiCredits {
    let Some(now) = DateTime::from_timestamp_millis(now_ms) else {
        return ApiCredits::default();
    };
    let Some(cfg) = read_bounded_json(&dir.join("api-credits-config.json")) else {
        return ApiCredits::default();
    };
    let Some(accounts) = cfg.get("accounts").and_then(Value::as_array) else {
        return ApiCredits::default();
    };
    let ledgers = load_ledgers(dir, now);
    let mut entries = Vec::new();
    for acct in accounts {
        let Some(obj) = acct.as_object() else {
            continue;
        };
        let Some(provider) = obj
            .get("provider")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|p| SUPPORTED_PROVIDERS.contains(p))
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
        let reset_day = obj
            .get("resetDayOfMonth")
            .and_then(Value::as_u64)
            .and_then(|d| u32::try_from(d).ok())
            .unwrap_or(1)
            .clamp(1, 28);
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
        let effective_limit = if let Some(pro) = prorated_limit
            && prorated_until.is_none_or(|until| now < until)
        {
            Some(pro)
        } else if rollover_months > 0 {
            monthly_limit.map(|m| {
                let default_ym = cycle_start.format("%Y-%m").to_string();
                let start_ym = obj
                    .get("grantStartMonth")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&default_ym);
                let months = rollover_months.min(months_between(start_ym, cycle_start));
                m * f64::from(months)
            })
        } else {
            monthly_limit
        };

        let manual_rem = finite_non_neg(obj.get("manualRemainingUsd"));
        let manual_as_of = parse_rfc3339_utc(obj.get("manualAsOf"));
        let (spend_since, base_remaining) = if let (Some(rem), Some(as_of)) =
            (manual_rem, manual_as_of)
            && as_of >= cycle_start
        {
            (as_of.format("%Y-%m-%d").to_string(), Some(rem))
        } else if rollover_months > 0 {
            (
                rolling_window_start_day(cycle_start, rollover_months, reset_day),
                None,
            )
        } else {
            (cycle_start.format("%Y-%m-%d").to_string(), None)
        };

        if effective_limit.is_none() && base_remaining.is_none() {
            continue;
        }

        let agg = ledgers.get(key_name);
        let used_usd: f64 = agg
            .map(|a| {
                a.daily_cost
                    .iter()
                    .filter(|(day, _)| day.as_str() >= spend_since.as_str())
                    .map(|(_, cost)| *cost)
                    .sum()
            })
            .unwrap_or(0.0);
        let exhausted = agg.is_some_and(|a| a.exhausted_until.is_some());
        let remaining_usd = if exhausted {
            0.0
        } else if let Some(base) = base_remaining {
            (base - used_usd).max(0.0)
        } else {
            (effective_limit.unwrap_or(0.0) - used_usd).max(0.0)
        };
        let limit_out = effective_limit.map(round2);
        let used_out = if base_remaining.is_some()
            && let Some(lim) = effective_limit
        {
            round2((lim - remaining_usd).max(used_usd))
        } else {
            round2(used_usd)
        };
        let remaining_out = round2(remaining_usd);
        let reset_at = cycle_end.format("%Y-%m-%dT%H:%M:%SZ").to_string();

        let mut window = Map::new();
        window.insert("key".into(), json!("api_credits"));
        window.insert("label".into(), json!("API credits"));
        window.insert("usedPercent".into(), Value::Null);
        window.insert("remainingPercent".into(), Value::Null);
        window.insert("resetAt".into(), json!(reset_at));
        window.insert("windowMinutes".into(), Value::Null);
        window.insert("used".into(), json!(used_out));
        window.insert("limit".into(), json!(limit_out));
        window.insert("unit".into(), json!("USD"));
        window.insert("kind".into(), json!("balance"));
        window.insert("remaining".into(), json!(remaining_out));
        if rollover_months == 0 {
            window.insert("expiresAt".into(), json!(reset_at));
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
                    "email": "jared@sittingmongoose.party",
                    "monthlyLimitUsd": 200.0,
                    "rolloverMonths": 0,
                    "resetDayOfMonth": 1
                },
                {
                    "keyName": "openai_gmail",
                    "accountId": "codex:gmail",
                    "provider": "codex",
                    "email": "sittingmongoose@gmail.com",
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
                    "email": "sittingmongoose@gmail.com",
                    "monthlyLimitUsd": 100.0,
                    "rolloverMonths": 12,
                    "grantStartMonth": "2026-11",
                    "resetDayOfMonth": 1
                },
                {
                    "keyName": "muse_main",
                    "accountId": "muse:usage",
                    "provider": "muse",
                    "email": "sittingmongoose@gmail.com",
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
                "claude_party": {"daily": {"2026-12-09": {"costUsd": 12.34}, "2026-11-28": {"costUsd": 99.0}}},
                "openai_gmail": {"daily": {"2026-12-09": {"costUsd": 5.0}}},
                "gemini_gmail": {"daily": {"2026-11-20": {"costUsd": 10.0}, "2026-12-09": {"costUsd": 2.5}}},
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
            row("claude:party", "claude", "jared@sittingmongoose.party"),
            row("claude:gmail", "claude", "sittingmongoose@gmail.com"),
            row("codex:gmail", "codex", "sittingmongoose@gmail.com"),
            row(
                "antigravity:profile:gmail",
                "antigravity",
                "sittingmongoose@gmail.com",
            ),
            row("muse:usage", "muse", "sittingmongoose@gmail.com"),
        ];
        credits.attach_rows(&mut rows);

        // Claude party: $12.34 + $0.66 = $13.00 used in Dec (Nov $99 ignored), $187 left, expires Jan 1.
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
        assert_eq!(claude_win["resetAt"], "2027-01-01T00:00:00Z");
        assert_eq!(claude_win["expiresAt"], "2027-01-01T00:00:00Z");

        // Unconfigured Claude account gets NO invented api_credits window.
        assert!(
            rows[1]["windows"]
                .as_array()
                .is_some_and(|w| !w.iter().any(|x| x["key"] == "api_credits"))
        );

        // Codex prorated limit ($145 - $5 = $140 left).
        let codex_win = rows[2]["windows"]
            .as_array()
            .and_then(|w| w.iter().find(|x| x["key"] == "api_credits"));
        let Some(codex_win) = codex_win else {
            panic!("missing codex api_credits");
        };
        assert_eq!(codex_win["limit"], 145.0);
        assert_eq!(codex_win["used"], 5.0);
        assert_eq!(codex_win["remaining"], 140.0);

        // Antigravity 12m rollover: Nov + Dec = $200 limit, $12.50 used across Nov+Dec, $187.50 left, no expiresAt.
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

        // Muse configured entry attaches cleanly.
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
    fn provider_reported_window_wins_and_exhaustion_zeroes_remaining() {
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
                    "email": "sittingmongoose@gmail.com",
                    "monthlyLimitUsd": 50.0,
                    "rolloverMonths": 0,
                    "resetDayOfMonth": 1
                },
                {
                    "keyName": "claude_me",
                    "accountId": "claude:me",
                    "provider": "claude",
                    "email": "sittingmongoose@me.com",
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
            "email": "sittingmongoose@gmail.com",
            "windows": [
                {"key": "api_credits", "label": "API credits", "kind": "balance", "unit": "USD", "remaining": 77.5}
            ]
        });
        let mut claude_row = row("claude:me", "claude", "sittingmongoose@me.com");
        credits.attach_row(&mut muse_row);
        credits.attach_row(&mut claude_row);

        // Provider-reported Muse api_credits is kept untouched and not duplicated.
        let muse_wins: Vec<&Value> = muse_row["windows"]
            .as_array()
            .map(|ws| ws.iter().filter(|w| w["key"] == "api_credits").collect())
            .unwrap_or_default();
        assert_eq!(muse_wins.len(), 1);
        assert_eq!(muse_wins[0]["remaining"], 77.5);

        // Exhausted Claude key reports $0 remaining.
        let claude_win = claude_row["windows"]
            .as_array()
            .and_then(|ws| ws.iter().find(|w| w["key"] == "api_credits"));
        let Some(claude_win) = claude_win else {
            panic!("missing exhausted claude api_credits");
        };
        assert_eq!(claude_win["remaining"], 0.0);
    }
}
