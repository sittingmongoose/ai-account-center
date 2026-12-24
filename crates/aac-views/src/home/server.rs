use super::view::{computers, view};
use super::*;
use crate::spread::{Admit, Refuse};
use aac_presentation::read_context::{Context, Envelope};
use serde::Deserialize;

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
