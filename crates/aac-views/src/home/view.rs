//! The one builder of the Home view: the server serves it, and the page builds it again from the reading it keeps
//! ([`super::kept`]).
use super::*;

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

fn validate_accounts(data: &Value) -> R<&[Value]> {
    match data.get("accounts") {
        Some(Value::Array(accounts)) => Ok(accounts),
        _ => Err(Decline("shape")),
    }
}

pub(super) fn computers() -> R<Vec<(String, String)>> {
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

pub(super) fn view(
    cx: &Ctx,
    ctx: &HomeContext,
    data: &Value,
    profiles: &Value,
    antigravity: &Value,
) -> R<HomeView> {
    if !data.is_object() {
        return Err(Decline("shape"));
    }
    let raw = match cx.memo.as_ref().filter(|memo| memo.is_for(data)) {
        Some(memo) => {
            memo.text(memo::Key::Valid, || validate(data).map(|_| String::new()))?;
            validate_accounts(data)?
        }
        None => validate(data)?,
    };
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
