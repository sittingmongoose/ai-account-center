use crate::account_usage::{
    Desktop, api_credits,
    coordinator::{FailoverCoordinator, FailoverDeps, UsageHost},
    dashboard, rows,
    sources::{Credential, Source},
};
use crate::antigravity_quota::{Cooldowns, QuotaService, Read};
use aac_api::home::{HomeContext, HomeZone};
use aac_views::{
    home::fed::{self, Request},
    js_json,
};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future,
    pin::Pin,
    sync::Arc,
};

const NOW: &str = "2026-11-02T00:00:00.000Z";
const NOW_MS: i64 = 1_793_577_600_000;
const RESET: &str = "2026-11-04T07:00:00.000Z";
const MISSING_AMOUNT: &str = "Unavailable";

fn percent(key: &str, label: &str, used: f64, minutes: u32) -> Value {
    json!({"key": key, "label": label, "usedPercent": used, "windowMinutes": minutes,
        "kind": "rate_limit", "resetAt": RESET})
}

fn five_hour() -> Value {
    percent("gemini-5h", "Gemini Models · 5-hour", 21.0, 300)
}

fn weekly() -> Value {
    percent("gemini-weekly", "Gemini Models · Weekly", 32.0, 10080)
}

fn extra_pool() -> Value {
    percent(
        "gemini-argon-wtu-weekly",
        "Gemini 4 Argon · Weekly",
        66.5,
        10080,
    )
}

fn with(mut window: Value, flags: Value) -> Value {
    for (key, value) in flags.as_object().expect("flags") {
        window[key] = value.clone();
    }
    window
}

fn pools(windows: Vec<Value>) -> Value {
    json!({"status": "ok", "windows": windows})
}

fn not_read() -> Value {
    json!({"status": "unavailable", "reason": "Antigravity limits could not be read in time."})
}

async fn antigravity(name: &str, replies: &[(i64, Value)]) -> Value {
    let (_dir, root) = super::antigravity::tests::saved_login(
        name,
        &format!("{name}@antigravity.example.test"),
        name,
    );
    let state = crate::antigravity_runtime::read_state(&root).expect("registry");
    let record = &state.profiles[0];
    let ask = crate::antigravity_agy::ProfileAsk {
        profile_id: &record.id,
        email: &record.email,
        identity_key: &record.identity_key,
        credential_revision: &record.credential.fingerprint,
    };
    let mut service = QuotaService::default();
    let mut cooldowns = Cooldowns::default();
    let mut shown = Vec::new();
    for (now, reply) in replies {
        let mut worker = |_: &str| -> Option<Value> {
            Some(crate::antigravity_agy::snapshot(&ask, Some(reply), *now))
        };
        let read = Read {
            ccs: &root,
            state: &state,
            live: None,
            now: *now,
        };
        shown = service.get_accounts(&read, &mut worker, &mut cooldowns, false);
    }
    let row = shown.pop().expect("one saved profile");
    super::antigravity::tests::row_with_other_computers_down(&root, row, NOW_MS).await
}

struct AnsweringComputer {
    identity: &'static str,
    plan: &'static str,
    email: String,
    windows: Vec<Value>,
}

impl FailoverDeps for AnsweringComputer {
    fn transport<'a>(
        &'a self,
        _host: &'a UsageHost,
        request: &'a Value,
    ) -> Pin<Box<dyn Future<Output = Result<Value, ()>> + Send + 'a>> {
        Box::pin(async move {
            Ok(if request["action"] == "inventory" {
                json!({"version": 1, "action": "inventory", "candidates": [{
                    "locator": "1".repeat(64), "selectors": ["discover"], "revision": "2".repeat(64),
                    "identity": {"kind": self.identity, "key": "3".repeat(64)},
                    "email": self.email, "plan": self.plan
                }]})
            } else {
                json!({"version": 1, "action": "collect", "candidate": request["candidate"],
                "failureCode": null, "sample": {
                    "status": "ok", "email": self.email, "plan": self.plan,
                    "sampledAt": NOW, "fetchedAt": NOW, "windows": self.windows
                }})
            })
        })
    }

    fn hosts<'a>(&'a self) -> Pin<Box<dyn Future<Output = Vec<UsageHost>> + Send + 'a>> {
        Box::pin(async { Vec::new() })
    }

    fn now(&self) -> f64 {
        NOW_MS as f64
    }
}

fn source(provider: &str) -> Source {
    Source {
        id: format!("{provider}:usage"),
        provider: provider.to_owned(),
        platform: "ubuntu".to_owned(),
        ssh_host: None,
        label: None,
        email: None,
        credential: Credential::Discover,
        created_at: None,
        created_by: None,
        discovered_key: None,
    }
}

async fn from_computer(name: &str, provider: &str, windows: Vec<Value>) -> Value {
    let (identity, plan) = if provider == "muse" {
        ("muse-team", "Pro")
    } else {
        ("cursor-subject", "ultra")
    };
    let dir = tempfile::tempdir().expect("temporary root");
    let root = dir.path().canonicalize().expect("canonical root");
    let source = source(provider);
    let coordinator = FailoverCoordinator::new(
        Arc::new(AnsweringComputer {
            identity,
            plan,
            email: format!("{name}@{provider}.example.test"),
            windows,
        }),
        super::tests::collection_owners(),
    );
    let (host, host_label) = super::source_host(&source.platform, None);
    let mut row = coordinator
        .collect(
            &super::failover::additional_target(&root, &source, false),
            &rows::additional(&source, &host, &host_label, None),
        )
        .await;
    rows::owner_email(&mut row, &source);
    row
}

fn muse_windows(five_hour: Value, weekly: Value) -> Vec<Value> {
    let bucket = |used: f64, minutes: f64, flags: Value| {
        with(
            json!({"used_percent": used, "resets_at": RESET, "window_duration_mins": minutes}),
            flags,
        )
    };
    aac_agent::desktop_usage::normalize_muse(&json!({"subs_usage": {
        "window": bucket(21.0, 300.0, five_hour), "weekly": bucket(32.0, 10_080.0, weekly)
    }}))
}

fn cursor_windows(unlimited_plan: bool, individual_usage: Value) -> Vec<Value> {
    aac_agent::desktop_usage::cursor_normalize_legacy(&json!({
        "isUnlimited": unlimited_plan, "billingCycleEnd": RESET, "individualUsage": individual_usage
    }))
}

fn extra_usage_window(fields: Value) -> Value {
    with(
        json!({"key": "extra_usage", "label": "Extra usage", "kind": "extra_usage",
            "usedPercent": null, "remainingPercent": null, "resetAt": RESET, "expiresAt": null,
            "windowMinutes": null, "used": null, "limit": null, "remaining": null, "unit": "USD"}),
        fields,
    )
}

fn balance_window(remaining: f64, flags: Value) -> Value {
    with(
        json!({"key": "prepaid_balance", "label": "Prepaid balance", "kind": "balance",
            "usedPercent": null, "remainingPercent": null, "resetAt": null, "expiresAt": RESET,
            "windowMinutes": null, "used": null, "limit": null, "remaining": remaining, "unit": "USD"}),
        flags,
    )
}

fn claude_with_windows(name: &str, windows: Vec<Value>) -> Value {
    rows::claude(
        &json!({"id": name, "email": format!("{name}@claude.example.test")}),
        Desktop::Mac,
        Some(
            &json!({"status": "ok", "plan": "max", "planClass": "max", "sampledAt": NOW,
            "fetchedAt": NOW, "windows": windows}),
        ),
        None,
    )
    .expect("claude row")
}

fn claude_with_extra_usage(name: &str, fields: Value) -> Value {
    claude_with_windows(
        name,
        vec![
            percent("five_hour", "5-hour usage", 21.0, 300),
            extra_usage_window(fields),
        ],
    )
}

async fn collected() -> Vec<(&'static str, Value)> {
    let earlier = NOW_MS - 3_600_000;
    let live = || pools(vec![five_hour(), weekly()]);
    let no_quota = || json!({"status": "no_quota_plan"});
    let signed_out = || json!({"status": "needs_sign_in", "reason": "Sign in with Google to see Antigravity limits."});
    let off = json!({"enabled": false});
    let unlimited = json!({"unlimited": true});
    let off_and_unlimited = json!({"enabled": false, "unlimited": true});
    let mut rows = Vec::new();
    for (name, replies) in [
        ("live", vec![(NOW_MS, live())]),
        ("cached", vec![(earlier, live()), (NOW_MS, not_read())]),
        ("failed", vec![(NOW_MS, not_read())]),
        ("no-quota", vec![(NOW_MS, no_quota())]),
        ("signed-out", vec![(NOW_MS, signed_out())]),
        ("live-credits", vec![(NOW_MS, live())]),
        (
            "cached-credits",
            vec![(earlier, live()), (NOW_MS, not_read())],
        ),
        ("failed-credits", vec![(NOW_MS, not_read())]),
        ("no-quota-credits", vec![(NOW_MS, no_quota())]),
        ("signed-out-credits", vec![(NOW_MS, signed_out())]),
        ("second-live", vec![(NOW_MS, live())]),
        ("second-failed", vec![(NOW_MS, not_read())]),
        ("second-no-quota", vec![(NOW_MS, no_quota())]),
        (
            "extra-pool",
            vec![(NOW_MS, pools(vec![five_hour(), weekly(), extra_pool()]))],
        ),
        ("only-extra-pool", vec![(NOW_MS, pools(vec![extra_pool()]))]),
        (
            "one-unlimited",
            vec![(
                NOW_MS,
                pools(vec![with(five_hour(), unlimited.clone()), weekly()]),
            )],
        ),
        (
            "all-unlimited",
            vec![(
                NOW_MS,
                pools(vec![
                    with(five_hour(), unlimited.clone()),
                    with(weekly(), unlimited.clone()),
                ]),
            )],
        ),
        (
            "one-off",
            vec![(
                NOW_MS,
                pools(vec![with(five_hour(), off.clone()), weekly()]),
            )],
        ),
        (
            "one-off-and-unlimited",
            vec![(
                NOW_MS,
                pools(vec![with(five_hour(), off_and_unlimited.clone()), weekly()]),
            )],
        ),
    ] {
        rows.push((name, antigravity(name, &replies).await));
    }
    let live_row = rows
        .iter()
        .find(|(name, _)| *name == "live")
        .map(|(_, row)| row.clone())
        .expect("live row");
    let older = |name: &str, windows: Vec<Value>| {
        let mut row = live_row.clone();
        let object = row.as_object_mut().expect("antigravity row");
        object.remove("quotaMethod");
        object.insert("id".into(), json!(format!("antigravity:profile:{name}")));
        object.insert(
            "label".into(),
            json!(format!("{name}@antigravity.example.test")),
        );
        object.insert(
            "email".into(),
            json!(format!("{name}@antigravity.example.test")),
        );
        object.insert("sampledAt".into(), json!(NOW));
        object.insert("fetchedAt".into(), json!(NOW));
        object.insert("windows".into(), json!(windows));
        if let Some(capabilities) = object
            .get_mut("capabilities")
            .and_then(Value::as_object_mut)
        {
            capabilities.insert("antigravityProfileId".into(), json!(name));
            capabilities.insert("antigravityHostIds".into(), json!(["ubuntu"]));
        }
        row
    };
    rows.push((
        "older-live-credits",
        older("older-live-credits", Vec::new()),
    ));
    rows.push((
        "older-pools",
        older(
            "older-pools",
            vec![
                json!({"key": "cli-gemini-weekly", "label": "Gemini Models · Weekly",
                    "usedPercent": 63.0, "windowMinutes": 10080, "kind": "rate_limit", "resetAt": RESET}),
                json!({"key": "cli-alpha-weekly", "label": "Alpha Models · Weekly",
                    "usedPercent": 72.0, "windowMinutes": 10080, "kind": "rate_limit", "resetAt": RESET}),
                json!({"key": "cli-beta-weekly", "label": "Beta Models · Weekly",
                    "usedPercent": 82.0, "windowMinutes": 10080, "kind": "rate_limit", "resetAt": RESET}),
            ],
        ),
    ));
    rows.push((
        "older-pools-labelled",
        older(
            "older-pools-labelled",
            vec![
                json!({"key": "cli-gemini-weekly", "label": "Gemini Models · Weekly",
                    "usedPercent": 63.0, "windowMinutes": 10080, "kind": "rate_limit", "resetAt": RESET}),
                json!({"key": "cli-alpha-weekly", "label": "Alpha Models · Weekly · In T3 (Antigravity CLI)",
                    "usedPercent": 72.0, "windowMinutes": 10080, "kind": "rate_limit", "resetAt": RESET}),
                json!({"key": "cli-beta-weekly", "label": "Beta Models · Weekly · In T3 (Antigravity CLI)",
                    "usedPercent": 82.0, "windowMinutes": 10080, "kind": "rate_limit", "resetAt": RESET}),
            ],
        ),
    ));
    let both_services = |name: &str| {
        let mut row = live_row.clone();
        let object = row.as_object_mut().expect("antigravity row");
        object.insert("id".into(), json!(format!("antigravity:profile:{name}")));
        object.insert(
            "label".into(),
            json!(format!("{name}@antigravity.example.test")),
        );
        object.insert(
            "email".into(),
            json!(format!("{name}@antigravity.example.test")),
        );
        object.insert("sampledAt".into(), json!(NOW));
        object.insert("fetchedAt".into(), json!(NOW));
        object.insert(
            "windows".into(),
            json!([
                {"key": "cli-gemini-argon-wtu-weekly", "label": "Gemini 4 Argon · Weekly · In T3 (Antigravity CLI)",
                    "usedPercent": 66.5, "windowMinutes": 10080, "kind": "rate_limit", "resetAt": RESET},
                {"key": "gemini-argon-wtu-weekly", "label": "Gemini 4 Argon · Weekly · In the Antigravity app",
                    "usedPercent": 12.5, "windowMinutes": 10080, "kind": "rate_limit", "resetAt": RESET},
            ]),
        );
        if let Some(capabilities) = object
            .get_mut("capabilities")
            .and_then(Value::as_object_mut)
        {
            capabilities.insert("antigravityProfileId".into(), json!(name));
        }
        row
    };
    rows.push((
        "same-model-both-services",
        both_services("same-model-both-services"),
    ));

    let weighted = |key: &str, label: &str, used: f64, limit: f64, percent: f64, minutes: f64| {
        json!({"key": key, "label": label, "kind": "rate_limit", "unit": "weighted tokens",
            "usedPercent": percent, "remainingPercent": 100.0 - percent, "resetAt": null, "expiresAt": null,
            "windowMinutes": minutes, "used": used, "limit": limit, "remaining": null, "enabled": true})
    };
    rows.push((
        "muse-weighted-tokens",
        from_computer(
            "muse-weighted-tokens",
            "muse",
            vec![
                weighted(
                    "window",
                    "5-hour",
                    79_938_587_900.0,
                    1_600_000_000_000.0,
                    5.0,
                    300.0,
                ),
                weighted(
                    "weekly",
                    "Weekly",
                    4_323_329_364_180.0,
                    4_800_000_000_000.0,
                    90.07,
                    10_080.0,
                ),
            ],
        )
        .await,
    ));
    let limited = json!({});
    for (name, five_hour, weekly) in [
        ("muse-limited", &limited, &limited),
        ("muse-limited-credits", &limited, &limited),
        ("muse-exhausted-credits", &limited, &limited),
        ("muse-unlimited", &unlimited, &unlimited),
        ("muse-unlimited-credits", &unlimited, &unlimited),
        ("muse-one-unlimited", &unlimited, &limited),
        ("muse-one-off", &off, &limited),
        ("muse-off-and-unlimited", &off_and_unlimited, &unlimited),
    ] {
        let windows = muse_windows(five_hour.clone(), weekly.clone());
        rows.push((name, from_computer(name, "muse", windows).await));
    }
    let mut unknown_windows = muse_windows(limited.clone(), limited.clone());
    unknown_windows.push(json!({
        "key": "api_credits", "label": "API credits", "kind": "balance", "unit": "USD"
    }));
    rows.push((
        "muse-unknown-credits",
        from_computer("muse-unknown-credits", "muse", unknown_windows).await,
    ));
    let no_session = tempfile::tempdir().expect("temporary root");
    rows.push((
        "muse-signed-out",
        super::web_sessions::collect_muse(
            no_session.path(),
            None,
            &super::web_sessions::WebSessionState::default(),
            &source("muse"),
            NOW_MS,
            false,
        )
        .await
        .expect("muse row"),
    ));

    let plan = || json!({"totalPercentUsed": 25, "autoPercentUsed": 10, "apiPercentUsed": 40});
    let spent = |flags: &Value| with(json!({"used": 1234}), flags.clone());
    let spent_of = |flags: &Value| with(json!({"used": 1234, "limit": 2000}), flags.clone());
    let spent_with_left = |flags: &Value| {
        with(
            json!({"used": 1234, "limit": 2000, "remaining": 766}),
            flags.clone(),
        )
    };
    for (name, unlimited_plan, usage) in [
        ("cursor-limited", false, json!({"plan": plan()})),
        ("cursor-unlimited", true, json!({"plan": plan()})),
        (
            "cursor-one-unlimited",
            false,
            json!({"plan": {"totalPercentUsed": 25}, "onDemand": {"totalPercentUsed": 5, "unlimited": true}}),
        ),
        (
            "cursor-on-demand-limited",
            false,
            json!({"plan": plan(), "onDemand": spent_of(&limited)}),
        ),
        (
            "cursor-on-demand-limited-remaining",
            false,
            json!({"plan": plan(), "onDemand": spent_with_left(&limited)}),
        ),
        (
            "cursor-on-demand-unlimited",
            false,
            json!({"plan": plan(), "onDemand": spent(&unlimited)}),
        ),
        (
            "cursor-on-demand-off",
            false,
            json!({"plan": plan(), "onDemand": spent_of(&off)}),
        ),
        (
            "cursor-on-demand-off-and-unlimited",
            false,
            json!({"plan": plan(), "onDemand": spent(&off_and_unlimited)}),
        ),
        (
            "cursor-only-money-limited",
            false,
            json!({"onDemand": spent_of(&limited)}),
        ),
        (
            "cursor-only-money-unlimited",
            false,
            json!({"onDemand": spent(&unlimited)}),
        ),
        (
            "cursor-only-money-off-and-unlimited",
            false,
            json!({"onDemand": spent(&off_and_unlimited)}),
        ),
        (
            "cursor-spend-limited",
            false,
            json!({"plan": spent_of(&limited)}),
        ),
        (
            "cursor-spend-limited-remaining",
            false,
            json!({"plan": spent_with_left(&limited)}),
        ),
        (
            "cursor-spend-unlimited",
            false,
            json!({"plan": spent(&unlimited)}),
        ),
        ("cursor-spend-off", false, json!({"plan": spent_of(&off)})),
        (
            "cursor-spend-off-and-unlimited",
            false,
            json!({"plan": spent(&off_and_unlimited)}),
        ),
    ] {
        let windows = cursor_windows(unlimited_plan, usage);
        rows.push((name, from_computer(name, "cursor", windows).await));
    }

    let on_and_unlimited = json!({"enabled": true, "unlimited": true});
    for (name, fields) in [
        (
            "claude-extra-unlimited",
            with(json!({"used": 12.34}), on_and_unlimited.clone()),
        ),
        (
            "claude-extra-unlimited-without-amount",
            with(json!({}), on_and_unlimited.clone()),
        ),
        (
            "claude-extra-off-and-unlimited",
            with(json!({"used": 12.34}), off_and_unlimited.clone()),
        ),
        (
            "claude-extra-limited-remaining",
            json!({"enabled": true, "used": 12.34, "limit": 20.0, "remaining": 7.66,
                "usedPercent": 61.7, "remainingPercent": 38.3}),
        ),
        (
            "claude-extra-percent",
            json!({"enabled": true, "usedPercent": 40.0, "remainingPercent": 60.0}),
        ),
        (
            "claude-extra-percent-and-limit",
            json!({"enabled": true, "usedPercent": 40.0, "remainingPercent": 60.0, "limit": 20.0}),
        ),
    ] {
        rows.push((name, claude_with_extra_usage(name, fields)));
    }
    for (name, fields) in [
        ("claude-only-balance", json!({})),
        ("claude-balance-off", off.clone()),
        ("claude-balance-left-and-limit", json!({"limit": 20.0})),
        (
            "claude-balance-used-and-limit",
            json!({"used": 3.25, "limit": 20.0, "remaining": null}),
        ),
    ] {
        rows.push((
            name,
            claude_with_windows(name, vec![balance_window(12.34, fields)]),
        ));
    }
    for (name, kind, numbers) in money_shapes() {
        for state in ["on", "off", "cached"] {
            let name = Box::leak(format!("money-{name}-{state}").into_boxed_str());
            rows.push((
                name,
                claude_with_windows(name, vec![money_window(kind, numbers.clone(), state)]),
            ));
        }
    }
    for (name, kind, numbers) in [
        ("money-balance-owed", "balance", json!({"remaining": -2.25})),
        ("money-balance-held", "balance", json!({"remaining": 2.25})),
        (
            "money-balance-owed-and-limit",
            "balance",
            json!({"remaining": -2.25, "limit": 20.0}),
        ),
        (
            "money-balance-held-and-limit",
            "balance",
            json!({"remaining": 2.25, "limit": 20.0}),
        ),
        (
            "money-balance-owed-credits",
            "balance",
            json!({"remaining": -2.25, "unit": "credits"}),
        ),
        (
            "money-extra-unlimited-and-percent",
            "extra_usage",
            json!({"usedPercent": 40.0, "remainingPercent": 60.0, "unlimited": true}),
        ),
    ] {
        for state in ["on", "off", "cached"] {
            let name = Box::leak(format!("{name}-{state}").into_boxed_str());
            rows.push((
                name,
                claude_with_windows(name, vec![money_window(kind, numbers.clone(), state)]),
            ));
        }
    }
    for (name, key, label, fields) in [
        (
            "count-reset-allowance",
            "session_reset_allowance",
            "Weekly session reset",
            json!({"remaining": 1, "used": 0, "limit": 1, "unit": "resets"}),
        ),
        (
            "count-reset-left",
            "reset_credits_available",
            "Rate-limit resets available",
            json!({"remaining": 2, "unit": "resets"}),
        ),
        (
            "count-pack",
            "addon-pack-000000000000",
            "Additional credit pack 1",
            json!({"remaining": 7, "used": 3, "limit": 10, "unit": "credits"}),
        ),
    ] {
        let mut window = money_window("balance", fields, "on");
        window["key"] = json!(key);
        window["label"] = json!(label);
        rows.push((name, claude_with_windows(name, vec![window])));
    }
    let mut rolled = claude_with_windows(
        "count-reset-packs",
        vec![with(
            money_window(
                "balance",
                json!({"remaining": 2, "used": 3, "limit": 5, "unit": "packs", "expiresAt": RESET}),
                "on",
            ),
            json!({"key": "reset-packs-weekly", "label": "Weekly reset packs"}),
        )],
    );
    rolled["provider"] = json!("zai");
    rows.push(("count-reset-packs", rolled));
    let mut one_pack = claude_with_windows(
        "count-one-reset-pack",
        vec![with(
            money_window(
                "balance",
                json!({"remaining": 1, "used": 0, "limit": 1, "unit": "packs", "expiresAt": RESET}),
                "on",
            ),
            json!({"key": "reset-packs-weekly", "label": "Weekly reset packs"}),
        )],
    );
    one_pack["provider"] = json!("zai");
    rows.push(("count-one-reset-pack", one_pack));
    for (name, fields) in [
        (
            "count-two-packs",
            json!({"remaining": 2, "used": 0, "unit": "packs"}),
        ),
        ("count-no-resets", json!({"remaining": 0, "unit": "resets"})),
    ] {
        let mut window = money_window("balance", fields, "on");
        window["key"] = json!("reset_credits_available");
        window["label"] = json!("Rate-limit resets available");
        rows.push((name, claude_with_windows(name, vec![window])));
    }
    for (name, kind, numbers) in [
        (
            "money-balance-two-fifty",
            "balance",
            json!({"remaining": 2.5}),
        ),
        (
            "money-balance-twenty",
            "balance",
            json!({"remaining": 20.0}),
        ),
        (
            "money-spend-above-thousand",
            "spend",
            json!({"used": 1234.5, "limit": 2000.0}),
        ),
        (
            "money-balance-half-cent",
            "balance",
            json!({"remaining": 1.005}),
        ),
        (
            "money-usd-meter",
            "rate_limit",
            json!({"used": 7.5, "limit": 45.0, "usedPercent": 16.67, "remainingPercent": 83.33}),
        ),
        (
            "meter-count-45109",
            "rate_limit",
            json!({"used": 45109.83, "limit": 180000.0, "usedPercent": 25.06, "remainingPercent": 74.94,
                "unit": "credits"}),
        ),
        (
            "meter-round-up",
            "rate_limit",
            json!({"used": 999999.0, "limit": 1000000.0, "usedPercent": 99.9, "remainingPercent": 0.1,
                "unit": "credits"}),
        ),
        (
            "meter-restates",
            "rate_limit",
            json!({"used": 21.0, "limit": 100.0, "usedPercent": 21.0, "remainingPercent": 79.0,
                "unit": Value::Null}),
        ),
    ] {
        rows.push((
            name,
            claude_with_windows(name, vec![money_window(kind, numbers, "on")]),
        ));
    }
    for (name, fields) in [
        (
            "money-balance-limit-past",
            json!({"remaining": 7.66, "limit": 1e16}),
        ),
        (
            "money-balance-used-past",
            json!({"remaining": 7.66, "used": 1e16}),
        ),
        (
            "money-balance-zero-limit-percent",
            json!({"remaining": 7.66, "limit": 0.0, "usedPercent": 40.0, "remainingPercent": 60.0}),
        ),
        (
            "money-balance-no-limit-percent",
            json!({"remaining": 7.66, "usedPercent": 40.0, "remainingPercent": 60.0}),
        ),
        (
            "money-balance-limit-and-percent",
            json!({"remaining": 7.66, "limit": 20.0, "usedPercent": 40.0, "remainingPercent": 60.0}),
        ),
    ] {
        rows.push((
            name,
            claude_with_windows(name, vec![money_window("balance", fields, "on")]),
        ));
    }
    for (name, remaining, status) in [
        ("wallet-owed", json!(-2.25), None),
        ("wallet-held", json!(2.25), None),
        ("wallet-unread", Value::Null, Some("unavailable")),
    ] {
        let mut window = json!({"key": "zen-balance", "label": "Wallet", "kind": "balance", "unit": "USD",
            "usedPercent": null, "remainingPercent": null, "resetAt": null, "expiresAt": null,
            "windowMinutes": null, "used": null, "limit": null, "remaining": remaining});
        if let Some(status) = status {
            window["status"] = json!(status);
        }
        rows.push((name, from_computer(name, "cursor", vec![window]).await));
    }
    for (name, key, label, kind, fields) in [
        (
            "r2-credits-eighth",
            "credits_balance",
            "Extra usage credits",
            "balance",
            json!({"unit": "credits", "remaining": 0.125}),
        ),
        (
            "r2-credits-three-eighths",
            "credits_balance",
            "Extra usage credits",
            "balance",
            json!({"unit": "credits", "remaining": 0.375}),
        ),
        (
            "r2-credits-thousand-five",
            "credits_balance",
            "Extra usage credits",
            "balance",
            json!({"unit": "credits", "remaining": 1.005}),
        ),
        (
            "r2-credits-thousand-six",
            "credits_balance",
            "Extra usage credits",
            "balance",
            json!({"unit": "credits", "remaining": 1.006}),
        ),
        (
            "r2-usd-2675",
            "prepaid_balance",
            "Prepaid balance",
            "balance",
            json!({"unit": "USD", "remaining": 2.675}),
        ),
        (
            "r2-usd-2674",
            "prepaid_balance",
            "Prepaid balance",
            "balance",
            json!({"unit": "USD", "remaining": 2.674}),
        ),
        (
            "r2-spend-mistral",
            "api-monthly",
            "API monthly",
            "spend",
            json!({"unit": "USD", "used": 0.094, "limit": 30.0, "usedPercent": 0.31326097333333336}),
        ),
        (
            "r2-vibe-mistral",
            "vibe-monthly",
            "Vibe monthly",
            "rate_limit",
            json!({"unit": "USD", "used": 162.1069, "limit": 300.0, "usedPercent": 54.03563580666667}),
        ),
        (
            "r2-grant-no-left",
            "reset_credit_used_grant_1",
            "Used rate-limit reset grant 1",
            "balance",
            json!({"unit": "resets", "used": 1, "limit": 3}),
        ),
        (
            "r2-meter-off",
            "monthly",
            "Monthly",
            "rate_limit",
            json!({"unit": "credits", "used": 45.0, "limit": 90.0, "usedPercent": 50.0, "enabled": false}),
        ),
        (
            "r2-meter-unlimited",
            "monthly",
            "Monthly",
            "rate_limit",
            json!({"unit": "credits", "used": 45.0, "limit": 90.0, "usedPercent": 50.0, "unlimited": true}),
        ),
        (
            "r2-percent-half",
            "weekly",
            "Weekly",
            "rate_limit",
            json!({"usedPercent": 12.345}),
        ),
        (
            "r2-percent-neighbour",
            "weekly",
            "Weekly",
            "rate_limit",
            json!({"usedPercent": 12.346}),
        ),
        (
            "r2-meter-empty-unit",
            "monthly",
            "Monthly",
            "rate_limit",
            json!({"unit": "", "used": 21.0, "limit": 50.0, "usedPercent": 42.0}),
        ),
    ] {
        let mut window = money_window(kind, fields, "on");
        window["key"] = json!(key);
        window["label"] = json!(label);
        if window["unit"] == json!("USD") && key == "weekly" {
            window["unit"] = Value::Null;
        }
        rows.push((name, claude_with_windows(name, vec![window])));
    }
    rows
}

fn money_shapes() -> Vec<(&'static str, &'static str, Value)> {
    let left = json!({"remaining": 7.66});
    let limit = json!({"limit": 20.0});
    let used = json!({"used": 3.25});
    let percent = json!({"usedPercent": 40.0, "remainingPercent": 60.0});
    let mut shapes = Vec::new();
    for (kind, short) in [
        ("balance", "balance"),
        ("spend", "spend"),
        ("extra_usage", "extra"),
    ] {
        let mut named = |name: &str, numbers: Value| {
            let name: &'static str = Box::leak(format!("{short}-{name}").into_boxed_str());
            shapes.push((name, kind, numbers));
        };
        named("left", left.clone());
        named("left-and-limit", with(left.clone(), limit.clone()));
        named("used", used.clone());
        named("used-and-limit", with(used.clone(), limit.clone()));
        named("percent", percent.clone());
        named("percent-and-limit", with(percent.clone(), limit.clone()));
        named("limit", limit.clone());
        named("nothing", json!({}));
    }
    shapes.push((
        "balance-left-and-used",
        "balance",
        with(left.clone(), used.clone()),
    ));
    shapes.push((
        "spend-left-and-used-and-limit",
        "spend",
        with(with(left.clone(), used.clone()), limit.clone()),
    ));
    shapes.push(("extra-left-and-percent", "extra_usage", with(left, percent)));
    shapes
}

fn money_window(kind: &str, numbers: Value, state: &str) -> Value {
    let mut window = json!({
        "key": "money", "label": "Money", "kind": kind, "unit": "USD",
        "usedPercent": null, "remainingPercent": null, "resetAt": null, "expiresAt": null,
        "windowMinutes": null, "used": null, "limit": null, "remaining": null,
        "enabled": true,
    });
    for (key, number) in numbers.as_object().expect("numbers") {
        window[key] = number.clone();
    }
    match state {
        "off" => window["enabled"] = json!(false),
        "cached" => {
            window["status"] = json!("cached");
            window["sampledAt"] = json!(NOW);
        }
        _ => {}
    }
    window
}

fn credits_for(rows: &[(&'static str, Value)]) -> api_credits::ApiCredits {
    let dir = tempfile::tempdir().expect("temporary root");
    std::fs::create_dir(dir.path().join("api-credits-ledger")).expect("ledger");
    let accounts: Vec<Value> = rows
        .iter()
        .filter(|(name, _)| name.ends_with("-credits"))
        .map(|(name, row)| {
            json!({"keyName": name, "accountId": null, "provider": row["provider"],
                "email": row["email"], "monthlyLimitUsd": 50, "rolloverMonths": 0, "resetDayOfMonth": 14})
        })
        .collect();
    aac_files::share::write_atomically(
        dir.path(),
        "api-credits-config.json",
        &json!({"version": 1, "accounts": accounts}).to_string(),
        0o600,
    )
    .expect("credits");
    aac_files::share::write_atomically(
        &dir.path().join("api-credits-ledger"),
        "odroid.json",
        &json!({
            "version": 1,
            "host": "odroid",
            "accounts": {},
            "exhaustedUntil": {"muse-exhausted-credits": "2026-11-14T00:00:00Z"}
        })
        .to_string(),
        0o600,
    )
    .expect("ledger state");
    api_credits::load_from_dir(dir.path(), NOW_MS)
}

struct Surface {
    accounts: Vec<Value>,
    view: Value,
    details: Vec<Value>,
}

fn home(rows: Vec<Value>, credits: &api_credits::ApiCredits) -> Surface {
    let mut rows = rows;
    credits.attach_rows(&mut rows);
    let sample = dashboard::build(
        Desktop::Mac,
        true,
        dashboard::Input {
            rows,
            visibility: &dashboard::empty_visibility(),
            visibility_available: true,
            refresh_seconds: 60,
            lifecycle: &dashboard::Lifecycle::default(),
            signins: None,
            server: None,
            logins_step3: false,
        },
    )
    .expect("dashboard");
    let held = fed::prepare_dashboard(
        &js_json::write(&sample.dashboard),
        &js_json::write(&sample.facts),
    )
    .expect("held dashboard");
    let context = HomeContext {
        now: NOW_MS,
        time_zone: "America/New_York".into(),
        platform: "mac".into(),
        interval_seconds: 60,
        username: String::new(),
        host: String::new(),
        format_probe: [
            "-1,234.57",
            "1.23M",
            "-$1,234.50",
            "Jan 5, 12:07 AM",
            "1:07 PM",
            "Mon, Jan 5, 1:07 PM",
            "Jan 5",
            "_abB",
        ]
        .map(str::to_owned)
        .to_vec(),
        zone: HomeZone {
            from: 1_783_209_600_000,
            to: 1_828_137_600_000,
            offsets: vec![
                [1_783_209_600_000, -240],
                [1_793_512_800_000, -300],
                [1_805_007_600_000, -240],
                [1_825_567_200_000, -300],
            ],
        },
    };
    let request = || Request {
        dashboard: &held,
        antigravity: &Value::Null,
        profiles: &Value::Null,
        profiles_text: b"null",
        context: Some(&context),
        now: NOW_MS,
        updated_at: NOW,
    };
    let answer: Value =
        serde_json::from_slice(&fed::respond(request()).expect("home")).expect("home json");
    let accounts = answer["dashboard"]["accounts"]
        .as_array()
        .expect("accounts")
        .clone();
    let details = accounts
        .iter()
        .map(|row| {
            let id = row["id"].as_str().expect("id");
            serde_json::to_value(fed::details(request(), id).expect("details"))
                .expect("details json")
        })
        .collect();
    Surface {
        accounts,
        view: answer["view"].clone(),
        details,
    }
}

fn cell_text(cell: &Value) -> String {
    if cell["hasValue"] == true {
        format!("{}%", cell["valueText"].as_str().expect("value"))
    } else {
        cell["naText"].as_str().expect("missing text").to_owned()
    }
}

fn antigravity_case(name: String, names: &[&str], ids: &[String], home: &Surface) -> Value {
    let section = home.view["sections"]
        .as_array()
        .expect("sections")
        .iter()
        .find(|section| section["id"] == "antigravity")
        .expect("antigravity section");
    let columns: Vec<Value> = section["columns"]
        .as_array()
        .expect("columns")
        .iter()
        .map(|column| json!([column["key"], column["shortLabel"]]))
        .collect();
    let mut cells = Map::new();
    for (name, id) in names.iter().zip(ids) {
        let row = section["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .find(|row| row["id"] == json!(id))
            .expect("home row");
        let texts: Vec<String> = row["cells"]
            .as_array()
            .expect("cells")
            .iter()
            .map(cell_text)
            .collect();
        cells.insert((*name).into(), json!(texts));
    }
    json!({"name": name, "rows": names, "columns": columns, "cells": cells})
}

fn usage_case(name: &str, home: &Surface) -> Value {
    let account = &home.accounts[0];
    let details = &home.details[0];
    let window_key = |shown: &Value| {
        shown["key"]
            .as_str()
            .and_then(|key| key.strip_prefix(&format!("{}|", account["id"].as_str()?)))
            .expect("window key")
            .to_owned()
    };
    let list = |field: &str| details[field].as_array().cloned().unwrap_or_default();
    let meters: Vec<Value> = list("meters")
        .iter()
        .map(|meter| {
            json!({
                "key": window_key(meter),
                "text": cell_text(meter),
                "amount": meter.get("amount").and_then(Value::as_str).unwrap_or(""),
            })
        })
        .collect();
    let amounts: Vec<Value> = list("amounts")
        .iter()
        .map(|amount| {
            let words = |field: &str| amount[field].as_str().expect("amount text");
            let beside: Vec<&str> = words("sub").split(" · ").collect();
            let limit = beside.iter().find(|part| part.starts_with("of "));
            let numbers: Vec<&str> = beside
                .iter()
                .copied()
                .filter(|part| names_an_amount(part))
                .collect();
            let text: Vec<&str> = [words("value"), words("unit")]
                .into_iter()
                .chain(limit.copied())
                .filter(|part| !part.is_empty())
                .collect();
            json!({
                "key": window_key(amount),
                "text": text.join(" "),
                "unlimitedBeside": beside.contains(&"Unlimited"),
                "resetBeside": beside.iter().any(|part| part.starts_with("Resets ")),
                "offBeside": beside.contains(&"Off"),
                "numbers": numbers,
                "estimateBeside": beside.contains(&"Estimate")
            })
        })
        .collect();
    let mut case = json!({"name": name, "meters": meters, "amounts": amounts});
    let card = home.view["cards"]
        .as_array()
        .expect("cards")
        .iter()
        .find(|card| card["accountId"] == account["id"]);
    if let Some(card) = card {
        case["note"] = card["note"].clone();
        case["row"] = json!(collapsed(account, &meters, &amounts));
    }
    case
}

fn names_an_amount(part: &str) -> bool {
    let counted = part.starts_with(|first: char| first == '$' || first.is_ascii_digit());
    let ends = [" left", " used", " spent"];
    part.starts_with("Limit ")
        || counted && (part.contains(" of ") || ends.iter().any(|end| part.ends_with(end)))
}

fn money_glances(window: &Value) -> bool {
    if window["key"] == "api_credits" {
        return false;
    }
    if window["enabled"] == false || window["unlimited"] == true {
        return true;
    }
    let number = |field: &str| {
        window[field]
            .as_f64()
            .is_some_and(|value| value.is_finite())
    };
    number("remaining")
        || number("used")
        || number("limit")
        || number("usedPercent")
        || number("remainingPercent")
}

fn collapsed(account: &Value, meters: &[Value], amounts: &[Value]) -> Vec<Value> {
    let windows = account["windows"].as_array().expect("windows");
    let shown = |entry: &dyn Fn(&Value) -> Option<Value>| -> Vec<Value> {
        windows.iter().filter_map(entry).take(3).collect()
    };
    let named = |list: &[Value], window: &Value| {
        list.iter()
            .find(|shown| shown["key"] == window["key"])
            .cloned()
    };
    let rates = shown(&|window| {
        named(meters, window)
            .or_else(|| {
                named(amounts, window).filter(|_| {
                    !matches!(
                        window["kind"].as_str(),
                        Some("balance" | "spend" | "extra_usage")
                    )
                })
            })
            .map(|entry| json!({"key": entry["key"], "text": entry["text"]}))
    });
    if !rates.is_empty() {
        return rates;
    }
    shown(&|window| {
        if !money_glances(window) {
            return None;
        }
        let amount = named(amounts, window)?;
        let text = amount["text"].as_str()?;
        let numbers = if text == "Off" {
            amount["numbers"][0].as_str().unwrap_or("")
        } else {
            text
        };
        let shown = if window["enabled"] == false {
            if numbers == MISSING_AMOUNT || numbers.is_empty() {
                "Off".to_owned()
            } else {
                format!("{numbers} · Off")
            }
        } else if amount["unlimitedBeside"] == true {
            if text == MISSING_AMOUNT {
                "Unlimited".to_owned()
            } else {
                format!("{text} · Unlimited")
            }
        } else {
            text.to_owned()
        };
        Some(json!({"key": amount["key"], "text": shown}))
    })
}

async fn made_table() -> Value {
    let collected = collected().await;
    let credits = credits_for(&collected);
    let row = |name: &str| {
        collected
            .iter()
            .find(|(known, _)| *known == name)
            .map(|(_, row)| row.clone())
            .expect("known row")
    };
    let mut groups: Vec<Vec<&str>> = Vec::new();
    for status in ["live", "cached", "failed", "no-quota", "signed-out"] {
        for name in [status.to_owned(), format!("{status}-credits")] {
            let name = collected
                .iter()
                .map(|(known, _)| *known)
                .find(|known| *known == name)
                .expect("known row");
            groups.push(vec![name]);
            for beside in ["second-live", "second-failed", "second-no-quota"] {
                groups.push(vec![name, beside]);
            }
        }
    }
    groups.extend([
        vec!["failed-credits", "signed-out-credits"],
        vec!["failed", "no-quota", "signed-out"],
        vec!["extra-pool"],
        vec!["extra-pool", "failed"],
        vec!["extra-pool", "failed-credits"],
        vec!["extra-pool", "live"],
        vec!["extra-pool", "no-quota"],
        vec!["only-extra-pool"],
        vec!["only-extra-pool", "failed-credits"],
        vec!["one-unlimited"],
        vec!["one-unlimited", "failed"],
        vec!["one-unlimited", "live"],
        vec!["all-unlimited"],
        vec!["all-unlimited", "failed"],
        vec!["one-off"],
        vec!["one-off", "failed"],
        vec!["one-off-and-unlimited"],
        vec!["older-live-credits"],
        vec!["older-live-credits", "live"],
        vec!["older-pools"],
        vec!["older-pools", "live"],
        vec!["older-pools", "failed"],
        vec!["older-pools-labelled"],
        vec!["same-model-both-services"],
    ]);
    let mut sent = Map::new();
    let mut keep = |name: &str, shown: &Value| match sent.get(name) {
        Some(before) => assert_eq!(before, shown, "{name} differs between cases"),
        None => {
            sent.insert(name.into(), shown.clone());
        }
    };
    let mut antigravity = Vec::new();
    for names in &groups {
        let own: Vec<Value> = names.iter().map(|name| row(name)).collect();
        let ids: Vec<String> = own
            .iter()
            .map(|row| row["id"].as_str().expect("id").to_owned())
            .collect();
        let home = home(own, &credits);
        for (name, id) in names.iter().zip(&ids) {
            let shown = home
                .accounts
                .iter()
                .find(|row| row["id"] == json!(id))
                .expect("sent row");
            keep(name, shown);
        }
        antigravity.push(antigravity_case(names.join(" + "), names, &ids, &home));
    }
    let mut usage = Vec::new();
    for (name, own) in &collected {
        if own["provider"] == "antigravity" {
            continue;
        }
        let home = home(vec![own.clone()], &credits);
        keep(name, &home.accounts[0]);
        usage.push(usage_case(name, &home));
    }
    let banked = banked_account(&row("live"));
    let home = home(vec![banked], &credits);
    keep("banked-two", &home.accounts[0]);
    usage.push(usage_case("banked-two", &home));
    json!({"now": NOW, "rows": sent, "antigravity": antigravity, "usage": usage})
}

/// One Antigravity account whose sample carries two banked resets, one claimable and one not, so
/// both bars are compared on the row the dashboard now serves.
fn banked_account(live: &Value) -> Value {
    let mut row = live.clone();
    let object = row.as_object_mut().expect("antigravity row");
    object.insert("id".into(), json!("antigravity:profile:banked-two"));
    object.insert(
        "label".into(),
        json!("banked-two@antigravity.example.test"),
    );
    object.insert(
        "email".into(),
        json!("banked-two@antigravity.example.test"),
    );
    if let Some(capabilities) = object
        .get_mut("capabilities")
        .and_then(Value::as_object_mut)
    {
        capabilities.insert("antigravityProfileId".into(), json!("banked-two"));
    }
    crate::account_usage::banked::put(
        &mut row,
        Some(&json!({
            "readAtMs": NOW_MS,
            "resets": [
                {"resetId": "one", "remaining": 2, "claimable": true,
                 "buckets": ["gemini-weekly"], "label": "Weekly reset",
                 "expiresAtMs": NOW_MS + 604_800_000},
                {"resetId": "two", "remaining": 1, "claimable": false,
                 "reason": "usage-below-threshold"}
            ]
        })),
        NOW_MS,
    );
    row
}

fn one_line_each(table: &Value, words: &Value) -> String {
    let lines = |entries: Vec<String>| entries.join(",\n    ");
    let named = |field: &str| {
        lines(
            table[field]
                .as_object()
                .expect("rows")
                .iter()
                .map(|(name, row)| format!("{}: {row}", json!(name)))
                .collect(),
        )
    };
    let listed = |field: &str| {
        lines(
            table[field]
                .as_array()
                .expect("cases")
                .iter()
                .map(Value::to_string)
                .collect(),
        )
    };
    format!(
        "{{\n  \"now\": {},\n  \"trayWords\": {words},\n  \"rows\": {{\n    {}\n  }},\n  \"antigravity\": [\n    {}\n  ],\n  \"usage\": [\n    {}\n  ]\n}}\n",
        table["now"],
        named("rows"),
        listed("antigravity"),
        listed("usage")
    )
}

fn amounts_on_home(table: &Value) -> BTreeSet<&str> {
    table["usage"]
        .as_array()
        .expect("usage cases")
        .iter()
        .flat_map(|case| case["amounts"].as_array().expect("amounts"))
        .flat_map(|amount| {
            let numbers = amount["numbers"].as_array().expect("numbers");
            std::iter::once(&amount["text"]).chain(numbers)
        })
        .filter_map(Value::as_str)
        .collect()
}

fn differences(table: &Value, made: &Value) -> Vec<String> {
    let mut different = Vec::new();
    for part in ["now", "rows", "antigravity", "usage"] {
        let (saved, fresh) = (named_entries(&table[part]), named_entries(&made[part]));
        for name in saved.keys().chain(fresh.keys()).collect::<BTreeSet<_>>() {
            let text = |entries: &BTreeMap<String, Value>| {
                entries
                    .get(name)
                    .map_or_else(|| "nothing".to_owned(), Value::to_string)
            };
            if saved.get(name) != fresh.get(name) {
                different.push(format!(
                    "{part} {name}: made {}, the table says {}",
                    text(&fresh),
                    text(&saved)
                ));
            }
        }
    }
    different
}

fn named_entries(part: &Value) -> BTreeMap<String, Value> {
    match part {
        Value::Object(rows) => rows
            .iter()
            .map(|(name, row)| (name.clone(), row.clone()))
            .collect(),
        Value::Array(cases) => cases
            .iter()
            .map(|case| (case["name"].as_str().unwrap_or("").to_owned(), case.clone()))
            .collect(),
        single => BTreeMap::from([(String::new(), single.clone())]),
    }
}

#[tokio::test]
async fn the_trays_table_is_what_the_producers_send_and_home_shows() {
    let table: Value = serde_json::from_str(include_str!(
        "../../../../../tests/fixtures/tray-shared-rows.json"
    ))
    .expect("shared table");
    let made = made_table().await;
    let different = differences(&table, &made);
    assert!(
        different.is_empty(),
        "tests/fixtures/tray-shared-rows.json is not what the dashboard makes:\n{}\nmade:\n{}",
        different.join("\n"),
        one_line_each(&made, &table["trayWords"])
    );
}

#[tokio::test]
async fn every_own_word_of_a_tray_replaces_a_word_home_shows() {
    let table: Value = serde_json::from_str(include_str!(
        "../../../../../tests/fixtures/tray-shared-rows.json"
    ))
    .expect("shared table");
    let made = made_table().await;
    let shown = amounts_on_home(&made);
    for tray in ["mac", "windows"] {
        let words = table["trayWords"]["amounts"][tray]
            .as_object()
            .expect("words");
        for (home, own) in words {
            assert!(
                shown.contains(home.as_str()),
                "{tray}: Home never shows {home}"
            );
            assert_ne!(json!(home), *own, "{tray}: {home} needs no entry");
        }
    }
}
