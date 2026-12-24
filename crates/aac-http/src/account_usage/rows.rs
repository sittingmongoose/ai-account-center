use super::{Desktop, sources::Source};
use aac_views::antigravity::display_text;
use serde_json::{Value, json};

pub(super) fn capabilities() -> Value {
    json!({"codexProfile":null,"claudeProfileId":null,"claudePlatforms":[]})
}

pub(super) fn stamp(value: &Value) -> Option<String> {
    let text = value.as_str()?;
    if text.len() > 40 || text.as_bytes().get(10) != Some(&b'T') {
        return None;
    }
    let ms = aac_views::js::parse_date(text).ok()??;
    let iso = aac_num::ecma::to_iso_string(ms)?;
    (("2000"..="2200").contains(&&iso[..4])).then_some(iso)
}

pub(super) fn email(value: &Value) -> Option<String> {
    let text = display_text(Some(value), 254)?;
    let (local, domain) = text.split_once('@')?;
    let (name, suffix) = domain.rsplit_once('.')?;
    (!local.is_empty()
        && !name.is_empty()
        && !suffix.is_empty()
        && !domain.contains('@')
        && !text.chars().any(char::is_whitespace))
    .then_some(text)
}

pub(super) fn owner_email(row: &mut Value, source: &Source) {
    if let Some(email) = source.email.as_deref()
        && row.is_object()
        && row["email"].as_str().is_none_or(str::is_empty)
    {
        row["ownerEmail"] = json!(email);
    }
}

fn number(value: &Value) -> Option<f64> {
    value.as_f64().filter(|n| n.is_finite() && *n >= 0.0)
}

pub(super) fn windows(value: &Value, limit: usize) -> Vec<Value> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .take(limit)
        .enumerate()
        .filter_map(|(index, window)| {
            let object = window.as_object()?;
            let used_pct = number(&window["usedPercent"]);
            let remaining_pct = number(&window["remainingPercent"])
                .filter(|n| *n <= 100.0)
                .or_else(|| used_pct.map(|n| (100.0 - n).max(0.0)));
            let used = number(&window["used"]);
            let limit = number(&window["limit"]);
            let remaining = window["remaining"].as_f64().filter(|n| n.is_finite());
            let reset = stamp(&window["resetAt"]);
            let expires = stamp(&window["expiresAt"]);
            if used_pct.is_none()
                && remaining_pct.is_none()
                && used.is_none()
                && limit.is_none()
                && remaining.is_none()
                && reset.is_none()
                && expires.is_none()
                && !window["unlimited"].is_boolean()
                && !window["enabled"].is_boolean()
            {
                return None;
            }
            let key = display_text(Some(&window["key"]), 64)
                .filter(|key| {
                    key.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                })
                .unwrap_or_else(|| format!("usage-{}", index + 1));
            let mut row = json!({
                "key":key,
                "label":display_text(Some(&window["label"]),80).as_deref().unwrap_or("Usage"),
                "usedPercent":used_pct,"remainingPercent":remaining_pct,"resetAt":reset,
                "windowMinutes":number(&window["windowMinutes"]),"used":used,"limit":limit,
                "unit":display_text(Some(&window["unit"]),24)
            });
            if let Some(kind) = window["kind"]
                .as_str()
                .filter(|kind| ["rate_limit", "balance", "spend", "extra_usage"].contains(kind))
            {
                row["kind"] = json!(kind);
            }
            for (key, value) in [
                ("remaining", json!(remaining)),
                ("expiresAt", json!(expires)),
                ("unlimited", window["unlimited"].clone()),
                ("enabled", window["enabled"].clone()),
            ] {
                if object.contains_key(key)
                    && (key == "remaining" || key == "expiresAt" || value.is_boolean())
                {
                    row[key] = value;
                }
            }
            if window["status"] == "cached"
                && let Some(stamp) = stamp(&window["sampledAt"])
            {
                row["status"] = json!("cached");
                row["sampledAt"] = json!(stamp);
            }
            Some(row)
        })
        .collect()
}

fn label(id: &str) -> &str {
    aac_providers::provider(id)
        .map(|row| {
            row.analytics
                .as_ref()
                .map_or(row.label, |analytics| analytics.label)
        })
        .unwrap_or(id)
}

pub(super) fn additional(
    source: &Source,
    host: &str,
    host_label: &str,
    raw: Option<&Value>,
) -> Value {
    let raw = raw.unwrap_or(&Value::Null);
    let email = email(&raw["email"]);
    let plan = display_text(Some(&raw["plan"]), 48).filter(|plan| {
        plan.as_bytes()[0].is_ascii_alphabetic()
            && plan
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b" ._+-".contains(&b))
    });
    let mut status = raw["status"]
        .as_str()
        .filter(|status| {
            matches!(
                *status,
                "ok" | "cached" | "needs_sign_in" | "error" | "unavailable"
            )
        })
        .unwrap_or("unavailable");
    let mut windows = match status {
        "ok" | "cached" if source.provider == "antigravity" => raw["windows"]
            .as_array()
            .into_iter()
            .flatten()
            .take(256)
            .filter_map(aac_views::antigravity::pool_window_value)
            .collect(),
        "ok" | "cached" => windows(&raw["windows"], 256),
        _ => Vec::new(),
    };
    let invalid_muse = source.provider == "muse"
        && (email.is_none() || plan.is_none())
        && matches!(status, "ok" | "cached");
    if invalid_muse || (windows.is_empty() && matches!(status, "ok" | "cached")) {
        status = "error";
        windows.clear();
    }
    let message = match status {
        "ok" | "cached" => None,
        "needs_sign_in" => Some("The saved account needs to sign in again."),
        "error" if invalid_muse => Some("The saved Muse account identity could not be verified."),
        "error" => Some("Account usage is temporarily unavailable."),
        _ => Some("Saved account usage is unavailable on this computer."),
    };
    let label = label(&source.provider);
    let verified = raw["verifiedSource"].is_object();
    let fallback = if verified {
        label
    } else {
        email.as_deref().unwrap_or(label)
    };
    let mut row = json!({
        "id":source.id, "provider":source.provider, "providerLabel":label,
        "label":source.label.as_deref().unwrap_or(fallback),
        "email":email,"plan":plan,"platform":source.platform
    });
    if host != source.platform {
        row["host"] = json!(host);
    }
    row["source"] = json!(format!("Account on {host_label}"));
    if let Some(computer) = raw["verifiedSource"]["host"].as_str() {
        apply_verified_source(&mut row, computer, &raw["verifiedSource"]);
    }
    row["status"] = json!(status);
    if status == "cached" {
        row["cacheReason"] = json!(raw["cacheReason"].as_str().unwrap_or("outcome_unknown"));
    }
    row["message"] = json!(if status == "cached" && raw["verifiedSource"].is_object() {
        Some(match row["cacheReason"].as_str() {
            Some("rate_limited") => {
                "Usage refresh is rate limited; showing the last successful reading."
            }
            Some("read_failed") => {
                "The usage read failed or was skipped; showing the last successful reading."
            }
            _ => "The previous usage read outcome was not recorded; showing the saved reading.",
        })
    } else {
        message
    });
    row["fetchedAt"] = json!(stamp(&raw["fetchedAt"]));
    row["sampledAt"] = json!(stamp(&raw["sampledAt"]));
    row["isActive"] = json!(false);
    row["windows"] = json!(windows);
    row["capabilities"] = capabilities();
    row
}

pub(super) fn list_problem(row: &mut Value, problem: &str) {
    row["listProblem"] = json!(problem);
    row["message"] = match row["message"].as_str().filter(|words| !words.is_empty()) {
        Some(words) => json!(format!("{words} {problem}")),
        None => json!(problem),
    };
}

pub(super) fn tell_list_problem(
    rows: &mut Vec<Value>,
    provider: &str,
    problem: &str,
    desktop: Desktop,
) {
    if !rows.iter().any(|row| row["provider"] == provider) {
        rows.push(unlisted(provider, desktop));
    }
    for row in rows.iter_mut().filter(|row| row["provider"] == provider) {
        list_problem(row, problem);
    }
}

fn unlisted(provider: &str, desktop: Desktop) -> Value {
    let platform = if provider == "claude" {
        desktop.word()
    } else {
        "ubuntu"
    };
    let source = Source {
        id: format!("{provider}:usage"),
        provider: provider.into(),
        platform: platform.into(),
        ssh_host: None,
        label: None,
        email: None,
        credential: super::sources::Credential::Discover,
        created_at: None,
        created_by: None,
        discovered_key: None,
    };
    let (host, name) = super::producer::source_host(platform, None);
    let mut row = additional(&source, &host, &name, None);
    row["message"] = Value::Null;
    row
}

fn apply_verified_source(row: &mut Value, host: &str, verified: &Value) {
    let computers: Value =
        serde_json::from_str(crate::account_reads::COMPUTERS).expect("bundled computers");
    let computer = &computers[host];
    let Some(label) = computer["label"].as_str() else {
        return;
    };
    let Some(os) = computer["os"].as_str() else {
        return;
    };
    let platform = if os == "linux" { "ubuntu" } else { os };
    let quota = if verified["linked"] == true {
        "native subscription quota"
    } else {
        "quota"
    };
    let fallback = if verified["fallback"] == true {
        " (fallback)"
    } else {
        ""
    };
    row["source"] = json!(format!("Verified {quota} on {label}{fallback}"));
    if row["provider"] != "claude" {
        row["platform"] = json!(platform);
    }
    if row["platform"] != host {
        row["host"] = json!(host);
    } else if let Some(fields) = row.as_object_mut() {
        fields.remove("host");
    }
}

pub(super) fn claude(
    profile: &Value,
    desktop: Desktop,
    raw: Option<&Value>,
    history: Option<&Value>,
) -> Option<Value> {
    let email = email(&profile["email"])?;
    let id = profile["id"].as_str();
    let raw = raw.unwrap_or(&Value::Null);
    let windows = windows(&raw["windows"], 256);
    let live = !windows.is_empty() && matches!(raw["status"].as_str(), Some("ok" | "cached"));
    let mut launchers = Vec::new();
    if profile["mac"]["canOpen"] == true {
        launchers.push("mac");
    }
    if id.is_some() && profile["windows"].is_object() {
        launchers.push("windows");
    }
    let fallback = id.unwrap_or(&email);
    let label = profile["label"]
        .as_str()
        .filter(|label| super::sources::valid_label(label))
        .unwrap_or(fallback);
    let place = if desktop == Desktop::Mac {
        "Mac"
    } else {
        "Windows"
    };
    let mut row = json!({
        "id":format!("claude:{fallback}"),"provider":"claude","providerLabel":"Claude","label":label,
        "email":email,"plan":if live { display_text(Some(&raw["plan"]),80) } else {None},
        "platform":desktop.word(),"source":if live && raw.get("profileId").is_none() {
            "Verified quota on Windows".to_owned()
        } else if live {
            "Claude Desktop live quota on Windows".to_owned()
        } else {
            format!("Claude desktop on {place}")
        },
        "status":if live { raw["status"].as_str().unwrap_or("cached") } else { "unavailable" }
    });
    if live && matches!(raw["planClass"].as_str(), Some("max" | "pro")) {
        row["planClass"] = raw["planClass"].clone();
    }
    if live
        && raw["resetIneligibleReason"]
            .as_str()
            .is_some_and(super::contract::is_reset_ineligible_reason)
    {
        row["resetIneligibleReason"] = raw["resetIneligibleReason"].clone();
    }
    if raw["status"] == "cached" && live {
        row["cacheReason"] = json!("read_failed");
    }
    if let Some(read) = raw.get("claudeDesktop") {
        row["claudeDesktop"] = read.clone();
    }
    row["message"] = if live {
        Value::Null
    } else {
        json!("Claude desktop usage is temporarily unavailable.")
    };
    row["fetchedAt"] = json!(stamp(&raw["fetchedAt"]));
    row["sampledAt"] = json!(stamp(&raw["sampledAt"]));
    if let Some(history) = history {
        apply_claude_history(&mut row, history);
    } else {
        row["windows"] = json!(windows);
    }
    row["isActive"] = json!(false);
    row["capabilities"] =
        json!({"codexProfile":null,"claudeProfileId":id,"claudePlatforms":launchers});
    Some(row)
}

fn apply_claude_history(row: &mut Value, sample: &Value) {
    let (status, message) = match sample["status"].as_str() {
        Some("cached") => (
            "cached",
            "Live Claude usage was not read; showing the earlier desktop history sample.",
        ),
        Some("needs-sign-in") => (
            "needs_sign_in",
            "No usage sample is available. This profile may need its first sign-in on this computer.",
        ),
        _ => (
            "unavailable",
            "Claude desktop usage is temporarily unavailable.",
        ),
    };
    let mut raw = Vec::new();
    let fields = [
        ("fiveHour", "five_hour", "5-hour limit", Some(300)),
        ("weekly", "seven_day", "Weekly limit", Some(10080)),
        ("weeklyOpus", "seven_day_opus", "Opus weekly", Some(10080)),
        (
            "weeklySonnet",
            "seven_day_sonnet",
            "Sonnet weekly",
            Some(10080),
        ),
        ("extra", "extra_usage", "Extra usage", None),
    ];
    for (field, key, label, minutes) in fields {
        if let Some(used) = number(&sample["utilization"][field]) {
            let mut window =
                json!({"key":key,"label":label,"usedPercent":used,"windowMinutes":minutes});
            if field == "extra" {
                window["kind"] = json!("extra_usage");
            }
            raw.push(window);
        }
    }
    row["status"] = json!(status);
    row["message"] = json!(message);
    row["fetchedAt"] = json!(stamp(&sample["fetchedAt"]));
    row["sampledAt"] = json!(stamp(&sample["sampledAt"]));
    row["windows"] = json!(windows(&json!(raw), 5));
    if status == "cached" {
        row["cacheReason"] = json!("outcome_unknown");
    }
}

pub(super) fn pending_claude(profile: &Value, desktop: Desktop) -> Value {
    let id = profile["id"].as_str().unwrap_or_default();
    let name = if desktop == Desktop::Mac {
        "Mac"
    } else {
        "Windows"
    };
    json!({
        "id":format!("claude:{id}"),"provider":"claude","providerLabel":"Claude",
        "label":profile["label"].as_str().unwrap_or(id),"email":null,"plan":null,
        "platform":desktop.word(),"source":format!("Claude desktop on {name}"),
        "status":"needs_sign_in","message":"Open Claude on Mac or Windows and sign in to finish setting up this profile.",
        "fetchedAt":null,"sampledAt":null,"isActive":false,"windows":[],
        "capabilities":{"codexProfile":null,"claudeProfileId":id,"claudePlatforms":[]},
        "lifecycle":{"state":"pending_sign_in","jobId":null}
    })
}

pub(super) fn codex(
    name: &str,
    active: bool,
    needs_reauth: bool,
    candidate: Option<&Value>,
    sample: Option<&Value>,
    note: Option<&aac_renewal::notes::CodexRenewalNote>,
    display: Option<&str>,
) -> Value {
    let candidate = candidate.unwrap_or(&Value::Null);
    let sample = sample.unwrap_or(&Value::Null);
    let windows = windows(&sample["windows"], 256);
    let status = if needs_reauth {
        "needs_sign_in"
    } else if matches!(sample["status"].as_str(), Some("ok" | "cached")) && !windows.is_empty() {
        sample["status"].as_str().unwrap_or("unavailable")
    } else {
        "unavailable"
    };
    let mut row = json!({
        "id":format!("codex:{name}"),"provider":"codex","providerLabel":"Codex","label":display.filter(|s| !s.is_empty()).unwrap_or(name),
        "email":email(&candidate["email"]),"plan":display_text(Some(&candidate["plan"]),80),
        "platform":"ubuntu","source":if sample["usageSource"] == "local" {"Codex local quota"} else {"Codex saved login on Ubuntu"},"status":status
    });
    if status == "cached" {
        row["cacheReason"] = json!("read_failed");
    }
    row["message"] = match note {
        Some(note) => json!(note.message),
        None => match status {
            "needs_sign_in" => json!("This saved Codex login needs to be renewed."),
            "cached" => json!(
                "The Codex usage read failed or was skipped; showing the last successful reading."
            ),
            "unavailable" => json!("Codex usage is temporarily unavailable."),
            _ => Value::Null,
        },
    };
    if let Some(word) = note.and_then(|note| note.status) {
        row["status"] = json!(word);
    }
    row["fetchedAt"] = json!(stamp(&sample["fetchedAt"]));
    row["sampledAt"] = json!(stamp(&sample["sampledAt"]));
    row["isActive"] = json!(active);
    row["windows"] = json!(windows);
    row["capabilities"] = json!({"codexProfile":name,"claudeProfileId":null,"claudePlatforms":[]});
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_labels_keep_the_old_hand_list() {
        assert_eq!(label("antigravity"), "Antigravity");
        assert_eq!(label("qwen"), "Qwen token plan");
        assert_eq!(label("zai"), "Z.ai coding plan");
        assert_eq!(label("opencode-go"), "OpenCode Go");
        assert_eq!(label("retired-provider"), "retired-provider");
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn a_claude_row_id_stays_the_profile_id_whatever_its_label() {
        let launcher = json!({"launcherName":"Claude","canOpen":true});
        let named =
            json!({"id":"work","email":"w@example.com","label":"Work Claude","mac":launcher});
        let row = claude(&named, Desktop::Mac, None, None).unwrap();
        assert_eq!(row["id"], "claude:work");
        assert_eq!(row["label"], "Work Claude");
        let unnamed = json!({"id":"work","email":"w@example.com","mac":launcher});
        let row = claude(&unnamed, Desktop::Mac, None, None).unwrap();
        assert_eq!(
            (row["id"].clone(), row["label"].clone()),
            (json!("claude:work"), json!("work"))
        );
        let no_id = json!({"email":"w@example.com","label":"Home","mac":launcher});
        let row = claude(&no_id, Desktop::Mac, None, None).unwrap();
        assert_eq!(row["id"], "claude:w@example.com");
        assert_eq!(row["label"], "Home");
        let blank = json!({"id":"work","email":"w@example.com","label":"   ","mac":launcher});
        assert_eq!(
            claude(&blank, Desktop::Mac, None, None).unwrap()["label"],
            "work"
        );
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn a_claude_desktop_reading_carries_its_computer() {
        let profile = json!({
            "id":"work","email":"w@example.com",
            "mac":{"canOpen":true},"windows":{"isDefault":true}
        });
        let raw = json!({
            "status":"ok","plan":"Max",
            "sampledAt":"2026-12-20T10:00:00Z","fetchedAt":"2026-12-20T10:00:00Z",
            "windows":[{"key":"five_hour","label":"5-hour limit","usedPercent":42}],
            "claudeDesktop":{"host":"alexis","profiles":["work"]}
        });
        let row = claude(&profile, Desktop::Windows, Some(&raw), None).unwrap();
        assert_eq!(
            row["claudeDesktop"],
            json!({"host":"alexis","profiles":["work"]})
        );
        let mut code = raw;
        code.as_object_mut().unwrap().remove("claudeDesktop");
        assert!(
            claude(&profile, Desktop::Windows, Some(&code), None)
                .unwrap()
                .get("claudeDesktop")
                .is_none()
        );
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn an_owner_email_is_shown_beside_a_missing_provider_email_and_never_replaces_it() {
        let mut source: Source = serde_json::from_value(json!({
            "id":"opencode-go:acct:0123abcd","provider":"opencode-go","platform":"ubuntu",
            "sshHost":null,"label":"Account 2","email":"go@example.com",
            "credential":{"kind":"aac-key","keyId":"0123abcd"},"createdAt":null,"createdBy":null
        }))
        .expect("a registry entry");
        let mut row = additional(&source, "ubuntu", "Ubuntu", None);
        owner_email(&mut row, &source);
        assert_eq!(
            (&row["label"], &row["email"], &row["ownerEmail"]),
            (&json!("Account 2"), &Value::Null, &json!("go@example.com"))
        );
        let provider = json!({"status":"ok","email":"real@example.com","windows":[{"key":"w","label":"Weekly","usedPercent":3}]});
        let mut row = additional(&source, "ubuntu", "Ubuntu", Some(&provider));
        owner_email(&mut row, &source);
        assert_eq!(row["email"], "real@example.com");
        assert!(row.get("ownerEmail").is_none());
        source.email = None;
        let mut row = additional(&source, "ubuntu", "Ubuntu", None);
        owner_email(&mut row, &source);
        assert!(row.get("ownerEmail").is_none());
    }
}
