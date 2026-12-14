//! The dashboard sampler's observation projection, shared by the native collector and store route.
use aac_core::{AccountKey, ProviderId};
use aac_store::observe::stored_status;
use aac_store::usage::{API_CREDITS_KEY, AccountObs, Sampled, WindowObs};
use aac_views::decline::Decline;
use serde_json::{Value, json};

const ACCOUNTS: usize = 64;
const WINDOWS: usize = 256;

fn string(value: &Value, max: usize) -> Option<&str> {
    let word = value.as_str()?;
    (!word.is_empty()
        && word.encode_utf16().count() <= max
        && !word.chars().any(|c| c <= '\u{1f}' || c == '\u{7f}'))
    .then_some(word)
}

fn timestamp(value: &Value) -> Result<Option<i64>, Decline> {
    let Some(text) = value.as_str() else {
        return Ok(None);
    };
    let prefix = text.get(..11).unwrap_or("").as_bytes();
    if prefix.len() != 11
        || prefix[4] != b'-'
        || prefix[7] != b'-'
        || prefix[10] != b'T'
        || ![&prefix[..4], &prefix[5..7], &prefix[8..10]]
            .iter()
            .all(|part| part.iter().all(u8::is_ascii_digit))
    {
        return Ok(None);
    }
    aac_views::js::parse_date(text).map_err(|_| Decline::Date)
}

fn number(value: &Value, percent: bool) -> Option<f64> {
    value
        .as_f64()
        .filter(|val| val.is_finite() && (!percent || *val >= 0.0))
}

fn public_key(value: &Value, limit: usize) -> Option<String> {
    let word = string(value, limit).filter(|s| s.is_ascii())?;
    let mut chars = word.bytes();
    if !chars.next().is_some_and(|b| b.is_ascii_alphanumeric())
        || !chars.all(|b| b.is_ascii_alphanumeric() || b"_.:/@-".contains(&b))
        || aac_views::antigravity::display_text(Some(value), limit).is_none()
    {
        return None;
    }
    Some(word.into())
}

fn window(value: &Value, now: i64, cutoff: i64) -> Result<Option<WindowObs>, Decline> {
    if value["status"] == "unavailable" || value["key"] == API_CREDITS_KEY {
        return Ok(None);
    }
    let (Some(key), Some(label)) = (string(&value["key"], 64), string(&value["label"], 80)) else {
        return Ok(None);
    };
    if let Some(clears) = value.get("clears") {
        let Some(clears) = clears.as_array().filter(|rows| rows.len() <= 8) else {
            return Ok(None);
        };
        let mut slugs = std::collections::BTreeSet::new();
        for clear in clears {
            let Some(clear) = clear.as_str().filter(|s| {
                (1..=40).contains(&s.len())
                    && s.bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            }) else {
                return Ok(None);
            };
            if !slugs.insert(clear) {
                return Ok(None);
            }
        }
    }
    let cached = if value["status"] == "cached" {
        let Some(at) = timestamp(&value["sampledAt"])?.filter(|at| (cutoff..=now).contains(at))
        else {
            return Ok(None);
        };
        Some(at)
    } else {
        None
    };
    let kind = value["kind"]
        .as_str()
        .filter(|kind| ["rate_limit", "balance", "spend", "extra_usage"].contains(kind));
    let unit = string(&value["unit"], 40);
    let pool = public_key(&value["poolId"], 128);
    let mut identity = vec![json!(key), json!(kind), json!(unit)];
    if let Some(pool) = &pool {
        identity.push(json!(pool));
    }
    let pool_label = aac_views::antigravity::display_text(value.get("poolLabel"), 80);
    Ok(Some(WindowObs {
        identity: Value::Array(identity).to_string(),
        key: key.into(),
        label: label.into(),
        kind: kind.map(str::to_owned),
        unit: unit.map(str::to_owned),
        used_pct: number(&value["usedPercent"], true),
        remaining_pct: number(&value["remainingPercent"], true),
        used: number(&value["used"], false),
        limit: number(&value["limit"], false),
        remaining: number(&value["remaining"], false),
        reset_at_ms: timestamp(&value["resetAt"])?,
        expires_at_ms: timestamp(&value["expiresAt"])?,
        window_minutes: number(&value["windowMinutes"], false),
        unlimited: value["unlimited"].as_bool(),
        enabled: value["enabled"].as_bool(),
        cached_sampled_at_ms: cached,
        pool_id: pool,
        pool_id_source: value["poolIdSource"]
            .as_str()
            .filter(|source| ["provider-id", "provider-bucket-membership"].contains(source))
            .map(str::to_owned),
        pool_label,
        model_ids: value["modelIds"].as_array().map(|rows| {
            rows.iter()
                .take(64)
                .filter_map(|row| public_key(row, 160))
                .collect()
        }),
    }))
}

fn platform<'a>(value: &'a Value, source: &str) -> Option<&'a str> {
    match value["host"].as_str() {
        Some("mac") => Some("mac"),
        Some("windows" | "alexis") => Some("windows"),
        Some("ubuntu" | "nas1" | "odroid" | "1070ti" | "gtx1070ti") => Some("ubuntu"),
        _ if source.contains("on Windows") => Some("windows"),
        _ if source.contains("on Mac") => Some("mac"),
        _ => value["platform"].as_str(),
    }
}

pub(crate) fn identity(value: &Value) -> Result<AccountKey, Decline> {
    let provider = value["provider"].as_str().ok_or(Decline::Shape)?;
    let provider_id = ProviderId::new(provider).map_err(|_| Decline::Shape)?;
    let id = value["id"].as_str().ok_or(Decline::Shape)?;
    let email = match &value["email"] {
        Value::Null => None,
        Value::String(email) if email.is_ascii() => Some(email.as_str()),
        _ => return Err(Decline::Shape),
    };
    AccountKey::derive(&provider_id, id, email).map_err(|_| Decline::Shape)
}

fn observation(value: &Value, now: i64, cutoff: i64) -> Result<Option<Sampled>, Decline> {
    let identity = identity(value)?;
    let provider = value["provider"].as_str().ok_or(Decline::Shape)?;
    let id = value["id"].as_str().ok_or(Decline::Shape)?;
    let status = stored_status(value["status"].as_str().ok_or(Decline::Shape)?);
    let source = value["source"].as_str().ok_or(Decline::Shape)?;
    let platform = platform(value, source).ok_or(Decline::Shape)?;
    let healthy = status == "ok" || status == "cached";
    let sampled = if healthy {
        match timestamp(&value["sampledAt"])? {
            Some(at) => Some(at),
            None => timestamp(&value["fetchedAt"])?,
        }
    } else {
        Some(now)
    };
    let Some(sampled_at_ms) = sampled.filter(|at| (cutoff..=now).contains(at)) else {
        return Ok(None);
    };
    let mut windows = Vec::new();
    if healthy {
        for row in value["windows"]
            .as_array()
            .ok_or(Decline::Shape)?
            .iter()
            .take(WINDOWS)
        {
            if let Some(window) = window(row, now, cutoff)? {
                windows.push(window);
            }
        }
    }
    fn truncate(s: &str, max: usize) -> Result<String, Decline> {
        if !s.is_ascii() && s.encode_utf16().count() > max {
            return Err(Decline::Shape);
        }
        Ok(s.chars().take(max).collect())
    }
    let item = Sampled {
        account: AccountObs {
            identity: identity.as_str().into(),
            provider: provider.into(),
            account_id: truncate(id, 128)?,
            plan: value["plan"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|s| truncate(s, 80))
                .transpose()?,
            platform: platform.into(),
            source: truncate(source, 120)?,
            status: status.into(),
            is_active: value["isActive"].as_bool().ok_or(Decline::Shape)?,
        },
        sampled_at_ms,
        observed_at_ms: now,
        windows,
        import_ref: None,
    };
    item.validate().map_err(|_| Decline::Shape)?;
    Ok(Some(item))
}

/// Store-facing observations from normalized dashboard accounts, with the sampler's bounds.
/// A caller can delegate if a date requires the TypeScript engine's legacy parser.
pub fn observations(rows: &[Value], now: i64, cutoff: i64) -> Result<Vec<Sampled>, Decline> {
    let mut observations = Vec::new();
    for row in rows.iter().take(ACCOUNTS) {
        if let Some(item) = observation(row, now, cutoff)? {
            observations.push(item);
        }
    }
    Ok(observations)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account_usage::contract::analytics_window;
    use aac_views::antigravity::pool_window_value;

    const NOW: i64 = 1_795_046_400_000;

    fn dashboard_row() -> Value {
        json!({
            "id": "claude:fixture", "provider": "claude", "providerLabel": "Claude",
            "label": "Fixture", "platform": "windows", "source": "fixture", "status": "ok",
            "sampledAt": aac_store::usage::iso(NOW), "isActive": true,
            "windows": [
                {"key": "balance", "label": "Balance", "kind": "balance", "unit": "USD", "remaining": 9},
                {"key": "api_credits", "label": "API credits", "kind": "balance", "unit": "USD", "remaining": 42}
            ]
        })
    }

    #[test]
    fn api_credits_stay_in_details_but_out_of_store_observations() {
        let rows = [dashboard_row()];
        let samples = observations(&rows, NOW, 0).expect("dashboard sample");
        assert_eq!(samples.len(), 1);
        assert_eq!(samples[0].windows.len(), 1);
        assert_eq!(samples[0].windows[0].key, "balance");
        assert_eq!(samples[0].windows[0].remaining, Some(9.0));
        assert_eq!(rows[0]["windows"][1]["remaining"], 42);
    }

    #[test]
    fn api_credits_never_publish_from_live_or_pushed_history() {
        let row = dashboard_row();
        let mut recent = aac_snapshot::history::RecentReadings::new();
        recent.add(std::slice::from_ref(&row), NOW);
        let mut prior = row.clone();
        prior["identity"] = json!(aac_snapshot::js::account_identity(&row));
        prior["sampledAt"] = json!(aac_store::usage::iso(NOW - 60_000));
        prior["windows"][0]["remaining"] = json!(10);
        prior["windows"][1]["unit"] = json!("credits");
        let event = aac_snapshot::SampleEvent {
            accounts: vec![row],
            history: Some(aac_snapshot::history::QuotaHistory::from_value(
                &json!({"records": [prior]}),
            )),
            sampled_at: NOW,
            long_burn: None,
        };
        let (_, history) =
            aac_snapshot::build_snapshot_files(&event, 60.0, Some(&recent), &[], None);
        assert_eq!(history.series.len(), 1);
        assert_eq!(history.series[0].window, "balance");
        assert_eq!(history.series[0].points.len(), 2);
        assert!(
            recent
                .get(&event.accounts[0], &event.accounts[0]["windows"][1])
                .is_empty()
        );
    }

    fn legacy_sample(at: i64) -> Sampled {
        let mut row = dashboard_row();
        row["sampledAt"] = json!(aac_store::usage::iso(at));
        let credits = row["windows"].as_array_mut().expect("windows").remove(1);
        let mut sample = observations(&[row], at, 0).expect("sample").remove(0);
        sample.windows.push(WindowObs {
            identity: aac_snapshot::js::window_identity(&credits),
            key: "api_credits".into(),
            label: "API credits".into(),
            kind: Some("balance".into()),
            unit: Some("USD".into()),
            remaining: Some(42.0),
            ..Default::default()
        });
        sample
    }

    fn replay_sample(engine: &aac_store::engine::Engine, sample: Sampled) {
        let at = sample.sampled_at_ms as u64;
        let payload = aac_store::msgpack::from_json(&json!({"observations": [sample]}))
            .expect("historical sample");
        let mut event = aac_store::event::Event::new("usage.sampled", at, payload);
        event.source_at_ms = Some(at);
        engine
            .commit(aac_store::engine::LogId::Readings, |batch| {
                batch.push(event)
            })
            .expect("replay historical event");
    }

    fn history_fixture() -> (tempfile::TempDir, std::sync::Arc<aac_store::engine::Engine>) {
        let root = tempfile::tempdir().expect("fixture");
        let path = root.path().join("store");
        let engine =
            aac_store::ops::open_engine(path.to_str().expect("path"), None, None).expect("store");
        (root, std::sync::Arc::new(engine))
    }

    #[test]
    fn api_credits_do_not_set_analytics_dates_or_count_as_samples() {
        let (root, engine) = history_fixture();
        let mut first = legacy_sample(NOW - 86_400_000);
        first.windows.remove(0);
        replay_sample(&engine, first);
        let snapshot = json!({"dashboards": [{"platform": "windows", "dashboard": {"accounts": [dashboard_row()]}}]});
        for count in [0, 1] {
            if count == 1 {
                replay_sample(&engine, legacy_sample(NOW));
            }
            for compose in [
                crate::analytics_route::compose,
                crate::analytics_route::compose_json,
            ] {
                let result = compose(
                    engine.clone(),
                    root.path(),
                    Some(&snapshot),
                    &crate::analytics_live::Live::default(),
                    Some("platform=windows&range=7d&tz=UTC"),
                    NOW,
                )
                .expect("Analytics");
                let expected = if count == 0 {
                    Value::Null
                } else {
                    json!(aac_store::usage::iso(NOW))
                };
                assert_eq!(result["history"]["sampleCount"], count);
                assert_eq!(result["accounts"][0]["sampleCount"], count);
                assert_eq!(result["history"]["oldestSampleAt"], expected);
                assert_eq!(result["history"]["collectedSince"], expected);
                assert_eq!(result["range"]["availableFrom"], aac_store::usage::iso(NOW));
            }
        }
        let mut status = legacy_sample(NOW + 60_000);
        status.windows.clear();
        status.account.status = "error".into();
        replay_sample(&engine, status);
        let mut recovered = legacy_sample(NOW + 120_000);
        recovered.windows.remove(0);
        replay_sample(&engine, recovered);
        let history = aac_store::ops::call(
            &engine,
            "historyRecords",
            &json!({
                "fromMs": 0, "toMs": NOW + 120_000, "nowMs": NOW + 120_000, "thinning": {"kind":"none"}
            }).to_string(),
        ).expect("history");
        let states = history
            .as_array()
            .expect("records")
            .iter()
            .map(|row| row["status"].as_str().expect("status"))
            .collect::<Vec<_>>();
        assert_eq!(states, ["ok", "error", "ok"]);
    }

    #[test]
    fn api_credits_cannot_displace_a_balance_in_the_same_history_bucket() {
        let (_root, engine) = history_fixture();
        replay_sample(&engine, legacy_sample(NOW));
        let mut later = legacy_sample(NOW + 60_000);
        later.windows.remove(0);
        later.windows[0].remaining = Some(40.0);
        replay_sample(&engine, later);
        let history = aac_store::ops::call(&engine,"historyRecords",&json!({
            "fromMs":NOW,"toMs":NOW+60_000,"nowMs":NOW+60_000,"thinning":{"kind":"bucket","bucketMs":300_000}
        }).to_string()).expect("history");
        assert_eq!(history[0]["windows"][0]["key"], "balance");
        assert_eq!(history[0]["sampledAt"], aac_store::usage::iso(NOW));
    }

    fn measured_history(engine: &aac_store::engine::Engine) -> Value {
        let mut refs = Vec::new();
        for (at, used) in [(NOW, 12.0), (NOW + 300_000, 24.0)] {
            let mut sample = legacy_sample(at);
            for window in &mut sample.windows {
                window.used_pct = Some(used);
                window.remaining = Some(60.0 - used);
                window.reset_at_ms = Some(NOW + 3_600_000);
            }
            refs = sample
                .windows
                .iter()
                .map(|window| json!({"identity":sample.account.identity,"window":window.identity}))
                .collect();
            replay_sample(engine, sample);
        }
        json!([refs[0], refs[1], refs[0]])
    }

    #[test]
    fn api_credits_explicit_refs_keep_their_positions_in_burn_and_periods() {
        let (_root, engine) = history_fixture();
        let refs = measured_history(&engine);
        let burn = aac_store::ops::call(
            &engine,
            "burnLong",
            &json!({
                "series": refs, "spansMs": [600_000, 3_600_000], "nowMs": NOW+300_000
            })
            .to_string(),
        )
        .expect("burn");
        let periods = aac_store::ops::call(
            &engine,
            "periods",
            &json!({
                "series": refs, "fromMs": 0, "toMs": NOW+300_000
            })
            .to_string(),
        )
        .expect("periods");
        for results in [&burn, &periods] {
            assert_eq!(results.as_array().expect("batch").len(), 3);
            assert_eq!(results[0], results[2]);
            assert_eq!(results[1]["window"], refs[1]["window"]);
        }
        assert_eq!(periods[0]["periods"][0]["maxUsed"], 24.0);
        assert!(
            burn[0]["spans"][0]["coverage"]
                .as_f64()
                .expect("ordinary coverage")
                > 0.0
        );
        assert_eq!(periods[1]["periods"], json!([]));
        for (index, span) in [600_000, 3_600_000].into_iter().enumerate() {
            assert_eq!(
                burn[1]["spans"][index],
                json!({"spanMs":span, "consumed":null, "rate":null,"coverage":0.0,"state":"unknown"})
            );
        }
    }

    #[test]
    fn api_credits_do_not_enter_day_close_on_replay() {
        let (root, engine) = history_fixture();
        measured_history(&engine);
        let before = aac_store::usage::counts(&engine).expect("counts");
        assert_eq!(before["rollup_day"], 2);
        aac_store::usage::close_days(&engine, NOW as u64 + 100_000_000).expect("day close");
        assert_eq!(
            aac_store::usage::counts(&engine).expect("counts")["rollup_day"],
            2
        );
        engine.close().expect("close store");
        drop(engine);
        let (ledger, _) =
            aac_store::log::Log::open(&root.path().join("store/log/ledger"), "ledger", "l")
                .expect("ledger");
        let mut keys = Vec::new();
        ledger
            .read_after(None, |event| {
                if event.event_type == "usage.day_closed" {
                    let payload = aac_store::msgpack::to_json(&event.payload);
                    for series in payload["series"].as_array().expect("closed series") {
                        keys.push(series["window"]["key"].clone());
                    }
                }
                Ok(())
            })
            .expect("read ledger");
        assert_eq!(keys, vec![json!("balance")]);
    }

    #[test]
    fn api_credits_in_an_existing_store_are_hidden_without_deleting_points() {
        use aac_store::usage::{self, HistoryQuery, Thinning};
        use std::sync::Arc;

        let (root, engine) = history_fixture();
        let mut row = dashboard_row();
        replay_sample(&engine, legacy_sample(NOW));
        let before = usage::counts(&engine).expect("counts");
        assert_eq!(before["reading"], 2);
        for (method, args) in [
            ("seriesList", json!({"fromMs": 0, "toMs": NOW})),
            (
                "seriesPoints",
                json!({"fromMs": 0, "toMs": NOW, "resolution": "raw"}),
            ),
            ("usageAt", json!({"t": NOW})),
        ] {
            let reply = aac_store::ops::call(&engine, method, &args.to_string()).expect("usage");
            let series = reply
                .get("series")
                .unwrap_or(&reply)
                .as_array()
                .expect("series");
            assert_eq!(series.len(), 1, "{method}");
            assert_eq!(series[0]["window"]["key"], "balance", "{method}");
        }
        let query = HistoryQuery {
            from_ms: 0,
            to_ms: NOW as u64,
            now_ms: NOW as u64,
            thinning: Thinning::History,
            identities: None,
        };
        let history =
            aac_snapshot::history::QuotaHistory::from_store(&engine, &query).expect("read");
        row["windows"] = json!([]);
        let event = aac_snapshot::SampleEvent {
            accounts: vec![row.clone()],
            history: Some(history),
            sampled_at: NOW,
            long_burn: None,
        };
        let (_, file) = aac_snapshot::build_snapshot_files(&event, 60.0, None, &[], None);
        assert_eq!(file.series.len(), 1);
        assert_eq!(file.series[0].window, "balance");
        assert_eq!(file.series[0].points[0].2, Some(9.0));
        aac_snapshot::exports::write_rollup_exports(
            &engine,
            &event.accounts,
            &[],
            NOW,
            |_, text| {
                assert!(!text.contains("api_credits"));
                assert!(text.contains("\"window\":\"balance\""));
                Ok(())
            },
        )
        .expect("hourly and daily history");
        for account in [row, dashboard_row()] {
            let snapshot = json!({"dashboards": [{"platform": "windows", "dashboard": {"accounts": [account]}}]});
            for compose in [
                crate::analytics_route::compose,
                crate::analytics_route::compose_json,
            ] {
                let analytics = compose(
                    Arc::clone(&engine),
                    root.path(),
                    Some(&snapshot),
                    &crate::analytics_live::Live::default(),
                    Some("platform=windows&range=7d&tz=UTC"),
                    NOW,
                )
                .expect("Analytics");
                assert_eq!(analytics["history"]["status"], "ok");
                let windows = analytics["accounts"][0]["windows"]
                    .as_array()
                    .expect("history windows");
                assert_eq!(windows.len(), 1);
                assert_eq!(windows[0]["key"], "balance");
            }
        }
        assert_eq!(usage::counts(&engine).expect("unchanged counts"), before);
    }

    #[test]
    fn the_1070ti_box_is_ubuntu_under_both_of_its_names() {
        for host in ["1070ti", "gtx1070ti", "ubuntu", "nas1", "odroid"] {
            assert_eq!(
                platform(&json!({ "host": host }), ""),
                Some("ubuntu"),
                "{host}"
            );
        }
        assert_eq!(platform(&json!({ "host": "alexis" }), ""), Some("windows"));
        assert_eq!(platform(&json!({ "host": "mac" }), ""), Some("mac"));
        assert_eq!(platform(&json!({}), "scanned on Windows"), Some("windows"));
        assert_eq!(
            platform(&json!({ "platform": "linux" }), "unknown source"),
            Some("linux")
        );
    }

    #[test]
    fn antigravity_service_failure_keeps_its_column_without_a_store_observation() {
        let cli = json!({
            "key": "cli-gemini-weekly", "label": "Gemini weekly (T3)",
            "poolId": "cli-gemini", "status": "unavailable"
        });
        let app = json!({
            "key": "gemini-weekly", "label": "Gemini weekly (app)",
            "poolId": "app-gemini", "usedPercent": 27
        });
        let visible_cli = pool_window_value(&cli).expect("unavailable CLI column");
        let visible_app = pool_window_value(&app).expect("measured app column");
        let analytics_cli = analytics_window(&visible_cli).expect("Analytics CLI column");
        assert_eq!(analytics_cli["status"], "unavailable");
        assert_eq!(analytics_cli["poolId"], "cli-gemini");
        assert!(analytics_cli["usedPercent"].is_null());
        assert!(
            window(&analytics_cli, 0, 0)
                .expect("store projection")
                .is_none()
        );

        let app_obs = window(&visible_app, 0, 0)
            .expect("store projection")
            .expect("measured app observation");
        assert_eq!(app_obs.used_pct, Some(27.0));
        assert_eq!(app_obs.pool_id.as_deref(), Some("app-gemini"));

        let mut impossible = cli;
        impossible["usedPercent"] = json!(27);
        assert!(pool_window_value(&impossible).is_none());
        assert!(analytics_window(&impossible).is_none());
    }
}
