//! GET /api/antigravity/profiles and /api/antigravity/profiles/quotas.
//!
//! [`inventory`] ports `publicInventory` (`src/web-server/routes/antigravity-routes.ts`) with
//! `publicRuntimeServiceProblem` and `isNativeVersion`; [`quotas`] ports `publicQuotas`:
//! `publicDashboardAccount`, `poolWindow`, `displayText`, `email` and `timestamp`
//! (`src/antigravity/usage-normalization.ts`) with `markPassedResets`
//! (`account-window-reset.ts`). Antigravity plan, credit and project fields are gone:
//! they were only ever reported by Google's internal APIs. Inputs are the runtime's inventory and
//! accounts as TS read them, in the ISO-only presentation envelope: `Date.parse` epochs and
//! `toISOString` words come from its facts. Every input TS throws on (a 500) is a [`Refuse`].
use crate::js::{ascii_word, email_shape, has_control, is_true, trim};
use crate::spread::{Admit, Refuse, req, utf16_len};
use aac_status::read_context::{Context, Envelope, js_whitespace};
use serde_json::{Map, Value, json};

type Object = Map<String, Value>;

const YEAR_2000: i64 = 946_684_800_000;
const YEAR_2201: i64 = 7_289_654_400_000;
const MAX_WINDOWS: usize = 256;
const MAX_MODEL_IDS: usize = 64;

fn secret(text: &str) -> bool {
    let lower: Vec<char> = text.chars().map(|c| c.to_ascii_lowercase()).collect();
    let at = |index: usize, word: &str| {
        word.chars()
            .enumerate()
            .all(|(offset, c)| lower.get(index + offset) == Some(&c))
    };
    (0..lower.len()).any(|i| {
        matches!(lower[i], '{' | '}')
            || [
                "dca:",
                "sk-",
                "sk_",
                "http://",
                "https://",
                "access_token",
                "refresh_token",
                "client_secret",
            ]
            .iter()
            .any(|word| at(i, word))
            || (at(i, "bearer") && lower.get(i + 6).is_some_and(|c| js_whitespace(*c)))
            || (at(i, "eyj")
                && lower.len() >= i + 11
                && lower[i + 3..i + 11].iter().all(|c| {
                    c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_' || *c == '-'
                }))
    })
}

/// Match the shared dashboard usage normalization rule `displayText(value, maximum)`.
pub fn display_text(value: Option<&Value>, maximum: usize) -> Option<String> {
    let text = value?.as_str()?;
    if utf16_len(text) > maximum || has_control(text) || secret(text) {
        return None;
    }
    let trimmed = trim(text);
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn text_or_null(text: Option<String>) -> Value {
    text.map_or(Value::Null, Value::String)
}

fn email(value: Option<&Value>) -> Option<String> {
    display_text(value, 254).filter(|candidate| email_shape(candidate))
}

fn safe_id(value: Option<&Value>) -> Option<&str> {
    value?.as_str().filter(|id| {
        ascii_word(
            id,
            |b| b.is_ascii_alphanumeric(),
            |b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-',
            63,
        )
    })
}

fn safe_key(value: Option<&Value>, max: usize) -> Option<&str> {
    let text = value?.as_str()?;
    let shaped = ascii_word(
        text,
        |b| b.is_ascii_alphanumeric(),
        |b| b.is_ascii_alphanumeric() || b"_.:/@-".contains(&b),
        max - 1,
    );
    (shaped && display_text(value, max).is_some()).then_some(text)
}

fn timestamp_shape(text: &str) -> bool {
    let b = text.as_bytes();
    let digits = |range: std::ops::Range<usize>| {
        b.get(range)
            .is_some_and(|s| s.iter().all(u8::is_ascii_digit))
    };
    if b.len() < 20
        || !digits(0..4)
        || b[4] != b'-'
        || !digits(5..7)
        || b[7] != b'-'
        || !digits(8..10)
        || b[10] != b'T'
        || !digits(11..13)
        || b[13] != b':'
        || !digits(14..16)
        || b[16] != b':'
        || !digits(17..19)
    {
        return false;
    }
    let mut at = 19;
    if b[at] == b'.' {
        let start = at + 1;
        at = start;
        while at < b.len() && b[at].is_ascii_digit() {
            at += 1;
        }
        if at == start {
            return false;
        }
    }
    match b.get(at) {
        Some(b'Z') => at + 1 == b.len(),
        Some(b'+' | b'-') => {
            at + 6 == b.len()
                && digits(at + 1..at + 3)
                && b[at + 3] == b':'
                && digits(at + 4..at + 6)
        }
        _ => false,
    }
}

type TimeSource<'a> = &'a dyn Fn(Option<&Value>) -> Admit<Option<(String, i64)>>;

fn timestamp_fact(ctx: &Context, value: Option<&Value>) -> Admit<Option<(String, i64)>> {
    let Some(text) = value.and_then(Value::as_str) else {
        return Ok(None);
    };
    if utf16_len(text) > 40 || !timestamp_shape(text) {
        return Ok(None);
    }
    let Some(ms) = crate::js::date_parse(ctx, text) else {
        return Ok(None);
    };
    let Some(ms) = ms else {
        return Ok(None);
    };
    if !(YEAR_2000..YEAR_2201).contains(&ms) {
        return Ok(None);
    }
    let word = ctx.iso(Some(ms));
    Ok(Some((req(word.as_str())?.to_owned(), ms)))
}

fn timestamp_pure(value: Option<&Value>) -> Admit<Option<(String, i64)>> {
    Ok(canonical_timestamp(value).and_then(|word| {
        crate::js::parse_date(&word)
            .ok()
            .flatten()
            .map(|ms| (word, ms))
    }))
}

fn time_value(time: Option<&(String, i64)>) -> Value {
    time.map_or(Value::Null, |(word, _)| json!(word))
}

fn nonnegative(value: Option<&Value>) -> Option<&Value> {
    value.filter(|v| v.as_f64().is_some_and(|n| n.is_finite() && n >= 0.0))
}

fn percent(value: Option<&Value>) -> Option<&Value> {
    nonnegative(value).filter(|v| v.as_f64().is_some_and(|n| n <= 100.0))
}

fn or_null(value: Option<&Value>) -> Value {
    value.cloned().unwrap_or(Value::Null)
}

fn complement(value: Option<&Value>) -> Value {
    value.and_then(Value::as_f64).map_or(Value::Null, |n| {
        let rest = 100.0 - n;
        if rest.fract() == 0.0 {
            json!(rest as i64)
        } else {
            json!(rest)
        }
    })
}

fn pool_window_inner(value: &Value, time: TimeSource<'_>) -> Admit<Option<(Object, Option<i64>)>> {
    let Some(window) = value.as_object() else {
        return Ok(None);
    };
    let Some(key) = safe_key(window.get("key"), 160) else {
        return Ok(None);
    };
    if key == "google-ai-credits" {
        return Ok(None);
    }
    let used_percent = percent(window.get("usedPercent"));
    let remaining_percent = percent(window.get("remainingPercent"));
    let used = nonnegative(window.get("used"));
    let limit = nonnegative(window.get("limit"));
    let remaining = nonnegative(window.get("remaining"));
    let reset_at = time(window.get("resetAt"))?;
    let expires_at = time(window.get("expiresAt"))?;
    let enabled = window.get("enabled").filter(|v| v.is_boolean());
    let unlimited = window.get("unlimited").filter(|v| v.is_boolean());
    let numberless = used_percent.is_none()
        && remaining_percent.is_none()
        && used.is_none()
        && limit.is_none()
        && remaining.is_none()
        && reset_at.is_none()
        && expires_at.is_none();
    let unavailable = window.get("status").and_then(Value::as_str) == Some("unavailable");
    if (unavailable && !numberless)
        || (!unavailable && numberless && unlimited.is_none() && enabled.is_none())
    {
        return Ok(None);
    }
    let kind = match window.get("kind") {
        Some(Value::Array(_)) => return Err(Refuse),
        Some(Value::String(kind))
            if ["rate_limit", "balance", "spend", "extra_usage"].contains(&kind.as_str()) =>
        {
            json!(kind)
        }
        _ => json!("rate_limit"),
    };
    let minutes = nonnegative(window.get("windowMinutes"))
        .filter(|v| v.as_f64().is_some_and(|n| n > 0.0 && n <= 525_600.0));
    let mut model_ids: Vec<&str> = Vec::new();
    if let Some(Value::Array(ids)) = window.get("modelIds") {
        for id in ids {
            if let Some(id) = safe_key(Some(id), 160)
                && !model_ids.contains(&id)
            {
                model_ids.push(id);
            }
        }
        model_ids.truncate(MAX_MODEL_IDS);
    }
    let mut out = Object::new();
    out.insert("key".into(), json!(key));
    out.insert(
        "label".into(),
        json!(display_text(window.get("label"), 80).unwrap_or_else(|| "Model quota".into())),
    );
    out.insert(
        "usedPercent".into(),
        used_percent
            .cloned()
            .unwrap_or_else(|| complement(remaining_percent)),
    );
    out.insert(
        "remainingPercent".into(),
        remaining_percent
            .cloned()
            .unwrap_or_else(|| complement(used_percent)),
    );
    out.insert("resetAt".into(), time_value(reset_at.as_ref()));
    out.insert("windowMinutes".into(), or_null(minutes));
    out.insert("used".into(), or_null(used));
    out.insert("limit".into(), or_null(limit));
    out.insert(
        "unit".into(),
        text_or_null(display_text(window.get("unit"), 24)),
    );
    out.insert("kind".into(), kind);
    if window.contains_key("remaining") {
        out.insert("remaining".into(), or_null(remaining));
    }
    if window.contains_key("expiresAt") {
        out.insert("expiresAt".into(), time_value(expires_at.as_ref()));
    }
    if let Some(enabled) = enabled {
        out.insert("enabled".into(), enabled.clone());
    }
    if let Some(unlimited) = unlimited {
        out.insert("unlimited".into(), unlimited.clone());
    }
    if let Some(pool) = safe_key(window.get("poolId"), 128) {
        out.insert("poolId".into(), json!(pool));
        if let Some(Value::String(source)) = window.get("poolIdSource")
            && (source == "provider-id" || source == "provider-bucket-membership")
        {
            out.insert("poolIdSource".into(), json!(source));
        }
        if let Some(label) = display_text(window.get("poolLabel"), 80) {
            out.insert("poolLabel".into(), json!(label));
        }
    }
    if !model_ids.is_empty() {
        out.insert("modelIds".into(), json!(model_ids));
    }
    if unavailable {
        out.insert("status".into(), json!("unavailable"));
    }
    Ok(Some((out, reset_at.map(|(_, ms)| ms))))
}

fn canonical_timestamp(value: Option<&Value>) -> Option<String> {
    let text = value?.as_str()?;
    if utf16_len(text) > 40 || !timestamp_shape(text) {
        return None;
    }
    let ms = crate::js::parse_date(text).ok()??;
    if !(YEAR_2000..YEAR_2201).contains(&ms) {
        return None;
    }
    aac_num::ecma::to_iso_string(ms)
}

/// `publicProfile(profile)` (`usage-normalization.ts`) for the runtime's own row: the public
/// inventory member with every capability gated on the verified identity. `verifiedAt` is a stored
/// ISO word (registry identities are normalized on save).
pub fn public_profile(input: &Value) -> Option<Value> {
    let id = safe_id(input.get("id"))?;
    let email = email(input.get("email"))?;
    let flag = |key: &str| is_true(input.get(key));
    let verified = flag("identityVerified");
    Some(json!({
        "id": id,
        "email": email,
        "available": verified && flag("available"),
        "selected": verified && flag("selected"),
        "verifiedAt": canonical_timestamp(input.get("verifiedAt")).map_or(Value::Null, Value::String),
        "hostId": "ubuntu",
    }))
}

/// `displayText(value, maximum)` for the runtime layer.
pub fn display_text_value(value: Option<&Value>, maximum: usize) -> Option<String> {
    display_text(value, maximum)
}

/// `email(value)` for the runtime layer.
pub fn email_value(value: Option<&Value>) -> Option<String> {
    email(value)
}

/// `timestamp(value)` for the runtime layer: the canonical ISO word, or null.
pub fn timestamp_word(value: Option<&Value>) -> Option<String> {
    canonical_timestamp(value)
}

/// `poolWindow(value)` (`usage-normalization.ts`) for the runtime layer: the internal window.
pub fn pool_window_value(value: &Value) -> Option<Value> {
    pool_window_inner(value, &timestamp_pure)
        .ok()
        .flatten()
        .map(|(window, _)| Value::Object(window))
}

fn account(value: &Value, now: f64, time: TimeSource<'_>) -> Admit<Value> {
    let value = req(value.as_object())?;
    let capabilities = value.get("capabilities").and_then(Value::as_object);
    let id = req(safe_id(
        capabilities.and_then(|c| c.get("antigravityProfileId")),
    ))?;
    let email = req(email(value.get("email")))?;
    if value.get("id").and_then(Value::as_str) != Some(&format!("antigravity:profile:{id}"))
        || value.get("provider").and_then(Value::as_str) != Some("antigravity")
        || value.get("platform").and_then(Value::as_str) != Some("ubuntu")
    {
        return Err(Refuse);
    }
    let capabilities = req(capabilities)?;
    let text = |key: &str| value.get(key).and_then(Value::as_str);
    let status = text("status")
        .filter(|s| {
            [
                "ok",
                "cached",
                "needs_sign_in",
                "unavailable",
                "error",
                "no_quota",
            ]
            .contains(s)
        })
        .unwrap_or("error");
    let identity_unbound = status == "error" && text("statusReason") == Some("identity_unbound");
    let fetched_at = time(value.get("fetchedAt"))?;
    let sampled_at = time(value.get("sampledAt"))?;
    let cache_reason = text("cacheReason");
    let host_ids = match capabilities.get("antigravityHostIds") {
        None | Some(Value::Null) => false,
        Some(Value::Array(ids)) => ids.iter().any(|id| id.as_str() == Some("ubuntu")),
        Some(Value::String(ids)) => ids.contains("ubuntu"),
        Some(_) => return Err(Refuse),
    };
    let mut windows = Vec::new();
    if let Some(Value::Array(list)) = value.get("windows") {
        for window in list.iter().take(MAX_WINDOWS) {
            if let Some((mut window, reset)) = pool_window_inner(window, time)? {
                let passed = crate::js::reading_predates_reset(
                    reset,
                    sampled_at.as_ref().map(|(_, sampled)| *sampled),
                    now,
                );
                if passed {
                    window.insert("resetPassed".into(), json!(true));
                }
                windows.push(Value::Object(window));
            }
        }
    }
    let mut out = Object::new();
    out.insert("id".into(), json!(format!("antigravity:profile:{id}")));
    out.insert("provider".into(), json!("antigravity"));
    out.insert("providerLabel".into(), json!("Antigravity"));
    out.insert("label".into(), json!(email));
    out.insert("email".into(), json!(email));
    out.insert("platform".into(), json!("ubuntu"));
    out.insert("source".into(), json!("Antigravity saved login on Ubuntu"));
    out.insert("status".into(), json!(status));
    if identity_unbound {
        out.insert("statusReason".into(), json!("identity_unbound"));
    }
    if status == "cached" {
        let reason = cache_reason
            .filter(|r| {
                [
                    "read_failed",
                    "rate_limited",
                    "refresh_pending",
                    "source_changed",
                ]
                .contains(r)
            })
            .unwrap_or("outcome_unknown");
        out.insert("cacheReason".into(), json!(reason));
    }
    let message = match status {
        "ok" => Value::Null,
        "cached" => json!(match cache_reason {
            Some("rate_limited") =>
                "Antigravity refresh is rate limited; showing the last successful reading.",
            Some("source_changed") =>
                "The new sign-in is being read; showing the last successful Antigravity reading.",
            Some("read_failed") =>
                "The Antigravity usage read failed; showing the last successful reading.",
            _ =>
                "The previous Antigravity read outcome was not recorded; showing the saved reading.",
        }),
        "needs_sign_in" => json!("This Antigravity profile needs to sign in again."),
        "no_quota" => Value::Null,
        _ if identity_unbound => {
            json!("Antigravity usage could not be matched to this saved account.")
        }
        _ => display_text(value.get("message"), 200).map_or_else(
            || json!("Antigravity limits come from agy through the AAC agent."),
            Value::String,
        ),
    };
    out.insert("message".into(), message);
    out.insert("fetchedAt".into(), time_value(fetched_at.as_ref()));
    out.insert("sampledAt".into(), time_value(sampled_at.as_ref()));
    out.insert("isActive".into(), json!(is_true(value.get("isActive"))));
    out.insert("windows".into(), Value::Array(windows));
    out.insert(
        "capabilities".into(),
        json!({
            "codexProfile": null,
            "claudeProfileId": null,
            "claudePlatforms": [],
            "antigravityProfileId": id,
            "antigravityHostIds": if host_ids { json!(["ubuntu"]) } else { json!([]) },
        }),
    );
    Ok(Value::Object(out))
}

/// The usage answer from `{accounts, now, clock}` in the presentation envelope.
pub fn quotas(envelope: Envelope) -> Admit<Value> {
    let ctx = Context::new(envelope.presentation);
    let input = req(envelope.data.as_object())?;
    let now = req(input.get("now").and_then(Value::as_f64))?;
    req(input.get("clock").and_then(Value::as_f64))?;
    let accounts = req(input.get("accounts").and_then(Value::as_array))?
        .iter()
        .map(|value| account(value, now, &|value| timestamp_fact(&ctx, value)))
        .collect::<Admit<Vec<Value>>>()?;
    if ctx.valid() {
        Ok(json!({ "schemaVersion": 1, "hostId": "ubuntu", "accounts": accounts }))
    } else {
        Err(Refuse)
    }
}

/// The usage answer from accounts whose timestamps are already canonical ISO words: the runtime
/// layer's own accounts, with no envelope facts to consult.
pub fn quotas_words(accounts: &[Value], now: f64, _clock: f64) -> Option<Value> {
    let rows = accounts
        .iter()
        .map(|value| account(value, now, &timestamp_pure))
        .collect::<Admit<Vec<Value>>>()
        .ok()?;
    Some(json!({ "schemaVersion": 1, "hostId": "ubuntu", "accounts": rows }))
}

/// The public inventory from the runtime's inventory in the presentation envelope.
pub fn inventory(envelope: Envelope) -> Admit<Value> {
    let ctx = Context::new(envelope.presentation);
    let input = req(envelope.data.as_object())?;
    let rows = req(input.get("profiles").and_then(Value::as_array))?;
    if input.get("hostId").and_then(Value::as_str) != Some("ubuntu") || rows.len() > 16 {
        return Err(Refuse);
    }
    let mut out = Object::new();
    out.insert("schemaVersion".into(), json!(1));
    out.insert("hostId".into(), json!("ubuntu"));
    let mut ids: Vec<&str> = Vec::new();
    let mut profiles = Vec::new();
    for row in rows {
        let row = req(row.as_object())?;
        let id = req(safe_id(row.get("id")))?;
        let email = req(email(row.get("email")))?;
        if ids.contains(&id) || row.get("hostId").and_then(Value::as_str) != Some("ubuntu") {
            return Err(Refuse);
        }
        ids.push(id);
        let verified = timestamp_fact(&ctx, row.get("verifiedAt"))?;
        profiles.push(json!({
            "id": id,
            "email": email,
            "hostId": "ubuntu",
            "available": is_true(row.get("available")),
            "selected": is_true(row.get("selected")),
            "verifiedAt": time_value(verified.as_ref()),
        }));
    }
    out.insert("profiles".into(), Value::Array(profiles));
    if ctx.valid() {
        Ok(Value::Object(out))
    } else {
        Err(Refuse)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aac_status::read_context::Presentation;

    #[test]
    fn text_gates_match_display_text() {
        for (text, kept) in [
            ("  Pro ", Some("Pro")),
            ("Bearer\u{a0}x", None),
            ("bearer", Some("bearer")),
            ("SK_live", None),
            ("ſk-x", Some("ſk-x")),
            ("eyJabcdefgh", None),
            ("eyJabcdefg", Some("eyJabcdefg")),
            ("eyJabcd\u{e9}fgh", Some("eyJabcd\u{e9}fgh")),
            ("HTTPS://x", None),
            ("{x}", None),
            ("Client_Secret", None),
            ("\u{feff}\u{3000}", None),
            ("a\u{1f}", None),
            ("Plan \u{1F680}", Some("Plan \u{1F680}")),
        ] {
            assert_eq!(
                display_text(Some(&json!(text)), 80).as_deref(),
                kept,
                "{text:?}"
            );
        }
        for (text, shaped) in [
            ("2026-11-15T10:00:00Z", true),
            ("2026-11-15T10:00:00.123456+05:30", true),
            ("2026-11-15T10:00:00.Z", false),
            ("2026-11-15T10:00:00+0530", false),
            ("2026-11-15T10:00Z", false),
            ("2026-11-15 10:00:00Z", false),
        ] {
            assert_eq!(timestamp_shape(text), shaped, "{text}");
        }
    }

    #[allow(clippy::unwrap_used)]
    #[test]
    fn an_iso_word_without_its_fact_is_refused_by_the_inventory() {
        let data = json!({"schemaVersion":1,"hostId":"ubuntu","profiles":[{
            "id":"a","email":"a@example.com","plan":null,"hostId":"ubuntu",
            "available":true,"selected":false,
            "verifiedAt":"2026-11-15T13:30:00+05:30"}]});
        let only_epoch: Presentation = serde_json::from_value(json!({
            "dates": {},
            "epochs": {"2026-11-15T13:30:00+05:30": 1_794_729_600_000_i64},
            "order": {}
        }))
        .unwrap();
        assert!(
            inventory(Envelope {
                data: data.clone(),
                presentation: only_epoch,
            })
            .is_err(),
            "a word without its ISO fact declines"
        );
        let facts: Presentation = serde_json::from_value(json!({
            "dates": {"1794729600000": {"iso": "2026-11-15T08:00:00.000Z"}},
            "epochs": {"2026-11-15T13:30:00+05:30": 1_794_729_600_000_i64},
            "order": {}
        }))
        .unwrap();
        let answered = inventory(Envelope {
            data,
            presentation: facts,
        })
        .unwrap();
        assert_eq!(
            answered["profiles"][0]["verifiedAt"],
            json!("2026-11-15T08:00:00.000Z")
        );
    }

    #[test]
    fn a_no_quota_profile_keeps_its_status_and_says_nothing_more() {
        let row = json!({
            "id":"antigravity:profile:alpha","provider":"antigravity","platform":"ubuntu",
            "email":"alpha@example.com","status":"no_quota",
            "message":null,
            "fetchedAt":null,"sampledAt":null,"windows":[],
            "capabilities":{"antigravityProfileId":"alpha"},
        });
        let answered = quotas_words(&[row], 0.0, 0.0).expect("a no-quota profile is answered");
        let public = &answered["accounts"][0];
        assert_eq!(public["status"], "no_quota", "{public}");
        assert_eq!(public["message"], Value::Null, "{public}");
        assert_eq!(public["windows"], json!([]));
    }

    #[test]
    fn an_unavailable_profile_shows_the_agy_failure_word_it_carries() {
        let row = |message: Value| {
            json!({
                "id":"antigravity:profile:alpha","provider":"antigravity","platform":"ubuntu",
                "email":"alpha@example.com","status":"unavailable",
                "message":message,
                "fetchedAt":null,"sampledAt":null,"windows":[],
                "capabilities":{"antigravityProfileId":"alpha"},
            })
        };
        let public_message = |message: Value| {
            quotas_words(&[row(message)], 0.0, 0.0).expect("an unavailable profile is answered")
                ["accounts"][0]["message"]
                .clone()
        };
        let generic = json!("Antigravity limits come from agy through the AAC agent.");
        assert_eq!(
            public_message(json!(
                "Update Antigravity to 1.5.22 or newer to see limits."
            )),
            json!("Update Antigravity to 1.5.22 or newer to see limits.")
        );
        assert_eq!(
            public_message(json!("Antigravity limits could not be read in time.")),
            json!("Antigravity limits could not be read in time.")
        );
        assert_eq!(public_message(Value::Null), generic);
        assert_eq!(public_message(json!("   ")), generic);
        assert_eq!(
            public_message(json!("Antigravity limits\ncould not be read.")),
            generic
        );
        assert_eq!(public_message(json!("x".repeat(201))), generic);
    }
}
