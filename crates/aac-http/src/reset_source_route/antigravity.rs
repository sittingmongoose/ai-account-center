use super::{Res, SendOutcome, SourceContext, Target};
use crate::antigravity_host::{Host, Login};
use crate::collection::{AGY_BANKED, AGY_CLAIM, never_ran};
use aac_status::reset::{Identity, Store};
use aac_status::reset_agy::{self, METHOD, PROVIDER, Read, source_binding};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

pub(super) const PREFIX: &str = "antigravity:profile:";
const NO_LOGIN: &str = "credential-host-unavailable";
const PAGE_REUSE_MS: i64 = 29_000;
const UNAVAILABLE: &str = "inventory-unavailable";

pub(super) fn resolve(account: &str) -> Res<Target> {
    account
        .strip_prefix(PREFIX)
        .filter(|profile| !profile.is_empty())
        .map(|profile| Target::Antigravity {
            profile: profile.to_owned(),
        })
        .ok_or("provider-read-only")
}

fn now_ms() -> Res<i64> {
    i64::try_from(aac_core::UtcMs::now().map_err(|_| "clock")?.get()).map_err(|_| "clock")
}

fn identity(login: &Login) -> Identity {
    Identity {
        provider: PROVIDER.into(),
        account: login.identity_key.clone(),
        organization: String::new(),
        profile: login.profile_id.clone(),
        host: crate::antigravity_agy::OWNER_HOST_ID.into(),
    }
}

fn held(ctx: &SourceContext, profile: &str) -> Res<(Arc<Host>, Login)> {
    let host = Host::shared(&ctx.ccs).ok_or(NO_LOGIN)?;
    let login = host.login(profile).ok_or(NO_LOGIN)?;
    Ok((host, login))
}

fn refills(reset: &Value, limits: &[Value]) -> String {
    aac_views::home::details::banked_refills(&reset["buckets"], limits).unwrap_or_default()
}

fn ask(host: &Host, login: &Login, profile: &str) -> Res<(Value, i64)> {
    let observed_at_ms = now_ms()?;
    let answer = host
        .ask_alone(&AGY_BANKED, login, json!({}))
        .map_err(|reason| match reason {
            "busy" => "already-running",
            "unavailable" | "unsupported" => NO_LOGIN,
            _ => UNAVAILABLE,
        })?;
    if host.login(profile).ok_or(NO_LOGIN)? != *login {
        return Err("identity-changed");
    }
    Ok((answer, observed_at_ms))
}

fn snapshot_of(
    db: &Path,
    account: &str,
    (ctx, profile): (&SourceContext, &str),
    list: impl FnOnce(&Host, &Login) -> Res<(Value, i64)>,
) -> Res<Value> {
    let ((host, login), ticket) = Store::open(db)?.capture_identity_read(account, || {
        let (host, login) = held(ctx, profile)?;
        let identity = identity(&login);
        Ok(((host, login), identity))
    })?;
    let (answer, observed_at_ms) = list(&host, &login)?;
    let limits = answer["windows"].as_array().cloned().unwrap_or_default();
    let snapshot = reset_agy::snapshot(
        Read {
            answer: &answer,
            identity: identity(&login),
            credential: &login.fingerprint,
            account_label: login.label.clone(),
            ticket,
            observed_at_ms,
        },
        |reset| refills(reset, &limits),
    )?;
    host.keep_list(&login, answer, observed_at_ms);
    serde_json::to_value(snapshot).map_err(|_| "shape")
}

pub(super) fn read(ctx: &SourceContext, db: &Path, account: &str, profile: &str) -> Res<Value> {
    snapshot_of(db, account, (ctx, profile), |host, login| {
        ask(host, login, profile)
    })
}

pub(super) fn read_for_page(
    ctx: &SourceContext,
    db: &Path,
    account: &str,
    profile: &str,
) -> Res<Value> {
    snapshot_of(db, account, (ctx, profile), |host, login| {
        match host.recent_list(login, now_ms()?, PAGE_REUSE_MS) {
            Some(recent) => Ok(recent),
            None => ask(host, login, profile),
        }
    })
}

fn not_sent(reason: Option<&'static str>) -> SendOutcome {
    SendOutcome::PreConsumeNotSent { reason }
}

fn outcome(answer: &Value) -> SendOutcome {
    let reason = answer["reason"].as_str().unwrap_or_default();
    match (answer["outcome"].as_str(), reason) {
        (Some("accepted"), _) => dispatched("reset"),
        (Some("refused"), "gone") => dispatched("noCredit"),
        (Some("refused"), "rate-limited") => dispatched("rate-limited"),
        (Some("refused"), "signed-out") => dispatched("signed-out"),
        (Some("refused"), "refused") => dispatched("unavailable"),
        (Some("not-sent"), "gone" | "changed") => not_sent(Some("grant-changed")),
        (Some("not-sent"), "not-claimable") => not_sent(Some("grant-unavailable")),
        (Some("not-sent"), "busy") => not_sent(Some("already-running")),
        (Some("not-sent"), "unsupported" | "no-agy") => not_sent(Some("agy-too-old")),
        (Some("not-sent"), _) => not_sent(None),
        _ => dispatched("ambiguous"),
    }
}

fn dispatched(outcome: &str) -> SendOutcome {
    SendOutcome::Dispatched(json!({"outcome": outcome}))
}

pub(super) fn send(ctx: &SourceContext, db: &Path, profile: &str, write: &Value) -> SendOutcome {
    let Ok((host, login)) = held(ctx, profile) else {
        return not_sent(Some(NO_LOGIN));
    };
    let identity = identity(&login);
    if write["method"] != METHOD
        || write["identity"] != json!(identity)
        || source_binding(&login.fingerprint, &identity)
            .ok()
            .as_deref()
            != write["sourceBinding"].as_str()
    {
        return not_sent(Some("identity-changed"));
    }
    match now_ms().and_then(|now| Store::open(db)?.mark_send(write, now)) {
        Ok(()) => {}
        Err("grant-changed") => return not_sent(Some("grant-changed")),
        Err(_) => return dispatched("ambiguous"),
    }
    match host.ask_alone(&AGY_CLAIM, &login, write["body"].clone()) {
        Ok(answer) => outcome(&answer),
        Err("busy") => not_sent(Some("already-running")),
        Err(reason) if never_ran(reason) => not_sent(Some(NO_LOGIN)),
        Err(_) => dispatched("ambiguous"),
    }
}
