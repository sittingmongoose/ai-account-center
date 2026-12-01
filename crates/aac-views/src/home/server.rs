//! The server's Home view: the shared read dispatch (`GET /api/views/home`) and the fed
//! generation builder. Split out of `home/mod.rs` so the word layer above it builds without
//! `aac-status` (the wasm page reads the same words).

use super::*;
use crate::spread::{Admit, Refuse};
use aac_presentation::read_context::{Context, Envelope};
use serde::Deserialize;

// ---------------------------------------------------------------- the view

fn validate(data: &Value) -> R<&[Value]> {
    let Some(Value::Array(accounts)) = data.get("accounts") else {
        return Err(Decline("shape"));
    };
    for a in accounts {
        match a {
            Value::Null | Value::Array(_) => return Err(Decline("shape")),
            Value::Object(m) => {
                if !matches!(m.get("id"), Some(Value::String(_))) {
                    return Err(Decline("type"));
                }
                for k in [
                    "provider",
                    "email",
                    "label",
                    "plan",
                    "status",
                    "message",
                    "source",
                    "platform",
                    "host",
                    "sampledAt",
                    "fetchedAt",
                    "providerLabel",
                ] {
                    str_field(m.get(k))?;
                }
                match m.get("capabilities") {
                    None | Some(Value::Null) => {}
                    Some(Value::Object(c)) => {
                        for k in ["claudeProfileId", "codexProfile", "antigravityProfileId"] {
                            str_field(c.get(k))?;
                        }
                    }
                    Some(_) => return Err(Decline("type")),
                }
                for w in array(m.get("windows")) {
                    match w {
                        Value::Array(_) => return Err(Decline("shape")),
                        Value::Object(wm) => {
                            str_field(wm.get("key"))?;
                            str_field(wm.get("label"))?;
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    Ok(accounts)
}

/// The accounts list [`validate`] admitted (its first check, without the per-account ones).
fn validate_accounts(data: &Value) -> R<&[Value]> {
    match data.get("accounts") {
        Some(Value::Array(accounts)) => Ok(accounts),
        _ => Err(Decline("shape")),
    }
}

pub(super) fn computers() -> R<Vec<(String, String)>> {
    // Parsed once: the fed path builds a view per request.
    static COMPUTERS: std::sync::OnceLock<Option<Vec<(String, String)>>> =
        std::sync::OnceLock::new();
    COMPUTERS
        .get_or_init(|| {
            let Ok(Value::Object(map)) = serde_json::from_str::<Value>(COMPUTERS_JSON) else {
                return None;
            };
            Some(
                map.iter()
                    .map(|(id, row)| (id.clone(), text(row.get("label")).to_string()))
                    .collect(),
            )
        })
        .clone()
        .ok_or(Decline("registry"))
}

/// GET /api/views/home's Rust candidate for the shared read dispatch: the view, or [`Refuse`] (the page builds its
/// own view).
pub fn compose(envelope: Envelope) -> Admit<Value> {
    compose_named(envelope).map_err(|_| Refuse)
}

/// [`compose`] with the named reason of a decline (L1: `x-aac-decline`).
pub fn compose_named(envelope: Envelope) -> Result<Value, crate::decline::Decline> {
    let view = build(envelope)?;
    serde_json::to_value(view).map_err(|_| crate::decline::Decline::Internal)
}

/// The envelope's data: the page's context and the three answers, exactly these keys.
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

/// The finished Home view, or the reason it cannot be proven equal to the browser's.
pub fn build(envelope: Envelope) -> R<HomeView> {
    let (ctx, data, profiles, antigravity) = inputs(&envelope.data)?;
    let style = Fmt::proven_style(&ctx.format_probe)?;
    let cx = Ctx {
        fmt: Fmt::new(
            Context::new(envelope.presentation),
            style,
            Fmt::proven_zone(&ctx.zone)?,
            ctx.now,
        ),
        computers: computers()?,
        updated_at: None,
        memo: None,
        partial_quota_numbers: false,
    };
    let built = view(&cx, &ctx, data, profiles, antigravity)?;
    // a fact the envelope did not have was read as missing: nothing built from it can be served
    if cx.fmt.valid() {
        Ok(built)
    } else {
        Err(Decline("fact"))
    }
}

/// R1 (fed): what one Home request builds its view from. The dashboard, its ranks and the Antigravity copy are
/// held generations the TS owner pushed when they changed; the profiles are this request's manifest read with each
/// Open's progress; the context is the page's own.
pub struct FedInput<'a> {
    /// The page's context (`X-AAC-Home-Context`).
    pub ctx: &'a HomeContext,
    /// The dashboard answer (`server.views` included) as the generation holds it.
    pub dashboard: &'a Value,
    /// The Claude desktop profiles, each with its `openOperation`.
    pub profiles: &'a Value,
    /// The public Antigravity inventory.
    pub antigravity: &'a Value,
    /// The `localeCompare` ranks of the dashboard's account ids and sign-in profiles (the generation's facts).
    pub ranks: std::sync::Arc<Ranks>,
    /// This response's `updatedAt`; `None` reads the dashboard's own.
    pub updated_at: Option<&'a str>,
    /// R1b: the memos kept with `dashboard`'s generation (`None`: nothing is kept). They must belong to this very
    /// `dashboard` value: the memo names objects by their address in it.
    pub memos: Option<&'a memo::Memos>,
}

/// The finished Home view from fed inputs, or the reason it cannot be proven equal to the browser's. The clock and
/// day words are the page's zone's own ([`Fmt::fed`]): no server `Intl` fact is read. With memos, the
/// clock-independent parts are taken from the generation's memo for this zone and style.
pub fn build_fed(input: FedInput) -> R<HomeView> {
    build_fed_with_numbers(input, false)
}

/// Build a served view, keeping the page available when one quota field cannot be rendered.
pub(super) fn build_served(input: FedInput) -> R<HomeView> {
    build_fed_with_numbers(input, true)
}

fn build_fed_with_numbers(input: FedInput, partial_quota_numbers: bool) -> R<HomeView> {
    let ctx = input.ctx;
    let style = Fmt::proven_style(&ctx.format_probe)?;
    let zone = Fmt::proven_zone(&ctx.zone)?;
    let memo = input
        .memos
        .map(|memos| memos.get(input.dashboard, &zone, style));
    let cx = Ctx {
        fmt: Fmt::fed(input.ranks, style, zone, ctx.now),
        computers: computers()?,
        updated_at: input.updated_at.map(str::to_owned),
        memo,
        partial_quota_numbers,
    };
    let built = view(&cx, ctx, input.dashboard, input.profiles, input.antigravity)?;
    if cx.fmt.valid() {
        Ok(built)
    } else {
        Err(Decline("fact"))
    }
}

fn view(
    cx: &Ctx,
    ctx: &HomeContext,
    data: &Value,
    profiles: &Value,
    antigravity: &Value,
) -> R<HomeView> {
    if !data.is_object() {
        return Err(Decline("shape"));
    }
    // R1b: the shape check reads only the held dashboard: kept once per generation.
    let raw = match cx.memo.as_ref().filter(|memo| memo.is_for(data)) {
        Some(memo) => {
            memo.text(memo::Key::Valid, || validate(data).map(|_| String::new()))?;
            validate_accounts(data)?
        }
        None => validate(data)?,
    };
    // A Claude Open the server reports as running puts its progress on the row (claude-open.mjs `openProgress`);
    // that line belongs to the page, so the page draws its own view then.
    for p in array(Some(profiles)) {
        let op = get(Some(p), "openOperation");
        if matches!(get(Some(p), "id"), Some(Value::String(_)))
            && matches!(op, Some(Value::Object(_) | Value::Array(_)))
            && !["opened", "failed", "blocked_uncertain"]
                .iter()
                .any(|t| is_str(get(op, "state"), t))
        {
            return Err(Decline("open-progress"));
        }
    }
    let settings = data.get("settings");
    let hidden_ids = array(get(settings, "hiddenAccountIds"));
    let every: Vec<Acc> = raw
        .iter()
        .filter_map(|a| match a {
            Value::Object(m) => Some(m),
            _ => None,
        })
        .collect();
    let accounts: Vec<Acc> = every
        .iter()
        .filter(|a| {
            !hidden_ids.iter().any(|h| strict_eq(Some(h), a.get("id"))) && !is_true(a.get("hidden"))
        })
        .copied()
        .collect();
    let hidden: Vec<&str> = array(get(settings, "hiddenProviders"))
        .iter()
        .filter_map(|v| match v {
            Value::String(s) if registry().any(|(p, _)| p.id.as_str() == s) => Some(s.as_str()),
            _ => None,
        })
        .collect();
    let of = |p: &str| -> Vec<Acc> {
        accounts
            .iter()
            .filter(|a| is_str(a.get("provider"), p))
            .copied()
            .collect()
    };
    let mut sections = Vec::new();
    if !hidden.contains(&"claude") {
        let platform = if ctx.platform.is_empty() {
            "mac"
        } else {
            ctx.platform.as_str()
        };
        sections.push(claude_section(cx, data, &of("claude"), profiles, platform)?);
    }
    if !hidden.contains(&"codex") {
        sections.push(codex_section(cx, &of("codex"))?);
    }
    let antigravity_rows = of("antigravity");
    if !hidden.contains(&"antigravity") && !antigravity_rows.is_empty() {
        sections.push(antigravity_section(
            cx,
            raw,
            &antigravity_rows,
            antigravity,
        )?);
    }
    let registry = registry()
        .map(|(p, page)| {
            let id = p.id.as_str();
            RegistryRow {
                id: id.into(),
                label: p.label.into(),
                long_label: p.long_label.into(),
                sign_in: page.sign_in.into(),
                multi: page.multi,
                visible: !hidden.contains(&id),
                count: raw
                    .iter()
                    .filter(|a| is_str(get(Some(a), "provider"), id))
                    .count() as u64,
            }
        })
        .collect();
    Ok(HomeView {
        version: HOME_VIEW_VERSION,
        sections,
        cards: provider_cards(cx, &accounts, &hidden)?,
        registry,
        chrome: chrome(cx, data, raw, ctx)?,
    })
}
