//! D7 Home spec: every case of tests/spec/views/home/cases.json (the dashboard's own JS tests, recorded, plus the
//! synthetic zone and decline cases) built by `aac_views::home::build` from the case's envelope (its inputs and the
//! presentation facts `homeReadInput` computed for them). A built view must match the recorded bytes exactly.
//! Only cases named in declines.json may decline, for the listed reason.
use aac_api::home::HomeContext;
use aac_status::read_context::Envelope;
use aac_views::home::memo::Memos;
use aac_views::home::{FedInput, build, build_fed};
use aac_views::js::Ranks;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Deserialize)]
struct Table {
    version: u32,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    dashboard: serde_json::Value,
    profiles: serde_json::Value,
    antigravity: serde_json::Value,
    ctx: serde_json::Value,
    presentation: serde_json::Value,
    #[serde(default)]
    expected: Option<String>,
}

fn spec_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/spec/views/home")
}

#[test]
fn zai_hides_empty_pack_summaries_and_keeps_individual_records() {
    let account = serde_json::json!({
        "windows": [
            {"key": aac_num::zai_windows::ResetPackKind::FiveHour.key(), "label": "Available 5-hour reset packs", "remaining": 0},
            {"key": aac_num::zai_windows::ResetPackKind::Weekly.key(), "label": "Available weekly reset packs", "remaining": null},
            {"key": "reset-pack-positive", "label": "Available reset packs", "remaining": 2},
            {"key": "pack-spent", "label": "Individual pack", "remaining": 0, "expiresAt": "2026-11-01T00:00:00Z"},
            {"key": "pack-adjustment", "label": "Individual pack adjustment", "remaining": -2.5},
            {"key": "usage-4", "label": "Search", "used": 0, "unit": "requests"},
        ]
    });
    let account = account.as_object().expect("account object");
    let visible = aac_views::home::windows::visible(Some("zai"), account).expect("Z.ai windows");
    let keys: Vec<_> = visible.iter().filter_map(|window| window.key()).collect();
    assert_eq!(
        keys,
        [
            "reset-pack-positive",
            "pack-spent",
            "pack-adjustment",
            "usage-4"
        ]
    );
    let qwen = aac_views::home::windows::visible(Some("qwen"), account).expect("Qwen windows");
    assert_eq!(qwen.len(), 6);
}

#[test]
fn home_fable_names_the_pro_entitlement_in_a_mixed_section() -> Result<(), String> {
    let text = std::fs::read_to_string(spec_dir().join("cases.json")).map_err(|e| e.to_string())?;
    let table: Table = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let mut case = table
        .cases
        .into_iter()
        .find(|c| c.name == "guards#1")
        .ok_or("guards#1 is missing")?;
    for (label, class, expected) in [
        ("Max 20x", serde_json::json!("pro"), "Not on plan"),
        ("Claude Pro", serde_json::Value::Null, "Not on plan"),
        ("Future plan", serde_json::Value::Null, "Not reported"),
        ("Pro", serde_json::json!("max"), "Not reported yet"),
    ] {
        let account = &mut case.dashboard["accounts"][1];
        account["plan"] = serde_json::json!(label);
        account["planClass"] = class;
        account["status"] = serde_json::json!("ok");
        let view = build(envelope_of(&case)?).map_err(|decline| format!("{decline:?}"))?;
        let section = view
            .sections
            .iter()
            .find(|s| s.id == "claude")
            .ok_or("Claude")?;
        let column = section
            .columns
            .iter()
            .position(|c| c.key == "seven_day_fable")
            .ok_or("Fable column")?;
        let row = section
            .rows
            .iter()
            .find(|r| r.id == "claude:2")
            .ok_or("Pro row")?;
        let cell = &row.cells[column];
        assert_eq!(cell.na_text, expected, "{label}");
        assert!(!cell.has_value, "{label}");
    }
    Ok(())
}

fn envelope_of(case: &Case) -> Result<Envelope, String> {
    serde_json::from_value(serde_json::json!({
        "data": {
            "ctx": case.ctx,
            "dashboard": case.dashboard,
            "profiles": case.profiles,
            "antigravity": case.antigravity,
        },
        "presentation": case.presentation,
    }))
    .map_err(|e| format!("{}: envelope {e}", case.name))
}

fn build_fed_case(
    case: &Case,
) -> Result<Result<aac_api::home::HomeView, aac_views::js::Decline>, String> {
    let ctx = HomeContext::deserialize(&case.ctx).map_err(|e| format!("{}: ctx {e}", case.name))?;
    if let Some(zone) = aac_num::intl::Zone::proven(ctx.zone.from, ctx.zone.to, &ctx.zone.offsets) {
        let dates = case.presentation["dates"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        for (ms, words) in &dates {
            let (Ok(ms), Some(clock), Some(day)) = (
                ms.parse::<i64>(),
                words["clock"].as_str(),
                words["day"].as_str(),
            ) else {
                continue;
            };
            if zone.words(ms).is_some_and(|(c, d)| c != clock || d != day) {
                return Ok(Err(aac_views::js::Decline("zone")));
            }
        }
    }
    let ranks: Ranks = serde_json::from_value(case.presentation["order"].clone())
        .map_err(|e| format!("{}: order {e}", case.name))?;
    let plain = build_fed(FedInput {
        ctx: &ctx,
        dashboard: &case.dashboard,
        profiles: &case.profiles,
        antigravity: &case.antigravity,
        ranks: Arc::new(ranks.clone()),
        updated_at: None,
        memos: None,
    });
    let memos = Memos::default();
    let fed = |ctx: &HomeContext, memos: Option<&Memos>| {
        build_fed(FedInput {
            ctx,
            dashboard: &case.dashboard,
            profiles: &case.profiles,
            antigravity: &case.antigravity,
            ranks: Arc::new(ranks.clone()),
            updated_at: None,
            memos,
        })
    };
    let equal =
        |a: &Result<aac_api::home::HomeView, aac_views::js::Decline>,
         b: &Result<aac_api::home::HomeView, aac_views::js::Decline>| match (a, b) {
            (Ok(a), Ok(b)) => serde_json::to_string(a).ok() == serde_json::to_string(b).ok(),
            (Err(a), Err(b)) => a == b,
            _ => false,
        };
    for round in ["filling", "kept"] {
        if !equal(&plain, &fed(&ctx, Some(&memos))) {
            return Err(format!(
                "{}: the {round} memo build differs from the plain one",
                case.name
            ));
        }
    }
    let mut deltas: Vec<i64> = vec![60_000, 7_200_000];
    if let Some(zone) = aac_num::intl::Zone::proven(ctx.zone.from, ctx.zone.to, &ctx.zone.offsets)
        && let Some((clock, _)) = zone.words(ctx.now)
        && let Some(minutes) = clock_minutes(&clock)
    {
        deltas.push((1440 - minutes) * 60_000 + 1_000);
    }
    let mut latest_reset: Option<i64> = None;
    for account in case.dashboard["accounts"].as_array().into_iter().flatten() {
        for window in account["windows"].as_array().into_iter().flatten() {
            if let Some(text) = window["resetAt"].as_str()
                && let Some(ms) = case.presentation["epochs"][text].as_i64()
            {
                latest_reset = Some(latest_reset.map_or(ms, |held: i64| held.max(ms)));
            }
        }
    }
    if let Some(reset) = latest_reset
        && reset >= ctx.now
    {
        deltas.push(reset - ctx.now + 60_000);
    }
    for delta in deltas {
        let mut moved = ctx.clone();
        moved.now = ctx.now + delta;
        if !equal(&fed(&moved, None), &fed(&moved, Some(&memos))) {
            return Err(format!(
                "{}: at now + {delta} ms the memo build differs from the plain one",
                case.name
            ));
        }
    }
    Ok(plain)
}

fn clock_minutes(clock: &str) -> Option<i64> {
    let (hour, rest) = clock.split_once(':')?;
    let (minute, meridiem) = rest.split_once(' ')?;
    let mut hour: i64 = hour.parse().ok()?;
    let minute: i64 = minute.parse().ok()?;
    match meridiem {
        "PM" if hour != 12 => hour += 12,
        "AM" if hour == 12 => hour = 0,
        _ => {}
    }
    Some(hour * 60 + minute)
}

fn first_difference(want: &str, got: &str) -> String {
    let at = want
        .char_indices()
        .zip(got.chars())
        .find(|((_, a), b)| a != b)
        .map(|((i, _), _)| i)
        .unwrap_or(want.len().min(got.len()));
    let from = want[..at]
        .char_indices()
        .rev()
        .nth(80)
        .map_or(0, |(i, _)| i);
    let tail = |s: &str| {
        s.get(from..)
            .unwrap_or("")
            .chars()
            .take(200)
            .collect::<String>()
    };
    format!(
        "at byte {at}\n  js:   {}\n  rust: {}",
        tail(want),
        tail(got)
    )
}

#[test]
fn every_home_case_is_equal_or_declined_as_listed() -> Result<(), String> {
    let read = |name: &str| {
        std::fs::read_to_string(spec_dir().join(name)).map_err(|e| format!("{name}: {e}"))
    };
    let table: Table =
        serde_json::from_str(&read("cases.json")?).map_err(|e| format!("cases.json: {e}"))?;
    assert_eq!(table.version, 1, "cases.json version");
    let declines: BTreeMap<String, String> =
        serde_json::from_str(&read("declines.json")?).map_err(|e| format!("declines.json: {e}"))?;
    let mut failures = Vec::new();
    let mut seen_declines = BTreeMap::new();
    let (mut built, mut declined) = (0, 0);
    let dump = std::env::var_os("HOME_SPEC_DUMP");
    let mut dumped = serde_json::Map::new();
    for case in &table.cases {
        let result = build(envelope_of(case)?);
        match (result, declines.get(&case.name)) {
            (Ok(view), None) => {
                let got = serde_json::to_string(&view).map_err(|e| e.to_string())?;
                if dump.is_some() {
                    dumped.insert(case.name.clone(), got.clone().into());
                }
                match &case.expected {
                    Some(want) if *want == got => built += 1,
                    Some(want) => failures.push(format!(
                        "{}: differs {}",
                        case.name,
                        first_difference(want, &got)
                    )),
                    None => {
                        failures.push(format!("{}: built a view where the JS throws", case.name))
                    }
                }
            }
            (Ok(_), Some(word)) => failures.push(format!(
                "{}: built, but declines.json says {word}",
                case.name
            )),
            (Err(word), Some(want)) if word.0 == want => {
                declined += 1;
                seen_declines.insert(word.0, ());
            }
            (Err(word), want) => failures.push(format!(
                "{}: declined {} (declines.json: {want:?})",
                case.name, word.0
            )),
        }
    }
    if let Some(path) = dump {
        std::fs::write(
            path,
            serde_json::to_string_pretty(&dumped).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
    }
    for name in declines.keys() {
        if !table.cases.iter().any(|c| &c.name == name) {
            failures.push(format!("declines.json names {name}, which is not a case"));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} cases failed:\n{}",
        failures.len(),
        table.cases.len(),
        failures.join("\n")
    );
    assert!(table.cases.len() >= 100, "only {} cases", table.cases.len());
    assert!(
        built * 4 >= table.cases.len() * 3,
        "only {built} of {} cases built",
        table.cases.len()
    );
    println!(
        "{built} built equal, {declined} declined as listed ({} decline words)",
        seen_declines.len()
    );
    Ok(())
}

#[test]
fn every_home_case_is_equal_or_declined_through_the_fed_path() -> Result<(), String> {
    let text = std::fs::read_to_string(spec_dir().join("cases.json")).map_err(|e| e.to_string())?;
    let table: Table = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let mut failures = Vec::new();
    let mut words: BTreeMap<&str, usize> = BTreeMap::new();
    let mut built = 0;
    let dump = std::env::var_os("HOME_SPEC_FED_DUMP");
    let mut dumped = serde_json::Map::new();
    for case in &table.cases {
        match build_fed_case(case)? {
            Ok(view) => {
                let got = serde_json::to_string(&view).map_err(|e| e.to_string())?;
                if dump.is_some() {
                    dumped.insert(case.name.clone(), got.clone().into());
                }
                match &case.expected {
                    Some(want) if *want == got => built += 1,
                    Some(want) => failures.push(format!(
                        "{}: differs {}",
                        case.name,
                        first_difference(want, &got)
                    )),
                    None => {
                        failures.push(format!("{}: built a view where the JS throws", case.name))
                    }
                }
            }
            Err(word) => *words.entry(word.0).or_default() += 1,
        }
    }
    if let Some(path) = dump {
        std::fs::write(
            path,
            serde_json::to_string_pretty(&dumped).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
    }
    assert!(
        failures.is_empty(),
        "{} of {} cases failed through the fed path:\n{}",
        failures.len(),
        table.cases.len(),
        failures.join("\n")
    );
    assert!(
        built * 4 >= table.cases.len() * 3,
        "only {built} of {} cases built through the fed path",
        table.cases.len()
    );
    println!(
        "fed: {built} of {} built equal; declines {words:?}",
        table.cases.len()
    );
    Ok(())
}

#[test]
fn synthetic_provider_reaches_the_registry_and_cards() -> Result<(), String> {
    let text = std::fs::read_to_string(spec_dir().join("cases.json")).map_err(|e| e.to_string())?;
    let table: Table = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let mut case = table
        .cases
        .into_iter()
        .find(|c| c.name == "cursor-plans#1")
        .ok_or("cursor-plans#1 is missing")?;
    let accounts = case.dashboard["accounts"]
        .as_array_mut()
        .ok_or("accounts")?;
    let mut extra = accounts[0].clone();
    extra["id"] = "zz-synthetic:one".into();
    extra["provider"] = "zz-synthetic".into();
    extra["providerLabel"] = "Synthetic".into();
    accounts.push(extra);
    case.presentation["order"]["zz-synthetic:one"] = 1.into();
    let view = serde_json::to_value(build(envelope_of(&case)?).map_err(|d| format!("{d:?}"))?)
        .map_err(|e| e.to_string())?;
    let registry: Vec<&str> = view["registry"]
        .as_array()
        .ok_or("registry")?
        .iter()
        .filter_map(|row| row["id"].as_str())
        .collect();
    let cards: Vec<&str> = view["cards"]
        .as_array()
        .ok_or("cards")?
        .iter()
        .filter_map(|card| card["provider"].as_str())
        .collect();
    assert_eq!(
        registry.last() == Some(&"zz-synthetic"),
        aac_providers::SYNTHETIC
    );
    assert_eq!(registry.len(), aac_providers::dashboard_providers().count());
    let expected: &[&str] = if aac_providers::SYNTHETIC {
        &["cursor", "zz-synthetic"]
    } else {
        &["cursor"]
    };
    assert_eq!(cards, expected);
    Ok(())
}

fn served_status_more_with_a_cached_row(hidden: bool) -> Result<String, String> {
    let text = std::fs::read_to_string(spec_dir().join("cases.json")).map_err(|e| e.to_string())?;
    let table: Table = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let mut case = table
        .cases
        .into_iter()
        .find(|c| c.name == "cursor-plans#1")
        .ok_or("cursor-plans#1 is missing")?;
    let accounts = case.dashboard["accounts"]
        .as_array_mut()
        .ok_or("accounts")?;
    let mut cached = accounts[0].clone();
    cached["id"] = "cursor:two".into();
    cached["status"] = "cached".into();
    cached["hidden"] = hidden.into();
    accounts.push(cached);
    case.presentation["order"]["cursor:two"] = 1.into();
    let view = serde_json::to_value(build(envelope_of(&case)?).map_err(|d| format!("{d:?}"))?)
        .map_err(|e| e.to_string())?;
    view["chrome"]["statusMore"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("no statusMore in {}", view["chrome"]))
}

#[test]
fn the_served_header_counts_only_the_cached_rows_home_shows() -> Result<(), String> {
    assert_eq!(served_status_more_with_a_cached_row(true)?, "live");
    assert_eq!(
        served_status_more_with_a_cached_row(false)?,
        "cached readings"
    );
    Ok(())
}

#[test]
fn a_refused_opencode_go_key_says_so_on_its_card() -> Result<(), String> {
    let text = std::fs::read_to_string(spec_dir().join("cases.json")).map_err(|e| e.to_string())?;
    let table: Table = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let mut case = table
        .cases
        .into_iter()
        .find(|c| c.name == "cursor-plans#1")
        .ok_or("cursor-plans#1 is missing")?;
    let accounts = case.dashboard["accounts"]
        .as_array_mut()
        .ok_or("accounts")?;
    let mut go = accounts[0].clone();
    go["id"] = "opencode-go:acct:2e034ec2".into();
    go["provider"] = "opencode-go".into();
    go["providerLabel"] = "OpenCode Go".into();
    go["label"] = "Key 2e034ec2".into();
    go["email"] = serde_json::Value::Null;
    go["status"] = "needs_sign_in".into();
    go["message"] = "The provider no longer accepts this key; replace it on this account.".into();
    go["windows"] = serde_json::json!([]);
    accounts.push(go);
    case.presentation["order"]["opencode-go:acct:2e034ec2"] = 1000_u64.into();
    let view = serde_json::to_value(build(envelope_of(&case)?).map_err(|d| format!("{d:?}"))?)
        .map_err(|e| e.to_string())?;
    let card = view["cards"]
        .as_array()
        .ok_or("cards")?
        .iter()
        .find(|card| card["accountId"] == "opencode-go:acct:2e034ec2")
        .ok_or("the key's card is missing")?;
    assert_eq!(
        card["note"],
        "The provider no longer accepts this key; replace it on this account."
    );
    Ok(())
}

#[test]
fn every_opencode_go_account_is_its_own_card() -> Result<(), String> {
    let text = std::fs::read_to_string(spec_dir().join("cases.json")).map_err(|e| e.to_string())?;
    let table: Table = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let mut case = table
        .cases
        .into_iter()
        .find(|c| c.name == "cursor-plans#1")
        .ok_or("cursor-plans#1 is missing")?;
    let accounts = case.dashboard["accounts"]
        .as_array_mut()
        .ok_or("accounts")?;
    let template = accounts[0].clone();
    for (rank, (id, label, live)) in [
        ("opencode-go:acct:2e034ec2", "Account 3", false),
        ("opencode-go:acct:52f3251b", "Account 2", true),
    ]
    .into_iter()
    .enumerate()
    {
        let mut go = template.clone();
        go["id"] = id.into();
        go["provider"] = "opencode-go".into();
        go["providerLabel"] = "OpenCode Go".into();
        go["email"] = serde_json::Value::Null;
        go["label"] = label.into();
        if !live {
            go["status"] = "unavailable".into();
            go["message"] = "Account usage is temporarily unavailable.".into();
            go["windows"] = serde_json::json!([]);
        }
        accounts.push(go);
        case.presentation["order"][id] = (1000 + rank as u64).into();
    }
    let view = serde_json::to_value(build(envelope_of(&case)?).map_err(|d| format!("{d:?}"))?)
        .map_err(|e| e.to_string())?;
    let go: Vec<&serde_json::Value> = view["cards"]
        .as_array()
        .ok_or("cards")?
        .iter()
        .filter(|card| card["provider"] == "opencode-go")
        .collect();
    let ids: Vec<&str> = go.iter().filter_map(|c| c["accountId"].as_str()).collect();
    assert_eq!(
        ids,
        ["opencode-go:acct:2e034ec2", "opencode-go:acct:52f3251b"]
    );
    assert_eq!(go[0]["identity"], "Account 3");
    assert_eq!(go[1]["identity"], "Account 2");
    assert_eq!(go[0]["meters"].as_array().map(Vec::len), Some(0));
    assert_eq!(go[0]["note"], "Account usage is temporarily unavailable.");
    assert!(go[1]["meters"].as_array().is_some_and(|m| !m.is_empty()));
    Ok(())
}

#[test]
fn mistral_card_shows_vibe_meter_and_api_spend_side_line() -> Result<(), String> {
    let text = std::fs::read_to_string(spec_dir().join("cases.json")).map_err(|e| e.to_string())?;
    let table: Table = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let mut case = table
        .cases
        .into_iter()
        .find(|c| c.name == "cursor-plans#1")
        .ok_or("cursor-plans#1 is missing")?;
    let accounts = case.dashboard["accounts"]
        .as_array_mut()
        .ok_or("accounts")?;
    let mut mistral = accounts[0].clone();
    let reset = mistral["windows"][0]["resetAt"].clone();
    mistral["id"] = "mistral:acct:11111111".into();
    mistral["provider"] = "mistral".into();
    mistral["providerLabel"] = "Mistral Vibe".into();
    mistral["label"] = "Mistral Vibe".into();
    mistral["email"] = serde_json::Value::Null;
    mistral["plan"] = "Individual".into();
    mistral["status"] = "ok".into();
    mistral["windows"] = serde_json::json!([
        {
            "key": "vibe-monthly",
            "label": "Vibe monthly",
            "kind": "rate_limit",
            "usedPercent": 6.25,
            "remainingPercent": 93.75,
            "resetAt": reset,
            "windowMinutes": null,
            "used": 18.75,
            "limit": 300.0,
            "unit": "USD"
        },
        {
            "key": "api-monthly",
            "label": "API monthly",
            "kind": "spend",
            "usedPercent": 12.5,
            "remainingPercent": 87.5,
            "resetAt": reset,
            "windowMinutes": null,
            "used": 3.75,
            "limit": 30.0,
            "unit": "USD"
        }
    ]);
    accounts.push(mistral);
    case.presentation["order"]["mistral:acct:11111111"] = 1000_u64.into();
    let view = serde_json::to_value(build(envelope_of(&case)?).map_err(|d| format!("{d:?}"))?)
        .map_err(|e| e.to_string())?;
    let card = view["cards"]
        .as_array()
        .ok_or("cards")?
        .iter()
        .find(|card| card["provider"] == "mistral")
        .ok_or("mistral card missing")?;
    assert_eq!(card["label"], "Mistral Vibe");
    assert_eq!(card["plan"], "Individual");
    let meters = card["meters"].as_array().ok_or("meters")?;
    assert_eq!(meters.len(), 1, "only Vibe monthly is a headline meter bar");
    assert_eq!(meters[0]["label"], "Vibe monthly");
    assert_eq!(meters[0]["valueText"], "6.25");
    assert_eq!(meters[0]["amount"], "18.75 of 300 USD");
    let amounts = card["amounts"].as_array().ok_or("amounts")?;
    assert_eq!(amounts.len(), 1, "API monthly is the smaller side line");
    assert_eq!(amounts[0]["label"], "API monthly");
    assert_eq!(amounts[0]["value"], "$3.75");
    assert_eq!(amounts[0]["unit"], "of $30.00 spent");
    assert!(
        amounts[0]["sub"]
            .as_str()
            .is_some_and(|s| s.starts_with("Resets ")),
        "{}",
        amounts[0]
    );
    Ok(())
}

#[test]
fn nexus_cards_render_healthy_at_limit_and_unavailable_states() -> Result<(), String> {
    let text = std::fs::read_to_string(spec_dir().join("cases.json")).map_err(|e| e.to_string())?;
    let table: Table = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let mut case = table
        .cases
        .into_iter()
        .find(|c| c.name == "cursor-plans#1")
        .ok_or("cursor-plans#1 is missing")?;
    let accounts = case.dashboard["accounts"]
        .as_array_mut()
        .ok_or("accounts")?;
    let template = accounts[0].clone();
    let reset = template["windows"][0]["resetAt"].clone();

    let mut healthy = template.clone();
    healthy["id"] = "nexus:acct:11111111".into();
    healthy["provider"] = "nexus".into();
    healthy["providerLabel"] = "Nexus".into();
    healthy["label"] = "Home".into();
    healthy["email"] = "home@example.test".into();
    healthy["plan"] = "pro".into();
    healthy["status"] = "ok".into();
    healthy["windows"] = serde_json::json!([
        {
            "key": "5h",
            "label": "5 hours",
            "kind": "rate_limit",
            "usedPercent": 12.5,
            "remainingPercent": 87.5,
            "resetAt": reset,
            "windowMinutes": 300.0
        },
        {
            "key": "monthly",
            "label": "Monthly",
            "kind": "rate_limit",
            "usedPercent": 3.25,
            "remainingPercent": 96.75,
            "resetAt": reset,
            "windowMinutes": null
        }
    ]);

    let mut at_limit = healthy.clone();
    at_limit["id"] = "nexus:acct:22222222".into();
    at_limit["label"] = "Work".into();
    at_limit["email"] = "work@example.test".into();
    at_limit["windows"] = serde_json::json!([
        {
            "key": "5h",
            "label": "5 hours",
            "kind": "rate_limit",
            "usedPercent": 100.0,
            "remainingPercent": 0.0,
            "resetAt": reset,
            "windowMinutes": 300.0
        },
        {
            "key": "monthly",
            "label": "Monthly",
            "kind": "rate_limit",
            "usedPercent": 62.0,
            "remainingPercent": 38.0,
            "resetAt": reset,
            "windowMinutes": null
        }
    ]);

    let mut unavailable = healthy.clone();
    unavailable["id"] = "nexus:acct:33333333".into();
    unavailable["label"] = "Backup".into();
    unavailable["email"] = serde_json::Value::Null;
    unavailable["status"] = "unavailable".into();
    unavailable["message"] = "Account usage is temporarily unavailable.".into();
    unavailable["windows"] = serde_json::json!([]);

    accounts.push(healthy);
    accounts.push(at_limit);
    accounts.push(unavailable);
    case.presentation["order"]["nexus:acct:11111111"] = 1000_u64.into();
    case.presentation["order"]["nexus:acct:22222222"] = 1001_u64.into();
    case.presentation["order"]["nexus:acct:33333333"] = 1002_u64.into();

    let view = serde_json::to_value(build(envelope_of(&case)?).map_err(|d| format!("{d:?}"))?)
        .map_err(|e| e.to_string())?;
    let cards: Vec<&serde_json::Value> = view["cards"]
        .as_array()
        .ok_or("cards")?
        .iter()
        .filter(|card| card["provider"] == "nexus")
        .collect();
    assert_eq!(cards.len(), 3, "{cards:?}");
    assert_eq!(cards[0]["label"], "Nexus");
    assert_eq!(cards[0]["plan"], "Pro");
    assert_eq!(cards[0]["meters"][0]["label"], "5-hour");
    assert_eq!(cards[0]["meters"][0]["valueText"], "12.5");
    assert_eq!(cards[0]["meters"][1]["label"], "Monthly");
    assert_eq!(cards[0]["meters"][1]["valueText"], "3.25");
    assert_eq!(cards[1]["meters"][0]["valueText"], "100");
    assert_eq!(cards[2]["meters"].as_array().map(Vec::len), Some(0));
    assert_eq!(
        cards[2]["note"],
        "Account usage is temporarily unavailable."
    );
    Ok(())
}

#[test]
fn the_memo_keeps_the_clock_independent_parts_once() -> Result<(), String> {
    let text = std::fs::read_to_string(spec_dir().join("cases.json")).map_err(|e| e.to_string())?;
    let table: Table = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let case = table
        .cases
        .iter()
        .find(|c| c.name == "cursor-plans#1")
        .ok_or("cursor-plans#1 is missing")?;
    let mut ctx = HomeContext::deserialize(&case.ctx).map_err(|e| e.to_string())?;
    let ranks: Ranks =
        serde_json::from_value(case.presentation["order"].clone()).map_err(|e| e.to_string())?;
    let style = aac_num::intl::proven_style(&ctx.format_probe).ok_or("style")?;
    let zone =
        aac_num::intl::Zone::proven(ctx.zone.from, ctx.zone.to, &ctx.zone.offsets).ok_or("zone")?;
    let memos = Memos::default();
    let build = |ctx: &HomeContext, memos: Option<&Memos>| {
        build_fed(FedInput {
            ctx,
            dashboard: &case.dashboard,
            profiles: &case.profiles,
            antigravity: &case.antigravity,
            ranks: Arc::new(ranks.clone()),
            updated_at: None,
            memos,
        })
        .map(|v| serde_json::to_string(&v).unwrap_or_default())
    };
    let first = build(&ctx, Some(&memos)).map_err(|d| d.0.to_string())?;
    assert_eq!(Some(&first), case.expected.as_ref());
    let kept = memos.get(&case.dashboard, &zone, style).len();
    assert!(kept > 0, "nothing kept");
    ctx.now += 7 * 60_000;
    let later = build(&ctx, Some(&memos)).map_err(|d| d.0.to_string())?;
    assert_eq!(memos.get(&case.dashboard, &zone, style).len(), kept);
    assert_eq!(Ok(later), build(&ctx, None).map_err(|d| d.0.to_string()));
    Ok(())
}
