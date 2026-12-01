//! The Details view composer: `aac-api::details::DetailsView` from the dashboard answer, the page's context and the
//! account id, exactly as view-model.mjs `detailsViewModel` builds it.
//!
//! Server-only: the page parses the view (`aac-api::details`) and draws it. The word groups live in `details.rs` and
//! are wasm-safe; this module only assembles them from the same accounts the Home view reads. While a Claude Open is
//! running the composer declines (`open-progress`) like Home's builder: that line belongs to the page, which draws
//! its own view then.

use super::details::{
    antigravity_plan_facts, antigravity_plan_note, antigravity_service_facts, claude_sign_in_facts,
    claude_sign_in_group, claude_sign_in_note, is_reset_window, reading_group, reset_rows_of,
    resets_mode,
};
use super::windows::{self, MeterOpts, Win};
use super::{Acc, Ctx, account_name, cursor_plan_note, is_max_plan, joined, plan_label, registry};
use crate::decline::Decline;
use crate::js::*;
use crate::spread::truthy;
use aac_api::details::{DetailsView, Fact};
use aac_api::home::HomeContext;
use aac_presentation::read_context::{Context, Envelope};
use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;

/// What one Details request builds from: the page's context, the held dashboard generation, the profiles (each with
/// its `openOperation`), the inventory and the account the page asked for.
pub struct DetailsInput<'a> {
    /// The page's context (`X-AAC-Home-Context`).
    pub ctx: &'a HomeContext,
    /// The dashboard answer as the generation holds it.
    pub dashboard: &'a Value,
    /// The Claude desktop profiles, each with its `openOperation`.
    pub profiles: &'a Value,
    /// The public Antigravity inventory.
    pub antigravity: &'a Value,
    /// The `localeCompare` ranks of the dashboard's account ids and sign-in profiles.
    pub ranks: Arc<Ranks>,
    /// The account id (or provider id) the page asked for.
    pub id: &'a str,
}

/// The finished Details view, or the reason it cannot be proven equal to the browser's.
pub fn build_fed(input: DetailsInput) -> R<DetailsView> {
    let ctx = input.ctx;
    let style = Fmt::proven_style(&ctx.format_probe)?;
    let zone = Fmt::proven_zone(&ctx.zone)?;
    let cx = Ctx {
        fmt: Fmt::fed(input.ranks, style, zone, ctx.now),
        computers: super::server::computers()?,
        updated_at: None,
        memo: None,
    };
    let built = details(
        &cx,
        ctx,
        input.dashboard,
        input.profiles,
        input.antigravity,
        input.id,
    )?;
    if cx.fmt.valid() {
        Ok(built)
    } else {
        Err(Decline("fact"))
    }
}

/// [`build_fed`] from the M3 envelope the shared read dispatch receives (the kit's builder sends it).
pub fn compose_named(envelope: Envelope, id: &str) -> Result<Value, Decline> {
    let view = build_envelope(envelope, id)?;
    serde_json::to_value(view).map_err(|_| Decline::Internal)
}

/// The envelope's data, exactly these keys (see `server::inputs`).
fn inputs(data: &Value) -> R<(HomeContext, &Value, &Value, &Value)> {
    let Some(map) = data.as_object() else {
        return Err(Decline("input"));
    };
    let keys = ["ctx", "dashboard", "profiles", "antigravity"];
    if map.len() != keys.len() || !keys.iter().all(|k| map.contains_key(*k)) {
        return Err(Decline("input"));
    }
    let ctx = HomeContext::deserialize(&map["ctx"]).map_err(|_| Decline("input"))?;
    Ok((
        ctx,
        &map["dashboard"],
        &map["profiles"],
        &map["antigravity"],
    ))
}

fn build_envelope(envelope: Envelope, id: &str) -> R<DetailsView> {
    let (ctx, data, profiles, antigravity) = inputs(&envelope.data)?;
    let style = Fmt::proven_style(&ctx.format_probe)?;
    let cx = Ctx {
        fmt: Fmt::new(
            Context::new(envelope.presentation),
            style,
            Fmt::proven_zone(&ctx.zone)?,
            ctx.now,
        ),
        computers: super::server::computers()?,
        updated_at: None,
        memo: None,
    };
    let built = details(&cx, &ctx, data, profiles, antigravity, id)?;
    if cx.fmt.valid() {
        Ok(built)
    } else {
        Err(Decline("fact"))
    }
}

/// A Claude Open the server reports as running belongs to the page (`server::view`'s rule).
fn open_running(profiles: &Value) -> bool {
    for p in array(Some(profiles)) {
        let op = get(Some(p), "openOperation");
        if matches!(get(Some(p), "id"), Some(Value::String(_)))
            && matches!(op, Some(Value::Object(_) | Value::Array(_)))
            && !["opened", "failed", "blocked_uncertain"]
                .iter()
                .any(|t| is_str(get(op, "state"), t))
        {
            return true;
        }
    }
    false
}

/// The hidden providers the Home view drops (`data.settings.hiddenProviders`).
fn hidden_providers(data: &Value) -> Vec<&str> {
    array(get(
        Some(data).and_then(|d| d.get("settings")),
        "hiddenProviders",
    ))
    .iter()
    .filter_map(|v| match v {
        Value::String(s) if registry().any(|(p, _)| p.id.as_str() == s) => Some(s.as_str()),
        _ => None,
    })
    .collect()
}

/// The Claude launcher row for this profile, as the Home row reads it.
fn launcher<'a>(profiles: &'a Value, profile: &str) -> Option<&'a Value> {
    if profile.is_empty() {
        return None;
    }
    array(Some(profiles))
        .iter()
        .find(|p| !p.is_null() && is_str(get(Some(p), "id"), profile))
}

/// The row's profile: the Home row's own (the Antigravity binding can differ), else the account's capability.
fn row_profile(
    cx: &Ctx,
    account: Acc,
    id: &str,
    every: &[Value],
    antigravity: &Value,
) -> R<String> {
    let profile = match text(account.get("provider")) {
        "claude" => {
            str_field(get(account.get("capabilities"), "claudeProfileId"))?.map(str::to_string)
        }
        "codex" => str_field(get(account.get("capabilities"), "codexProfile"))?.map(str::to_string),
        "antigravity" => {
            let native = super::antigravity::native(cx, every, Some(antigravity))?;
            let bound = native
                .accounts
                .iter()
                .rev()
                .find(|b| b.id == id)
                .map(|b| b.profile.clone());
            match bound {
                Some(p) if !p.is_empty() => Some(p),
                _ => str_field(get(account.get("capabilities"), "antigravityProfileId"))?
                    .map(str::to_string),
            }
        }
        _ => None,
    };
    Ok(profile.unwrap_or_default())
}

/// view-model.mjs `detailsViewModel`.
fn details(
    cx: &Ctx,
    ctx: &HomeContext,
    data: &Value,
    profiles: &Value,
    antigravity: &Value,
    id: &str,
) -> R<DetailsView> {
    if open_running(profiles) {
        return Err(Decline("open-progress"));
    }
    if id.is_empty() {
        return Err(Decline("shape"));
    }
    let accounts = array(get(Some(data), "accounts"));
    let account = accounts
        .iter()
        .find(|a| is_str(get(Some(a), "id"), id))
        .or_else(|| {
            accounts
                .iter()
                .find(|a| is_str(get(Some(a), "provider"), id))
        })
        .and_then(|a| match a {
            Value::Object(m) => Some(m),
            _ => None,
        })
        .ok_or(Decline("shape"))?;
    let provider = text(account.get("provider"));
    let hidden = hidden_providers(data);
    let section_id = if hidden.contains(&provider) {
        ""
    } else {
        match provider {
            "claude" | "codex" | "antigravity" => provider,
            _ => "",
        }
    };
    let capability_profile = str_field(get(account.get("capabilities"), "claudeProfileId"))?
        .or(str_field(get(account.get("capabilities"), "codexProfile"))?)
        .or(str_field(get(
            account.get("capabilities"),
            "antigravityProfileId",
        ))?)
        .unwrap_or_default();
    let profile = {
        let row = row_profile(cx, account, id, accounts, antigravity)?;
        if row.is_empty() {
            capability_profile.to_string()
        } else {
            row
        }
    };
    let state = windows::status_word(account)?;
    let (heading, email_line) = account_name(account, "Account identity unavailable");
    let label = registry()
        .find(|(p, _)| p.id.as_str() == provider)
        .map(|(p, _)| p.label.to_string())
        .unwrap_or_else(|| text(account.get("providerLabel")).to_string());
    let plan = text(account.get("plan"));
    let plan_words = plan_label(plan, Some(provider))?;
    let visible = windows::visible(Some(provider), account)?;
    let meters: Vec<&Win> = visible.iter().filter(|w| windows::is_meter(w)).collect();
    let amounts: Vec<&Win> = visible.iter().filter(|w| !windows::is_meter(w)).collect();
    let meter_views = meters
        .iter()
        .map(|w| {
            let label = windows::full_window_label(Some(provider), w)?;
            windows::meter_view(
                cx,
                account,
                Some(*w),
                MeterOpts {
                    label: &label,
                    ..MeterOpts::default()
                },
            )
        })
        .collect::<R<Vec<_>>>()?;
    let amount_views = amounts
        .iter()
        .map(|w| windows::amount_view(cx, account, w, false))
        .collect::<R<Vec<_>>>()?;
    let balances = amounts
        .iter()
        .filter(|w| !is_reset_window(account, w))
        .map(|w| windows::amount_view(cx, account, w, false))
        .collect::<R<Vec<_>>>()?;
    let reset_rows = reset_rows_of(account, &amounts.iter().map(|w| **w).collect::<Vec<_>>())?;
    let missing_fable = is_max_plan(account)? && !meters.iter().any(|w| windows::is_fable(w));
    let mut facts = Vec::new();
    if !email_line.is_empty() {
        facts.push(Fact {
            label: "Email".into(),
            value: email_line,
            mono: false,
        });
    }
    facts.extend(antigravity_plan_facts(account));
    facts.push(Fact {
        label: "Status".into(),
        value: state.into(),
        mono: false,
    });
    facts.extend(antigravity_service_facts(account));
    let sampled = valid_date(account.get("sampledAt"))?;
    facts.push(Fact {
        label: "Sampled".into(),
        value: match sampled {
            Some(t) => format!("{} · {}", cx.date_time(t)?, cx.relative_ms(t)),
            None => "Never".into(),
        },
        mono: false,
    });
    let fetched = valid_date(account.get("fetchedAt"))?;
    facts.push(Fact {
        label: "Fetched".into(),
        value: match fetched {
            Some(t) => cx.date_time(t)?,
            None => "Never".into(),
        },
        mono: false,
    });
    facts.push(Fact {
        label: "Source".into(),
        value: {
            let source = text(account.get("source"));
            if source.is_empty() {
                "Unknown".into()
            } else {
                source.to_string()
            }
        },
        mono: false,
    });
    facts.push(Fact {
        label: "Platform".into(),
        value: cx.host_label(account)?,
        mono: false,
    });
    if !profile.is_empty() {
        facts.push(Fact {
            label: "Profile".into(),
            value: profile.clone(),
            mono: true,
        });
    }
    if !text(account.get("message")).is_empty() {
        facts.push(Fact {
            label: "Note".into(),
            value: text(account.get("message")).to_string(),
            mono: false,
        });
    }
    let email = str_field(account.get("email"))?;
    if provider == "claude" {
        facts.extend(claude_sign_in_facts(cx, data, email)?);
    }
    let launch = launcher(profiles, &capability_profile);
    let (can_mac, can_windows) = if provider == "claude" {
        let mac = get(launch, "mac");
        let win = get(launch, "windows");
        (
            truthy(get(mac, "canOpen")),
            is_true(get(win, "canOpen"))
                || (ctx.platform == "windows" && truthy(get(win, "launchUri"))),
        )
    } else {
        (false, false)
    };
    let sign_ins = if provider == "claude" {
        claude_sign_in_group(cx, data, email)?
    } else {
        None
    };
    Ok(DetailsView {
        id: text(account.get("id")).into(),
        provider: provider.into(),
        title: heading,
        sub: joined(&[label.clone(), plan_words.clone(), state.to_string()]),
        sub_lead: joined(&[label, plan_words]),
        state: state.into(),
        profile: profile.clone(),
        can_mac,
        can_windows,
        note: joined(&[
            antigravity_plan_note(account),
            cursor_plan_note(account).to_string(),
            String::new(),
            if provider == "claude" {
                claude_sign_in_note(data, email)?
            } else {
                String::new()
            },
            if missing_fable {
                "Fable usage is not reported yet. It appears here as its own weekly window once the dashboard sends one."
                    .into()
            } else {
                String::new()
            },
        ]),
        meters: meter_views,
        amounts: amount_views,
        facts,
        section_id: section_id.into(),
        resets_mode: resets_mode(&provider).into(),
        reset_rows,
        balances,
        reading: Some(reading_group(cx, account, &profile)?),
        sign_ins,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::js::{Fmt, Ranks, STYLES, Zone};
    use serde_json::json;

    /// 2026-11-11T14:47:00Z, the instant the JS suites pin (reset-rows.test.mjs).
    const NOW: i64 = 1_794_408_420_000;

    /// The page's path: a UTC zone over the whole time domain and the clock injected.
    fn cx() -> Ctx {
        let zone = Zone::proven(0, aac_num::ecma::MAX_TIME, &[[0, 0]])
            .expect("a UTC zone over the whole time domain");
        Ctx {
            fmt: Fmt::fed(Arc::new(Ranks::new()), STYLES[0], zone, NOW),
            computers: vec![
                ("mac".into(), "Mac".into()),
                ("windows".into(), "Windows".into()),
            ],
            updated_at: None,
            memo: None,
        }
    }

    fn context() -> HomeContext {
        HomeContext {
            now: NOW,
            platform: "mac".into(),
            ..HomeContext::default()
        }
    }

    fn value(text: &str) -> Value {
        serde_json::from_str(text).expect("json")
    }

    #[test]
    fn a_codex_account_is_assembled_as_the_page_assembles_it() {
        let data = value(
            r#"{"accounts":[{"id":"codex:one","provider":"codex","email":"one@example.test","plan":"plus","status":"ok","source":"Verified quota","host":"windows","sampledAt":"2026-11-11T14:40:00Z","fetchedAt":"2026-11-11T14:40:00Z","capabilities":{"codexProfile":"one"},"windows":[{"key":"banked_resets","kind":"balance","remaining":2,"unit":"resets"}]}]}"#,
        );
        let accounts = array(data.get("accounts"));
        let d = details(
            &cx(),
            &context(),
            &data,
            &json!([]),
            &Value::Null,
            "codex:one",
        )
        .expect("view");
        assert_eq!(d.id, "codex:one");
        assert_eq!(d.title, "one@example.test");
        assert_eq!(d.sub_lead, "Codex · Plus");
        assert_eq!(d.sub, "Codex · Plus · Live");
        assert_eq!(d.state, "Live");
        assert_eq!(d.profile, "one");
        assert_eq!(d.section_id, "codex");
        assert_eq!(d.resets_mode, "claim");
        assert_eq!(d.reset_rows.len(), 1);
        assert_eq!(d.reset_rows[0].left, 2);
        assert_eq!(d.reset_rows[0].state, "ready");
        // The banked row is an amount: drawn as an amount, and not again as a balance line.
        assert!(d.meters.is_empty());
        assert_eq!(d.amounts.len(), 1);
        assert!(d.balances.is_empty());
        assert_eq!(
            d.facts.iter().map(|f| f.label.as_str()).collect::<Vec<_>>(),
            [
                "Status", "Sampled", "Fetched", "Source", "Platform", "Profile"
            ]
        );
        assert_eq!(d.facts[3].value, "Verified quota");
        assert_eq!(d.facts[4].value, "Windows");
        assert!(d.facts[5].mono);
        let reading = d.reading.expect("the Reading group");
        assert_eq!(reading.lead, "Live.");
        assert_eq!(reading.rest, "Read from the provider at the last refresh.");
        assert!(d.sign_ins.is_none());
        assert!(!accounts.is_empty());
    }

    #[test]
    fn claude_launch_columns_follow_the_launcher_row() {
        let data = value(
            r#"{"accounts":[{"id":"claude:a","provider":"claude","email":"a@example.test","status":"ok","sampledAt":"2026-11-11T14:40:00Z","capabilities":{"claudeProfileId":"party"},"windows":[]}]}"#,
        );
        let profiles = json!([
            {"id":"party","mac":{"canOpen":true},"windows":{"canOpen":false}},
            {"id":"other","mac":{"canOpen":false},"windows":{"launchUri":"ccs://open"}}
        ]);
        let mac = details(
            &cx(),
            &context(),
            &data,
            &profiles,
            &Value::Null,
            "claude:a",
        )
        .expect("view");
        assert!(mac.can_mac && !mac.can_windows);
        assert_eq!(mac.profile, "party");
        let mut windows = context();
        windows.platform = "windows".into();
        // A Windows page takes the launcher's own URI when the profile says it can open there.
        let other = value(
            r#"{"accounts":[{"id":"claude:b","provider":"claude","email":"b@example.test","status":"ok","capabilities":{"claudeProfileId":"other"},"windows":[]}]}"#,
        );
        let win =
            details(&cx(), &windows, &other, &profiles, &Value::Null, "claude:b").expect("view");
        assert!(!win.can_mac && win.can_windows);
    }

    #[test]
    fn an_unknown_account_declines() {
        let data = value(r#"{"accounts":[]}"#);
        assert!(
            details(
                &cx(),
                &context(),
                &data,
                &json!([]),
                &Value::Null,
                "codex:one"
            )
            .is_err()
        );
        assert!(details(&cx(), &context(), &data, &json!([]), &Value::Null, "").is_err());
    }

    #[test]
    fn a_running_open_declines_and_a_finished_one_does_not() {
        for (state, running) in [
            ("copying", true),
            ("opening", true),
            ("opened", false),
            ("failed", false),
            ("blocked_uncertain", false),
        ] {
            let profiles =
                serde_json::json!([{ "id": "p", "openOperation": { "id": "op", "state": state } }]);
            assert_eq!(open_running(&profiles), running, "{state}");
        }
        assert!(!open_running(&serde_json::json!([])));
        assert!(!open_running(
            &serde_json::json!([{"id":"p","openOperation":null}])
        ));
    }
}
