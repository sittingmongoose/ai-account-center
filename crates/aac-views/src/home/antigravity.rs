use super::Acc;
use super::windows::{Win, antigravity_canonical, antigravity_service, status_word, visible};
use crate::js::*;
use serde_json::Value;

/// One bound profile (`antigravityView(...).antigravityAccounts[]`): only what Home reads.
pub struct Bound {
    /// Account id.
    pub id: String,
    /// Profile id.
    pub profile: String,
    /// Status words.
    pub status: String,
    /// Note words.
    pub note: String,
}

/// `antigravityView(data, inventory)` for Home.
pub struct Native {
    /// Bound profiles.
    pub accounts: Vec<Bound>,
}

fn profile_id(v: Option<&Value>) -> Option<&str> {
    let s = match v {
        Some(Value::String(s)) => s.as_str(),
        _ => return None,
    };
    let b = s.as_bytes();
    (!b.is_empty()
        && b.len() <= 64
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'-'))
    .then_some(s)
}

fn sampled_label(cx: &super::Ctx, v: Option<&Value>) -> R<String> {
    let Some(Value::String(s)) = v else {
        return Ok(String::new());
    };
    Ok(match parse_date(s)? {
        Some(t) => format!("Sampled {}", cx.fmt.date_time(t)?),
        None => String::new(),
    })
}

/// antigravity-data.mjs `antigravityView`.
pub fn native(cx: &super::Ctx, accounts: &[Value], inventory: Option<&Value>) -> R<Native> {
    let mut bound = Vec::new();
    let profiles = match get(inventory, "profiles") {
        Some(Value::Array(list))
            if matches!(get(inventory, "schemaVersion"), Some(Value::Number(n)) if n.as_f64() == Some(1.0))
                && is_str(get(inventory, "hostId"), "ubuntu")
                && list.len() <= 16 =>
        {
            list.as_slice()
        }
        _ => &[],
    };
    for profile in profiles {
        let p = Some(profile);
        let Some(id) = profile_id(get(p, "id")) else {
            continue;
        };
        let count = profiles
            .iter()
            .filter(|q| strict_eq(get(Some(*q), "id"), get(p, "id")))
            .count();
        let flag = |k: &str| matches!(get(p, k), Some(Value::Bool(_)));
        let Some(Value::String(email)) = get(p, "email") else {
            continue;
        };
        if count != 1
            || !is_str(get(p, "hostId"), "ubuntu")
            || !flag("available")
            || !flag("selected")
        {
            continue;
        }
        let want = format!("antigravity:profile:{id}");
        let matches: Vec<&serde_json::Map<String, Value>> = accounts
            .iter()
            .filter_map(|row| match row {
                Value::Object(m) => Some(m),
                _ => None,
            })
            .filter(|row| {
                is_str(row.get("provider"), "antigravity")
                    && is_str(row.get("id"), &want)
                    && strict_eq(
                        get(row.get("capabilities"), "antigravityProfileId"),
                        get(p, "id"),
                    )
                    && is_str(row.get("platform"), "ubuntu")
                    && is_str(row.get("email"), email)
            })
            .collect();
        let [account] = matches.as_slice() else {
            continue;
        };
        let selected = is_true(get(p, "selected"));
        let status_field = str_field(account.get("status"))?;
        let word = status_word(account)?;
        let lead = if selected {
            "Selected".to_owned()
        } else if status_field == Some("needs_sign_in") {
            word.clone()
        } else if is_true(get(p, "available")) {
            "Saved login".to_owned()
        } else {
            "Login unavailable".to_owned()
        };
        let tail = match status_field {
            Some("needs_sign_in") => format!(" · {word}"),
            Some(s) => lookup(
                &[
                    ("cached", " · Cached"),
                    ("no_quota", " · No quota"),
                    ("unavailable", " · Usage unavailable"),
                    ("error", " · Refresh failed"),
                ],
                s,
            )?
            .unwrap_or("")
            .to_owned(),
            None => String::new(),
        };
        let note = [
            str_field(account.get("source"))?.unwrap_or("").to_string(),
            status_field.unwrap_or("").to_string(),
            sampled_label(cx, account.get("sampledAt"))?,
            str_field(account.get("message"))?.unwrap_or("").to_string(),
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        bound.push(Bound {
            id: text(account.get("id")).into(),
            profile: id.into(),
            status: format!("{lead}{tail}"),
            note,
        });
    }
    Ok(Native { accounts: bound })
}

pub(super) const AGY_COLUMNS: [(&str, &str, &str); 4] = [
    ("gemini-5h", "Gemini Models · 5-hour", "Gemini 5hr"),
    ("gemini-weekly", "Gemini Models · Weekly", "Gemini wk"),
    ("3p-5h", "Claude and GPT models · 5-hour", "Claude GPT 5hr"),
    (
        "3p-weekly",
        "Claude and GPT models · Weekly",
        "Claude GPT wk",
    ),
];

pub(super) fn uses_agy(account: Acc) -> bool {
    is_str(account.get("quotaMethod"), "agy-usage")
}

pub(super) fn is_agy_key(key: Option<&str>) -> bool {
    AGY_COLUMNS.iter().any(|(k, _, _)| Some(*k) == key)
}

pub(super) fn column_key(key: &str, agy: bool) -> &str {
    if agy
        && let Some(plain) = key.strip_prefix("cli-")
        && is_agy_key(Some(plain))
    {
        return plain;
    }
    key
}

pub(super) fn column_window<'a, 'w>(meters: &'w [Win<'a>], key: &str) -> Option<&'w Win<'a>> {
    meters.iter().find(|w| w.key() == Some(key)).or_else(|| {
        is_agy_key(Some(key)).then_some(())?;
        meters
            .iter()
            .find(|w| w.key().and_then(|k| k.strip_prefix("cli-")) == Some(key))
    })
}

/// antigravity-data.mjs `antigravityMissingWindow`.
pub fn missing_window(account: Acc, key: &str) -> R<&'static str> {
    if !antigravity_canonical(key)
        && !is_agy_key(Some(key))
        && has_live_reading(account, antigravity_service(Some(key)))?
    {
        return Ok("Not reported");
    }
    Ok("Unavailable")
}

/// An Antigravity row whose agy read answered that the plan has no quota: nothing to meter and nothing shown.
pub fn no_quota(account: Acc) -> bool {
    is_str(account.get("provider"), "antigravity") && is_str(account.get("status"), "no_quota")
}

pub(super) fn brings_columns(account: Acc) -> bool {
    !no_quota(account) && !is_str(account.get("status"), "needs_sign_in")
}

pub(super) fn failed(account: Acc) -> bool {
    is_str(account.get("status"), "error") || is_str(account.get("status"), "unavailable")
}

fn has_live_reading(account: Acc, service: &str) -> R<bool> {
    if !is_str(account.get("status"), "ok") {
        return Ok(false);
    }
    Ok(visible(Some("antigravity"), account)?
        .iter()
        .any(|w: &Win| {
            !is_str(w.get("kind"), "balance")
                && !is_str(w.get("kind"), "spend")
                && !is_str(w.get("kind"), "extra_usage")
                && !is_true(w.get("resetPassed"))
                && !is_str(w.get("status"), "cached")
                && !is_true(w.get("cached"))
                && !is_str(w.get("status"), "unavailable")
                && antigravity_service(w.key()) == service
        }))
}
