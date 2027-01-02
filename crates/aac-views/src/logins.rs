//! Every value passes through an allowlist into [`aac_api::logins::LoginRow`], whose type has no field for a secret;
//! text that looks like a credential, a path or a link is dropped (`display_text`), so a token pasted into a label
//! cannot reach the page either.
use crate::antigravity::{display_text_value, email_value};
use aac_api::login_delivery::DeliveredLogin;
use aac_api::logins::{LOGINS_VIEW_VERSION, LoginCounts, LoginRow, LoginsView};
use serde_json::Value;
use std::collections::BTreeMap;
#[allow(missing_docs)]
pub mod tool_inventory;

const DAY_MS: i64 = 86_400_000;
const HOUR_MS: i64 = 3_600_000;
const EXPIRING_DAYS: i64 = 7;
const DELIVERED_EXPIRING_DAYS: i64 = 30;
const UNSAFE_SETTINGS_ERROR: &str = "settings file is not private";
static ORDER: std::sync::LazyLock<Vec<&'static str>> = std::sync::LazyLock::new(|| {
    aac_providers::analytics_provider_table()
        .into_iter()
        .map(|(id, _, _)| id)
        .collect()
});

fn text(value: Option<&Value>, max: usize) -> Option<String> {
    display_text_value(value, max)
}

fn name(value: Option<&Value>) -> Option<String> {
    let s = value?.as_str()?.trim();
    ((1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._- ".contains(&b)))
    .then(|| s.to_owned())
}

fn instant(value: Option<&Value>) -> Option<(String, i64)> {
    let s = value?.as_str()?;
    let ms = aac_num::ecma::parse_instant(s)?;
    Some((aac_num::ecma::to_iso_string(ms)?, ms))
}

/// One profile this computer signs in with a delivered static Claude token instead of a sign-in
/// file: the account it was delivered for, and its end when the owner gave one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaticToken {
    /// The delivered account (`claude:<profile>`).
    pub account: String,
    /// When the token ends, in the row's own words.
    pub ends_at: Option<String>,
    /// The same end on this clock.
    pub ends_ms: Option<i64>,
}

struct StaticProfile {
    token: StaticToken,
    end_read: bool,
}

fn static_tokens(sign_in: &[Value]) -> BTreeMap<(String, String), StaticProfile> {
    sign_in
        .iter()
        .filter_map(|row| {
            let host = name(row.get("machine")).or_else(|| name(row.get("platform")))?;
            let profile = name(row.get("name"))?;
            let account = text(row.get("account"), 128)?;
            let _ = row.get("staticToken")?.as_str()?;
            let end_read = matches!(
                row.get("state").and_then(Value::as_str),
                Some("ok" | "warn" | "critical" | "logged_out")
            );
            let ends = instant(row.get("loggedOutAt")).filter(|_| end_read);
            Some((
                (host, profile),
                StaticProfile {
                    token: StaticToken {
                        account,
                        ends_at: ends.as_ref().map(|(iso, _)| iso.clone()),
                        ends_ms: ends.map(|(_, at)| at),
                    },
                    end_read,
                },
            ))
        })
        .collect()
}

fn computer_label(host: &str) -> String {
    let registry = aac_status::computers::registry();
    let by_key = registry.get(host);
    let row = by_key
        .or_else(|| aac_status::computers::computer(host))
        .or_else(|| {
            aac_status::computers::named_computer(host).and_then(aac_status::computers::computer)
        });
    row.and_then(|r| r["label"].as_str())
        .map_or_else(|| host.to_owned(), str::to_owned)
}

fn computer_os(host: &str) -> Option<&'static str> {
    let registry = aac_status::computers::registry();
    let row = registry
        .get(host)
        .or_else(|| aac_status::computers::computer(host))
        .or_else(|| {
            aac_status::computers::named_computer(host).and_then(aac_status::computers::computer)
        })?;
    match row["os"].as_str()? {
        "mac" | "macos" => Some("mac"),
        "linux" => Some("linux"),
        "windows" => Some("windows"),
        _ => None,
    }
}

fn claude_location(host: Option<&str>) -> &'static str {
    match host.and_then(computer_os) {
        Some("mac") => "Mac Keychain",
        Some(_) => "Sign-in file",
        None => "Not known",
    }
}

fn account_location(provider: &str, source: &str, host: Option<&str>) -> &'static str {
    let has = |word: &str| source.contains(word);
    if has("T3 login") {
        "T3 instance home"
    } else if has("saved login") {
        "AAC saved copy"
    } else if has("Pasted") {
        "Pasted browser session"
    } else if has("console") {
        "Browser session"
    } else if has("Claude desktop") {
        "Claude desktop app"
    } else if has("Dashboard key") || source == "Cursor API key" {
        "AAC key store"
    } else if has("User environment") {
        "Environment variable"
    } else if has("Qwen Code") {
        "Qwen Code settings"
    } else if has("OpenCode") {
        "OpenCode settings"
    } else if has("OMP") {
        "OMP settings"
    } else if has("Codex local quota") {
        "Codex home"
    } else {
        match provider {
            "claude" => claude_location(host),
            "codex" => "Codex home",
            "antigravity" => "Antigravity app",
            "muse" => "Muse sign-in",
            "cursor" => "Cursor app",
            _ => "Not published",
        }
    }
}

fn days_word(days: i64) -> String {
    if days == 1 {
        "1 day".into()
    } else {
        format!("{days} days")
    }
}

fn relative(at: i64, now: i64) -> String {
    let delta = at - now;
    if delta >= DAY_MS {
        format!("in {}", days_word(delta / DAY_MS))
    } else if delta >= HOUR_MS {
        let h = delta / HOUR_MS;
        format!("in {h} hour{}", if h == 1 { "" } else { "s" })
    } else if delta > 0 {
        "within the hour".into()
    } else if -delta >= DAY_MS {
        format!("ended {} ago", days_word(-delta / DAY_MS))
    } else {
        "ended today".into()
    }
}

fn ago(at: i64, now: i64) -> String {
    let delta = (now - at).max(0);
    if delta >= DAY_MS {
        format!("{} ago", days_word(delta / DAY_MS))
    } else if delta >= HOUR_MS {
        let h = delta / HOUR_MS;
        format!("{h} hour{} ago", if h == 1 { "" } else { "s" })
    } else {
        "within the hour".into()
    }
}

fn provider_facts(provider: &str) -> (&'static str, &'static str, &'static str, &'static str) {
    match provider {
        "claude" => ("renewed", "Auto-renewed", "Claude Code", "AAC runner"),
        "codex" => ("tool", "Tool sign-in", "Codex", "Codex itself"),
        "antigravity" => ("tool", "Tool sign-in", "Antigravity", "Antigravity itself"),
        "muse" => ("tool", "Tool sign-in", "Muse", "Muse itself"),
        "cursor" => ("tool", "Tool sign-in", "Cursor app", "Cursor itself"),
        "qwen" => (
            "tool",
            "Browser session",
            "Qwen console",
            "You, in the browser",
        ),
        _ => ("static", "API key", "API key", "You, by hand"),
    }
}

/// What the card says about an account, from its whole row: a refused key is called by its badge,
/// still needing you, and only a row with no refused credential asks for a sign-in.
fn status_health(status: &str, badge: &str) -> (&'static str, &'static str) {
    match aac_core::usage_words::next_step(status, badge) {
        aac_core::usage_words::NextStep::ReplaceKey => {
            ("needs_you", aac_core::usage_words::NEW_KEY_BADGE)
        }
        _ => match status {
            "ok" => ("ok", "Working"),
            "cached" => ("ok", "Working, cached"),
            "needs_sign_in" => ("needs_you", "Sign in again"),
            _ => ("unknown", "Not read"),
        },
    }
}

fn severity(health: &str) -> u8 {
    match health {
        "needs_you" => 0,
        "ended" => 1,
        "expiring" => 2,
        "unknown" => 3,
        _ => 4,
    }
}

fn order(provider: &str) -> usize {
    ORDER
        .iter()
        .position(|p| *p == provider)
        .unwrap_or(ORDER.len())
}

fn unsafe_settings(sign_in: &[Value]) -> std::collections::BTreeSet<(String, String)> {
    sign_in
        .iter()
        .filter_map(|row| {
            if row.get("provider")?.as_str()? != "claude" {
                return None;
            }
            if row.get("settingsWarning")?.as_str()? != UNSAFE_SETTINGS_ERROR {
                return None;
            }
            let host = scan_host(row)?;
            let profile = name(row.get("name"))?;
            Some((host, profile))
        })
        .collect()
}

fn with_settings_warning(
    signed_in: Option<(&'static str, &'static str)>,
    settings_unsafe: bool,
) -> (&'static str, String) {
    match (signed_in, settings_unsafe) {
        (Some((health, text)), false) => (health, text.into()),
        (Some((health, text)), true) if health != "ok" && health != "unknown" => {
            ("needs_you", format!("{text}, settings file not private"))
        }
        _ => ("needs_you", "Settings file not private".into()),
    }
}

pub(super) fn end_health(
    ends_at: Option<i64>,
    renews_itself: bool,
    healthy: &'static str,
    now: i64,
) -> (&'static str, &'static str) {
    match ends_at {
        Some(at) if at <= now => ("ended", "Ended"),
        Some(at) if !renews_itself && at - now <= EXPIRING_DAYS * DAY_MS => {
            ("expiring", "Ends soon")
        }
        _ if renews_itself => ("ok", "Renews itself"),
        _ => ("ok", healthy),
    }
}

fn renewal_row(
    row: &Value,
    needs: &[(String, String)],
    runner: &str,
    now: i64,
    tokens: &BTreeMap<(String, String), StaticProfile>,
    unsafe_set: &std::collections::BTreeSet<(String, String)>,
) -> Option<LoginRow> {
    let host = name(row.get("host"))?;
    let profile = name(row.get("profile"))?;
    let email = email_value(row.get("email"));
    let state = row.get("state")?.as_str()?;
    let auto = row.get("autoRenew") != Some(&Value::Bool(false));
    let ends = instant(row.get("signInEndsAt"));
    let last = instant(row.get("lastRenewAt"));
    let settings_unsafe = unsafe_set.contains(&(host.clone(), profile.clone()));
    if !settings_unsafe && let Some(token) = tokens.get(&(host.clone(), profile.clone())) {
        return Some(static_row(&host, &profile, token, now));
    }
    let need = email
        .as_ref()
        .and_then(|e| needs.iter().find(|(who, _)| who == e).map(|(_, r)| r));
    let signed_in: (&str, &str) = match state {
        "logged_out" => ("needs_you", "Signed out"),
        "no_refresh_token" => ("needs_you", "Needs sign-in"),
        "not_signed_in" => ("needs_you", "Not signed in"),
        "unreadable" => ("unknown", "Unreadable"),
        "no_end_date" => ("unknown", "No end date"),
        _ => end_health(ends.as_ref().map(|(_, at)| *at), auto, "Working", now),
    };
    let (health, health_text) = with_settings_warning(Some(signed_in), settings_unsafe);
    let (health, health_text) = match need {
        Some(reason) if health != "needs_you" => (
            "needs_you",
            if reason == "captcha" {
                format!("CAPTCHA on {}", computer_label(runner))
            } else {
                "Needs you".into()
            },
        ),
        _ => (health, health_text),
    };
    let account = email.unwrap_or_else(|| profile.clone());
    Some(LoginRow {
        id: format!("claude:{host}:{profile}"),
        provider: "claude".into(),
        provider_label: "Claude".into(),
        account,
        computer: computer_label(&host),
        tool: format!("Claude Code · {profile}"),
        location: if settings_unsafe {
            "Claude settings"
        } else {
            claude_location(Some(&host))
        }
        .into(),
        kind: if auto { "renewed" } else { "tool" }.into(),
        kind_label: if auto { "Auto-renewed" } else { "Tool sign-in" }.into(),
        ends_text: ends
            .as_ref()
            .map_or_else(|| "Not known".into(), |(_, at)| relative(*at, now)),
        ends_at: ends.map(|(iso, _)| iso),
        renewer: if auto {
            format!("AAC runner on {}", computer_label(runner))
        } else {
            "You".into()
        },
        health: health.into(),
        health_text,
        last_renewal: last.map(|(_, at)| ago(at, now)).unwrap_or_default(),
        ..LoginRow::default()
    })
}

fn static_row(host: &str, profile: &str, on: &StaticProfile, now: i64) -> LoginRow {
    let token = &on.token;
    let ended = on.end_read && token.ends_ms.is_some_and(|at| at <= now);
    let soon = on.end_read
        && token
            .ends_ms
            .is_some_and(|at| (at - now) / DAY_MS <= DELIVERED_EXPIRING_DAYS);
    let ends_text = match (on.end_read, token.ends_ms) {
        (false, _) => "Not known".into(),
        (true, None) => "No set end".into(),
        (true, Some(at)) => relative(at, now),
    };
    let (health, health_text) = match (on.end_read, ended, soon) {
        (false, _, _) => ("unknown", "Not checked"),
        (true, true, _) => ("ended", "Static token ended"),
        (true, false, true) => ("expiring", "Static token ends soon"),
        (true, false, false) => ("ok", "Static token"),
    };
    LoginRow {
        id: format!("claude:{host}:{profile}"),
        provider: "claude".into(),
        provider_label: "Claude".into(),
        account: token.account.clone(),
        computer: computer_label(host),
        tool: format!("Claude Code · {profile}"),
        location: "Claude settings".into(),
        kind: "static".into(),
        kind_label: "Static token".into(),
        ends_text,
        ends_at: token.ends_at.clone(),
        renewer: "None needed".into(),
        health: health.into(),
        health_text: health_text.into(),
        last_renewal: String::new(),
        ..LoginRow::default()
    }
}

fn scan_host(row: &Value) -> Option<String> {
    name(row.get("machine")).or_else(|| name(row.get("platform")))
}

const UNREAD_SCAN_ERRORS: [&str; 3] = [
    "collection unavailable",
    "no collection route from this host",
    "expiry times unreadable",
];

fn scan_incomplete(row: &Value) -> bool {
    let claude = row.get("provider").and_then(Value::as_str) == Some("claude");
    let discovery = row.get("name").and_then(Value::as_str) == Some("saved-profiles")
        && row.get("configDir").and_then(Value::as_str) == Some("discovery");
    let unread = row.get("state").and_then(Value::as_str) == Some("unavailable")
        && row
            .get("error")
            .and_then(Value::as_str)
            .is_some_and(|error| UNREAD_SCAN_ERRORS.iter().any(|e| error.contains(e)));
    claude && (discovery || unread)
}

fn scan_row(
    row: &Value,
    now: i64,
    tokens: &BTreeMap<(String, String), StaticProfile>,
) -> Option<LoginRow> {
    if row.get("provider")?.as_str()? != "claude" || scan_incomplete(row) {
        return None;
    }
    let host = scan_host(row)?;
    let profile = name(row.get("name"))?;
    let settings_unsafe = row
        .get("settingsWarning")
        .and_then(Value::as_str)
        .is_some_and(|error| error == UNSAFE_SETTINGS_ERROR);
    if !settings_unsafe && let Some(token) = tokens.get(&(host.clone(), profile.clone())) {
        return Some(static_row(&host, &profile, token, now));
    }
    let keychain = row
        .get("error")
        .and_then(Value::as_str)
        .is_some_and(|error| error.contains("keychain"));
    let desktop_unreadable = row.get("error").and_then(Value::as_str)
        == Some(aac_core::signin::CLAUDE_DESKTOP_UNREADABLE_STEP);
    let ends = instant(row.get("loggedOutAt")).or_else(|| instant(row.get("refreshExpiresAt")));
    let signed_in = match row.get("state")?.as_str()? {
        "logged_out" => Some(("needs_you", "Signed out")),
        "ok" | "warn" | "critical" => Some(end_health(
            ends.as_ref().map(|(_, at)| *at),
            false,
            "Working",
            now,
        )),
        "unavailable" if desktop_unreadable => Some((
            "needs_you",
            aac_core::signin::CLAUDE_DESKTOP_UNREADABLE_STEP,
        )),
        "unavailable" if keychain => Some(("unknown", "Keychain not readable")),
        _ => None,
    };
    if signed_in.is_none() && !settings_unsafe {
        return None;
    }
    let (health, health_text) = with_settings_warning(signed_in, settings_unsafe);
    Some(LoginRow {
        id: format!("claude:{host}:{profile}"),
        provider: "claude".into(),
        provider_label: "Claude".into(),
        account: email_value(row.get("email")).unwrap_or_else(|| profile.clone()),
        computer: computer_label(&host),
        tool: if desktop_unreadable {
            "Claude Desktop".into()
        } else {
            format!("Claude Code · {profile}")
        },
        location: if desktop_unreadable {
            "Claude desktop app"
        } else if settings_unsafe {
            "Claude settings"
        } else if keychain {
            "Mac Keychain"
        } else {
            claude_location(Some(&host))
        }
        .into(),
        kind: "tool".into(),
        kind_label: "Tool sign-in".into(),
        ends_text: ends
            .as_ref()
            .map_or_else(|| "Not known".into(), |(_, at)| relative(*at, now)),
        ends_at: ends.map(|(iso, _)| iso),
        renewer: "You".into(),
        health: health.into(),
        health_text,
        last_renewal: String::new(),
        ..LoginRow::default()
    })
}

fn provider_label(provider: &str) -> String {
    aac_providers::provider(provider)
        .map_or_else(|| provider.to_owned(), |row| row.label.to_owned())
}

fn delivered_row(
    login: &DeliveredLogin,
    computer: &str,
    state: &str,
    delivered_at: &str,
    now: i64,
) -> Option<LoginRow> {
    let id = name(Some(&Value::String(login.login_id.clone())))?;
    let host = name(Some(&Value::String(computer.to_owned())))?;
    let provider = name(Some(&Value::String(login.provider.clone())))?.to_ascii_lowercase();
    let label = provider_label(&provider);
    let claude = login.kind == "claude-token";
    if !claude && login.kind != "api-key" {
        return None;
    }
    let account = text(Some(&Value::String(login.account_label.clone())), 128)
        .filter(|words| words != "Not on the Accounts page")
        .or_else(|| text(Some(&Value::String(login.account.clone())), 128))
        .unwrap_or_else(|| "Unnamed account".into());
    let matches = state == "ok";
    let ends = instant(
        login
            .expires_at
            .as_ref()
            .filter(|_| matches)
            .map(|at| Value::String(at.clone()))
            .as_ref(),
    );
    let (health, health_text) = match state {
        "ok" => match login.health.as_str() {
            "ended" => ("ended", "Ended"),
            "expiring" => ("expiring", "Ends soon"),
            "unknown" => ("unknown", "End not known"),
            _ => ("ok", "Delivered"),
        },
        "differs" if login.fingerprint.is_empty() => ("needs_you", "Computers disagree"),
        "differs" => ("needs_you", "Different copy here"),
        "other-end" => ("needs_you", "Other end date here"),
        "backup-only" => ("needs_you", "Only an older backup here"),
        "unreadable" => ("unknown", "Not readable"),
        "other-account" => ("needs_you", "Another login under this id"),
        "wrong-computer" => ("needs_you", "Another computer answered"),
        _ => ("unknown", "Not checked"),
    };
    Some(LoginRow {
        id: format!("static:{id}:{host}"),
        provider_label: label.clone(),
        provider,
        account,
        computer: computer_label(&host),
        tool: if claude {
            "Claude Code token".into()
        } else {
            format!("{label} API key")
        },
        location: "AAC logins folder".into(),
        kind: "static".into(),
        kind_label: if claude { "Static token" } else { "API key" }.into(),
        ends_text: match &ends {
            Some((_, at)) => relative(*at, now),
            None if claude || !matches => "Not known".into(),
            None => "No set end".into(),
        },
        ends_at: ends.map(|(iso, _)| iso),
        renewer: "You, by hand".into(),
        health: health.into(),
        health_text: health_text.into(),
        last_renewal: instant(Some(&Value::String(delivered_at.to_owned())))
            .filter(|_| matches)
            .map(|(_, at)| format!("delivered {}", ago(at, now)))
            .unwrap_or_default(),
        ..LoginRow::default()
    })
}

fn account_row(account: &Value) -> Option<LoginRow> {
    let provider = name(account.get("provider"))?.to_ascii_lowercase();
    let source = account.get("source").and_then(Value::as_str).unwrap_or("");
    let omp_cursor = provider == "cursor" && account["loginLocation"] == "omp";
    let (kind, kind_label, tool, renewer) = if source == "Cursor API key" {
        ("static", "API key", "API key", "You, by hand")
    } else if omp_cursor {
        ("tool", "Tool sign-in", "OMP · Cursor", "OMP itself")
    } else {
        provider_facts(&provider)
    };
    let host = name(account.get("host")).or_else(|| name(account.get("platform")));
    let computer = host
        .as_deref()
        .map_or_else(|| "Not known".into(), computer_label);
    let label = text(account.get("label"), 80);
    let account_text = email_value(account.get("email"))
        .or_else(|| label.clone())
        .unwrap_or_else(|| "Unnamed account".into());
    let profile = name(account.get("profile"));
    let provider_label = text(account.get("providerLabel"), 40).unwrap_or_else(|| provider.clone());
    let tool = match (&provider[..], &profile) {
        ("claude", Some(p)) => format!("{tool} · {p}"),
        _ if kind == "static" => format!("{provider_label} {tool}"),
        _ => tool.to_owned(),
    };
    let status = account.get("status").and_then(Value::as_str).unwrap_or("");
    let badge = account.get("badge").and_then(Value::as_str).unwrap_or("");
    let (health, health_text) = status_health(status, badge);
    let location = if omp_cursor && kind == "tool" {
        "OMP settings"
    } else {
        account_location(&provider, source, host.as_deref())
    };
    let id_part = text(account.get("id"), 128).unwrap_or_else(|| account_text.clone());
    Some(LoginRow {
        id: format!("{provider}:{}:{id_part}", host.as_deref().unwrap_or("-")),
        provider_label,
        provider,
        account: account_text,
        computer,
        tool,
        location: location.into(),
        kind: kind.into(),
        kind_label: kind_label.into(),
        ends_at: None,
        ends_text: if kind == "static" {
            "No set end".into()
        } else {
            "Not published".into()
        },
        renewer: renewer.into(),
        health: health.into(),
        health_text: health_text.into(),
        last_renewal: String::new(),
        ..LoginRow::default()
    })
}

/// Build the view. `accounts` are the dashboard's merged account rows; `renewal` is the Claude renewal runner's
/// report as `ClaudeSignInRenewal::to_json` writes it, when one is published; `sign_in` are the published
/// sign-in rows, whose Central Logins step 3 projection names each profile on a delivered static token.
pub fn compose(
    accounts: &[Value],
    renewal: Option<&Value>,
    sign_in: &[Value],
    delivered: &[DeliveredLogin],
    inventory: &BTreeMap<(String, &'static str), tool_inventory::ToolInventory>,
    now: i64,
) -> LoginsView {
    let mut rows = Vec::new();
    let mut notes = Vec::new();
    let mut claude_emails: Vec<String> = Vec::new();
    let tokens = static_tokens(sign_in);
    let unsafe_set = unsafe_settings(sign_in);
    if let Some(report) = renewal {
        let runner = name(report.get("runner")).unwrap_or_else(|| "unknown".into());
        let needs: Vec<(String, String)> = report["needsYou"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|n| {
                Some((
                    email_value(n.get("email"))?,
                    name(n.get("reason")).unwrap_or_default(),
                ))
            })
            .collect();
        for row in report["signIns"].as_array().into_iter().flatten() {
            if let Some(login) = renewal_row(row, &needs, &runner, now, &tokens, &unsafe_set) {
                claude_emails.push(login.account.clone());
                rows.push(login);
            }
        }
        if report["enabled"] != Value::Bool(false) && report["stale"] == Value::Bool(true) {
            let when = instant(report.get("generatedAt"))
                .map(|(_, at)| format!(" (written {})", ago(at, now)))
                .unwrap_or_default();
            notes.push(format!(
                "The Claude renewal report is old{when}: Claude rows may be out of date."
            ));
        }
    }
    let mut scanned = 0usize;
    let mut incomplete: Vec<String> = Vec::new();
    for row in sign_in {
        if scan_incomplete(row) {
            if let Some(computer) = scan_host(row).map(|host| computer_label(&host))
                && !incomplete.contains(&computer)
            {
                incomplete.push(computer);
            }
            continue;
        }
        let Some(login) = scan_row(row, now, &tokens) else {
            continue;
        };
        if rows.iter().any(|r: &LoginRow| r.id == login.id) {
            continue;
        }
        claude_emails.push(login.account.clone());
        rows.push(login);
        scanned += 1;
    }
    if renewal.is_none() {
        notes.push(if scanned > 0 {
            "No Claude renewal report is published: Claude rows come from each computer's sign-in scan and usage readings, without last renewals.".into()
        } else {
            "No Claude renewal report is published: Claude rows come from usage readings, without end dates.".into()
        });
    }
    for login in delivered {
        for holder in &login.holders {
            if let Some(row) = delivered_row(
                login,
                &holder.computer,
                &holder.state,
                &holder.delivered_at,
                now,
            ) && !rows.iter().any(|r: &LoginRow| r.id == row.id)
            {
                rows.push(row);
            }
        }
    }
    for computer in incomplete {
        notes.push(format!(
            "The sign-in scan on {computer} was incomplete: some of its Claude profiles may be missing."
        ));
    }
    for account in accounts {
        if account.get("hidden") == Some(&Value::Bool(true)) {
            continue;
        }
        let Some(login) = account_row(account) else {
            continue;
        };
        if tool_inventory::ToolProvider::find(&login.provider).is_some()
            && !matches!(
                login.location.as_str(),
                "AAC key store"
                    | "Environment variable"
                    | "Pasted browser session"
                    | "Browser session"
                    | "OpenCode settings"
            )
            && email_value(account.get("email")).is_some_and(|email| {
                tool_inventory::lists_account(inventory, &login.provider, &login.computer, &email)
            })
        {
            continue;
        }
        if login.provider == "claude" && claude_emails.contains(&login.account) {
            continue;
        }
        if !rows.iter().any(|r: &LoginRow| r.id == login.id) {
            rows.push(login);
        }
    }
    tool_inventory::project(accounts, inventory, &mut rows, &mut notes, now);
    rows.sort_by(|a, b| {
        (
            severity(&a.health),
            order(&a.provider),
            &a.account,
            &a.computer,
            &a.tool,
        )
            .cmp(&(
                severity(&b.health),
                order(&b.provider),
                &b.account,
                &b.computer,
                &b.tool,
            ))
    });
    let counts = LoginCounts {
        total: rows.len() as u32,
        needs_you: rows
            .iter()
            .filter(|r| matches!(&r.health[..], "needs_you" | "ended"))
            .count() as u32,
        expiring: rows.iter().filter(|r| r.health == "expiring").count() as u32,
    };
    LoginsView {
        version: LOGINS_VIEW_VERSION,
        generated_at: aac_num::ecma::to_iso_string(now).unwrap_or_default(),
        rows,
        counts,
        notes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tool_inventory::{Location, Read, ToolInventory, ToolLogin, ToolProvider};

    const NOW: i64 = 1_795_000_000_000;

    fn iso(ms: i64) -> String {
        aac_num::ecma::to_iso_string(ms).expect("test value")
    }

    fn empty_inventory() -> BTreeMap<(String, &'static str), ToolInventory> {
        aac_status::computers::registry()
            .as_object()
            .expect("fixture hosts")
            .keys()
            .flat_map(|host| {
                ToolProvider::ALL.map(|provider| {
                    (
                        (host.clone(), provider.id()),
                        ToolInventory {
                            attempted_at: NOW,
                            last_read: Some(Read {
                                started_at: NOW,
                                read_at: NOW,
                                rows: Vec::new(),
                            }),
                        },
                    )
                })
            })
            .collect()
    }

    #[test]
    fn codex_login_inventory_keeps_dashboard_status() {
        let email = ["Fixture", "example.invalid"].join("@");
        let mut inventory = empty_inventory();
        inventory
            .get_mut(&("ubuntu".into(), "codex"))
            .and_then(|snapshot| snapshot.last_read.as_mut())
            .expect("Ubuntu inventory")
            .rows
            .push(ToolLogin {
                account: Some(email.to_lowercase()),
                location: Location::CodexHome,
                ends_at: None,
                changed_at: None,
                renewable: false,
            });
        for (status, health, text) in [
            ("needs_sign_in", "needs_you", "Sign in again"),
            ("unavailable", "unknown", "Not read"),
            ("cached", "ok", "Working, cached"),
            ("ok", "ok", "Present"),
        ] {
            let accounts = [
                json!({"provider": "codex", "email": email, "host": "ubuntu",
                "source": "Codex local quota on Ubuntu", "status": status}),
            ];
            let view = compose(&accounts, None, &[], &[], &inventory, NOW);
            assert_eq!(view.rows.len(), 1);
            assert_eq!(view.rows[0].health, health);
            assert_eq!(view.rows[0].health_text, text);
            assert!(view.rows[0].read_at.is_some());
        }
    }

    #[test]
    fn codex_login_stays_visible_until_its_computer_is_read() {
        let accounts = [
            json!({"provider": "codex", "label": "Fixture", "host": "ubuntu",
            "source": "Codex local quota on Ubuntu", "status": "needs_sign_in"}),
        ];
        let mut inventory = empty_inventory();
        inventory
            .get_mut(&("ubuntu".into(), "codex"))
            .expect("Ubuntu inventory")
            .last_read = None;
        let view = compose(&accounts, None, &[], &[], &inventory, NOW);
        assert_eq!(view.rows.len(), 1);
        assert_eq!(view.rows[0].health_text, "Sign in again");
        assert!(view.rows[0].read_at.is_none());
        let complete = compose(&accounts, None, &[], &[], &empty_inventory(), NOW);
        assert_eq!(complete.rows.len(), 1);
        assert_eq!(complete.rows[0].health_text, "Sign in again");
    }

    #[test]
    fn cursor_usage_fallback_uses_the_omp_location_with_a_grok_source() {
        let account = json!({
            "id":"cursor:fixture", "provider":"cursor", "host":"ubuntu",
            "source":"Grok Build on Ubuntu", "loginLocation":"omp", "status":"ok",
        });
        let row = account_row(&account).expect("Cursor login");
        assert_eq!(row.location, "OMP settings");
        assert_eq!(row.tool, "OMP · Cursor");
        assert_eq!(row.renewer, "OMP itself");

        let mut desktop = account;
        desktop
            .as_object_mut()
            .expect("account")
            .remove("loginLocation");
        let row = account_row(&desktop).expect("Cursor desktop login");
        assert_eq!(row.location, "Cursor app");
        assert_eq!(row.renewer, "Cursor itself");
    }

    #[test]
    fn login_inventory_reports_observed_computers_and_the_last_read_after_failure() {
        let accounts = [
            json!({"id":"codex:merged", "provider":"codex", "platform":"windows",
            "label":"Merged usage account", "source":"Codex T3 login on Windows", "status":"ok"}),
        ];
        let read_at = NOW - HOUR_MS;
        let report = |owner, attempted_at| ToolInventory {
            attempted_at,
            last_read: Some(Read {
                started_at: read_at,
                read_at,
                rows: vec![ToolLogin {
                    location: owner,
                    account: None,
                    ends_at: Some(NOW + 4 * DAY_MS),
                    changed_at: Some(NOW - DAY_MS),
                    renewable: false,
                }],
            }),
        };
        let inventory = BTreeMap::from([
            (("mac".to_owned(), "codex"), report(Location::T3Home, NOW)),
            (
                ("odroid".to_owned(), "codex"),
                report(Location::CodexHome, read_at),
            ),
        ]);
        let view = compose(&accounts, None, &[], &[], &inventory, NOW);
        assert_eq!(view.rows.len(), 3);
        let windows = view
            .rows
            .iter()
            .find(|row| row.computer == "Windows")
            .expect("unread dashboard account");
        assert!(windows.read_at.is_none());
        let mac = view
            .rows
            .iter()
            .find(|row| row.computer == "Mac")
            .expect("last seen");
        assert_eq!(mac.health_text, "Last seen");
        assert_eq!(mac.read_at, Some(iso(read_at)));
        assert_eq!(mac.last_changed_at, Some(iso(NOW - DAY_MS)));
        assert!(mac.last_renewal.is_empty());
        assert_eq!(mac.tool, "T3 Codex");
        let odroid = view
            .rows
            .iter()
            .find(|row| row.computer == "Odroid")
            .expect("observed");
        assert_eq!(odroid.health_text, "Ends soon");
        assert_eq!(odroid.ends_at, Some(iso(NOW + 4 * DAY_MS)));
        assert!(
            view.notes
                .iter()
                .any(|note| note.starts_with("Windows · Codex") && note.ends_with("not read yet."))
        );
    }

    #[test]
    fn a_codex_login_aac_can_renew_says_aac_and_shows_its_end() {
        let inventory: BTreeMap<(String, &'static str), tool_inventory::ToolInventory> =
            BTreeMap::from([(
                ("ubuntu".to_owned(), "codex"),
                serde_json::from_value(json!({
                    "attemptedAt": NOW,
                    "lastRead": {
                        "startedAt": NOW - HOUR_MS,
                        "readAt": NOW - HOUR_MS,
                        "rows": [{"account":"a@example.com", "location":"codex-home",
                                  "endsAt": NOW + 4 * DAY_MS, "changedAt": null,
                                  "renewable": true}],
                    }
                }))
                .expect("a codex login with an end and a refresh token"),
            )]);
        let accounts = [
            json!({"id":"codex:1", "provider":"codex", "email":"a@example.com",
                               "host":"ubuntu", "status":"ok"}),
        ];
        let view = compose(&accounts, None, &[], &[], &inventory, NOW);
        let row = view
            .rows
            .iter()
            .find(|row| row.provider == "codex")
            .expect("the codex row");
        assert_eq!(row.ends_text, "in 4 days");
        assert_eq!(row.ends_at, Some(iso(NOW + 4 * DAY_MS)));
        assert_eq!(row.renewer, "AAC");
    }

    #[test]
    fn the_codex_rows_the_page_check_draws_are_the_rows_the_card_makes() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../web-dashboard/tests/browser/checks/fixtures/codex-end-rows.json"
        );
        let text = std::fs::read_to_string(path).expect("the page check's rows");
        let fixture: serde_json::Value =
            serde_json::from_str(&text).expect("the page check's rows");
        let cases = fixture["rows"].as_object().expect("the page check's cases");
        assert!(!cases.is_empty());
        for (name, case) in cases {
            let host = case["host"].as_str().expect("a host").to_owned();
            let account = case["account"].clone();
            let ends = NOW + case["endsInDays"].as_i64().expect("days") * DAY_MS;
            let inventory = BTreeMap::from([(
                (host.clone(), "codex"),
                ToolInventory {
                    attempted_at: NOW,
                    last_read: Some(Read {
                        started_at: NOW,
                        read_at: NOW,
                        rows: vec![ToolLogin {
                            account: Some(
                                account["email"]
                                    .as_str()
                                    .expect("the account's email")
                                    .to_owned(),
                            ),
                            location: Location::CodexHome,
                            ends_at: Some(ends),
                            changed_at: None,
                            renewable: case["renewable"].as_bool().expect("renewable"),
                        }],
                    }),
                },
            )]);
            let view = compose(&[account], None, &[], &[], &inventory, NOW);
            let row = view
                .rows
                .iter()
                .find(|row| row.provider == "codex")
                .expect("the codex row");
            let wanted = &case["row"];
            let word = |key: &str| {
                wanted[key]
                    .as_str()
                    .unwrap_or_else(|| panic!("{name}: {key}"))
            };
            assert_eq!(row.id, word("id"), "{name}");
            assert_eq!(row.provider, word("provider"), "{name}");
            assert_eq!(row.provider_label, word("providerLabel"), "{name}");
            assert_eq!(row.account, word("account"), "{name}");
            assert_eq!(row.computer, word("computer"), "{name}");
            assert_eq!(row.tool, word("tool"), "{name}");
            assert_eq!(row.location, word("location"), "{name}");
            assert_eq!(row.kind, word("kind"), "{name}");
            assert_eq!(row.kind_label, word("kindLabel"), "{name}");
            assert_eq!(row.ends_text, word("endsText"), "{name}");
            assert_eq!(row.ends_at, Some(iso(ends)), "{name}");
            assert_eq!(row.renewer, word("renewer"), "{name}");
            assert_eq!(row.health, word("health"), "{name}");
            assert_eq!(row.health_text, word("healthText"), "{name}");
        }
    }

    #[test]
    fn the_plate_counts_only_the_logins_that_end_soon() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../web-dashboard/tests/browser/checks/fixtures/codex-end-rows.json"
        );
        let text = std::fs::read_to_string(path).expect("the page check's rows");
        let fixture: serde_json::Value =
            serde_json::from_str(&text).expect("the page check's rows");
        let cases = fixture["rows"].as_object().expect("the page check's cases");
        let accounts: Vec<serde_json::Value> =
            cases.values().map(|case| case["account"].clone()).collect();
        let mut inventory = empty_inventory();
        for case in cases.values() {
            let host = case["host"].as_str().expect("a host").to_owned();
            let ends = NOW + case["endsInDays"].as_i64().expect("days") * DAY_MS;
            inventory.insert(
                (host, "codex"),
                ToolInventory {
                    attempted_at: NOW,
                    last_read: Some(Read {
                        started_at: NOW,
                        read_at: NOW,
                        rows: vec![ToolLogin {
                            account: Some(
                                case["account"]["email"]
                                    .as_str()
                                    .expect("the account's email")
                                    .to_owned(),
                            ),
                            location: Location::CodexHome,
                            ends_at: Some(ends),
                            changed_at: None,
                            renewable: case["renewable"].as_bool().expect("renewable"),
                        }],
                    }),
                },
            );
        }
        let view = compose(&accounts, None, &[], &[], &inventory, NOW);
        assert_eq!(view.counts.total, cases.len() as u32);
        assert_eq!(view.counts.expiring, 1);
        assert_eq!(view.counts.needs_you, 1);
    }

    #[test]
    fn a_renewed_claude_sign_in_reads_its_end_and_renewer_per_computer() {
        let report = json!({
            "runner": "mac", "generatedAt": iso(NOW), "stale": false, "needsYou": [],
            "signIns": [{"host": "1070ti", "profile": "gmail", "email": "a@example.com", "state": "ok",
                         "signInEndsAt": iso(NOW + 22 * DAY_MS + 5), "autoRenew": true,
                         "lastRenewAt": iso(NOW - 3 * DAY_MS)}]
        });
        let view = compose(&[], Some(&report), &[], &[], &empty_inventory(), NOW);
        assert_eq!(view.rows.len(), 1);
        let row = &view.rows[0];
        assert_eq!(row.computer, "1070ti");
        assert_eq!(row.tool, "Claude Code · gmail");
        assert_eq!(row.kind, "renewed");
        assert_eq!(row.ends_text, "in 22 days");
        assert_eq!(row.renewer, "AAC runner on Mac");
        assert_eq!(row.health, "ok");
        assert_eq!(row.last_renewal, "3 days ago");
        assert!(view.notes.is_empty());
    }

    #[test]
    fn a_captcha_wait_and_an_ended_sign_in_sort_first_and_count() {
        let report = json!({
            "runner": "mac", "generatedAt": iso(NOW - 5 * HOUR_MS), "stale": true,
            "needsYou": [{"email": "b@example.com", "reason": "captcha", "how": "x", "since": iso(NOW)}],
            "signIns": [
                {"host": "mac", "profile": "default", "email": "a@example.com", "state": "ok",
                 "signInEndsAt": iso(NOW + 30 * DAY_MS)},
                {"host": "mac", "profile": "me", "email": "b@example.com", "state": "ok",
                 "signInEndsAt": iso(NOW + 30 * DAY_MS)},
                {"host": "alexis", "profile": "party", "email": "c@example.com", "state": "ok",
                 "signInEndsAt": iso(NOW - DAY_MS - 1), "autoRenew": false}
            ]
        });
        let view = compose(&[], Some(&report), &[], &[], &empty_inventory(), NOW);
        let health: Vec<&str> = view.rows.iter().map(|r| r.health.as_str()).collect();
        assert_eq!(health, ["needs_you", "ended", "ok"]);
        assert_eq!(view.rows[0].health_text, "CAPTCHA on Mac");
        assert_eq!(view.rows[1].computer, "Alexis PC");
        assert_eq!(view.rows[1].ends_text, "ended 1 day ago");
        assert_eq!(view.counts.needs_you, 2);
        assert_eq!(view.notes.len(), 1);
        assert!(view.notes[0].contains("written 5 hours ago"));
    }

    #[test]
    fn a_renewal_switched_off_adds_no_note() {
        let off = json!({
            "runner": "ubuntu", "generatedAt": iso(NOW - 5 * HOUR_MS), "stale": true,
            "enabled": false, "needsYou": [],
            "signIns": [{"host": "ubuntu", "profile": "default", "email": "a@example.com",
                         "state": "ok", "signInEndsAt": iso(NOW + 30 * DAY_MS)}]
        });
        let view = compose(&[], Some(&off), &[], &[], &empty_inventory(), NOW);
        assert!(view.notes.is_empty(), "{:?}", view.notes);
    }

    #[test]
    fn dashboard_accounts_read_their_kind_and_health_and_hidden_ones_stay_out() {
        let accounts = [
            json!({"id": "codex:1", "provider": "codex", "providerLabel": "Codex", "email": "a@example.com",
                   "host": "ubuntu", "status": "needs_sign_in"}),
            json!({"id": "zai:1", "provider": "zai", "providerLabel": "Z.ai", "label": "Main key",
                   "platform": "ubuntu", "status": "ok"}),
            json!({"id": "kimi:1", "provider": "kimi-code", "email": "h@example.com", "hidden": true, "status": "ok"}),
        ];
        let mut inventory = empty_inventory();
        inventory.remove(&("ubuntu".into(), "codex"));
        let view = compose(&accounts, None, &[], &[], &inventory, NOW);
        assert_eq!(view.rows.len(), 2);
        assert_eq!(view.rows[0].provider, "codex");
        assert_eq!(view.rows[0].health, "needs_you");
        assert_eq!(view.rows[0].computer, "Ubuntu");
        assert_eq!(view.rows[0].ends_text, "Not published");
        assert_eq!(view.rows[1].kind, "static");
        assert_eq!(view.rows[1].account, "Main key");
        assert_eq!(view.rows[1].tool, "Z.ai API key");
        assert_eq!(view.rows[1].ends_text, "No set end");
        assert!(
            view.notes
                .iter()
                .any(|note| note.starts_with("No Claude renewal report"))
        );
    }

    #[test]
    fn a_claude_account_the_report_covers_is_not_listed_twice() {
        let report = json!({"runner": "mac", "generatedAt": iso(NOW), "stale": false, "needsYou": [],
            "signIns": [{"host": "mac", "profile": "me", "email": "a@example.com", "state": "ok"}]});
        let accounts = [
            json!({"id": "claude:me", "provider": "claude", "email": "a@example.com", "host": "mac", "status": "ok"}),
            json!({"id": "claude:x", "provider": "claude", "email": "z@example.com", "host": "mac", "status": "ok"}),
        ];
        let view = compose(&accounts, Some(&report), &[], &[], &empty_inventory(), NOW);
        assert_eq!(view.rows.len(), 2);
        assert_eq!(
            view.rows
                .iter()
                .filter(|r| r.account == "a@example.com")
                .count(),
            1
        );
    }

    #[test]
    fn no_secret_in_any_input_reaches_the_view() {
        let token = "sk-ant-oat01-SECRETSECRETSECRET";
        let jwt = "eyJhbGciOiJIUzI1NiJ9.SECRETPAYLOAD";
        let report = json!({"runner": "mac", "generatedAt": iso(NOW), "stale": false,
            "needsYou": [{"email": "a@example.com", "reason": "captcha", "how": format!("paste {token}")}],
            "signIns": [{"host": "mac", "profile": "me", "email": "a@example.com", "state": "ok",
                         "accessToken": token, "refreshToken": jwt, "configDir": "/home/u/.claude-me",
                         "fixCommand": "claude login --token SECRETCMD"}]});
        let accounts = [
            json!({"id": "codex:1", "provider": "codex", "email": "b@example.com", "host": "ubuntu", "status": "ok",
                   "access_token": token, "tokens": {"id_token": jwt}, "authFile": "/home/u/.codex/auth.json",
                   "cookie": "llama_dev_sess=SECRETCOOKIE"}),
            json!({"id": "zai:1", "provider": "zai", "label": token, "host": "ubuntu", "status": "ok",
                   "apiKey": "SECRETKEY"}),
            json!({"id": "qwen:1", "provider": "qwen", "label": jwt, "email": format!("Bearer {token}"),
                   "host": "windows", "status": "ok"}),
        ];
        let view = compose(&accounts, Some(&report), &[], &[], &empty_inventory(), NOW);
        assert_eq!(view.rows.len(), 4);
        let out = serde_json::to_string(&view).expect("test value");
        for leak in [
            "SECRET",
            "sk-ant",
            "eyJ",
            "/home/",
            ".claude",
            "auth.json",
            "Bearer",
            "cookie",
            "llama_dev_sess",
        ] {
            assert!(!out.contains(leak), "{leak} leaked: {out}");
        }
        let keys: std::collections::BTreeSet<String> = view
            .rows
            .iter()
            .flat_map(|r| {
                serde_json::to_value(r)
                    .expect("test value")
                    .as_object()
                    .expect("test value")
                    .keys()
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .collect();
        let allowed = [
            "id",
            "provider",
            "providerLabel",
            "account",
            "computer",
            "tool",
            "location",
            "kind",
            "kindLabel",
            "endsAt",
            "endsText",
            "renewer",
            "health",
            "healthText",
            "lastRenewal",
            "readAt",
            "lastChangedAt",
        ];
        assert!(
            keys.iter().all(|k| allowed.contains(&k.as_str())),
            "{keys:?}"
        );
    }

    #[test]
    fn a_profile_on_a_delivered_static_token_reads_as_that_token() {
        let report = json!({"runner": "ubuntu", "generatedAt": iso(NOW), "stale": false, "needsYou": [],
        "signIns": [
            {"host": "ubuntu", "profile": "default", "email": "a@example.com", "state": "ok",
             "signInEndsAt": iso(NOW + 30 * DAY_MS), "autoRenew": true},
            {"host": "mac", "profile": "party", "email": null, "state": "not_signed_in", "autoRenew": false}
        ]});
        let sign_in = [json!({
            "name": "party", "provider": "claude", "platform": "mac", "machine": "mac",
            "accessExpiresAt": null, "refreshExpiresAt": null,
            "loggedOutAt": "2027-11-29T00:00:00Z", "state": "ok", "fixCommand": "",
            "staticToken": "sha256:b5d781900a1859d1", "account": "work", "renewedBy": "none"
        })];
        let view = compose(&[], Some(&report), &sign_in, &[], &empty_inventory(), NOW);
        let mac = view
            .rows
            .iter()
            .find(|row| row.computer == "Mac")
            .expect("the Mac row");
        assert_eq!(mac.account, "work");
        assert_eq!(mac.kind, "static");
        assert_eq!(mac.kind_label, "Static token");
        assert_eq!(mac.renewer, "None needed");
        assert_eq!(mac.health, "ok");
        assert_eq!(mac.health_text, "Static token");
        assert_eq!(mac.ends_at.as_deref(), Some("2027-11-29T00:00:00.000Z"));
        assert_eq!(mac.ends_text, "in 375 days");
        let ubuntu = view
            .rows
            .iter()
            .find(|row| row.computer == "Ubuntu")
            .expect("the Ubuntu row");
        assert_eq!(ubuntu.kind, "renewed");
        assert_eq!(ubuntu.renewer, "AAC runner on Ubuntu");
    }

    #[test]
    fn holder_end_a_static_profile_whose_end_is_not_read_says_not_checked() {
        let report = json!({"runner": "ubuntu", "generatedAt": iso(NOW), "stale": false, "needsYou": [],
            "signIns": [{"host": "nas1", "profile": "default", "state": "not_signed_in", "autoRenew": false},
                        {"host": "mac", "profile": "party", "state": "not_signed_in", "autoRenew": false}]});
        let sign_in = [
            json!({
                "name": "default", "provider": "claude", "platform": "nas1", "machine": "nas1",
                "accessExpiresAt": null, "refreshExpiresAt": null, "loggedOutAt": null,
                "state": "unavailable", "fixCommand": "", "error": "end of the delivered token not read on this computer",
                "staticToken": "sha256:b5d781900a1859d1", "account": "me", "renewedBy": "none"
            }),
            json!({
                "name": "party", "provider": "claude", "platform": "mac", "machine": "mac",
                "accessExpiresAt": null, "refreshExpiresAt": null, "loggedOutAt": null,
                "state": "ok", "fixCommand": "",
                "staticToken": "sha256:b5d781900a1859d1", "account": "me", "renewedBy": "none"
            }),
        ];
        let view = compose(&[], Some(&report), &sign_in, &[], &empty_inventory(), NOW);
        let row = |id: &str| {
            view.rows
                .iter()
                .find(|row| row.id == id)
                .expect("the profile's row")
        };
        let unread = row("claude:nas1:default");
        assert_eq!(unread.kind, "static");
        assert_eq!(unread.account, "me");
        assert_eq!(unread.renewer, "None needed");
        assert_eq!(unread.health, "unknown");
        assert_eq!(unread.health_text, "Not checked");
        assert_eq!(unread.ends_text, "Not known");
        assert_eq!(unread.ends_at, None);
        let open = row("claude:mac:party");
        assert_eq!(open.health, "ok");
        assert_eq!(open.health_text, "Static token");
        assert_eq!(open.ends_text, "No set end");
        assert_eq!(open.ends_at, None);
        assert_eq!(view.counts.needs_you, 0);
    }

    #[test]
    fn a_profile_with_no_static_token_keeps_its_reading() {
        let report = json!({"runner": "ubuntu", "generatedAt": iso(NOW), "stale": false, "needsYou": [],
            "signIns": [{"host": "nas1", "profile": "party", "email": null, "state": "not_signed_in",
                         "autoRenew": false}]});
        let sign_in = [json!({
            "name": "nas1", "provider": "claude", "platform": "nas1", "machine": "nas1",
            "state": "unavailable", "fixCommand": "", "error": "credentials file missing or unreadable"
        })];
        let view = compose(&[], Some(&report), &sign_in, &[], &empty_inventory(), NOW);
        assert_eq!(view.rows.len(), 1);
        assert_eq!(view.rows[0].health, "needs_you");
        assert_eq!(view.rows[0].health_text, "Not signed in");
        assert_ne!(view.rows[0].renewer, "None needed");
    }

    #[test]
    fn a_static_token_that_ended_reads_as_ended() {
        let report = json!({"runner": "ubuntu", "generatedAt": iso(NOW), "stale": false, "needsYou": [],
            "signIns": [{"host": "mac", "profile": "me", "state": "not_signed_in", "autoRenew": false}]});
        let sign_in = [json!({
            "name": "me", "provider": "claude", "platform": "mac", "machine": "mac",
            "loggedOutAt": iso(NOW - DAY_MS), "state": "logged_out", "fixCommand": "",
            "staticToken": "sha256:b5d781900a1859d1", "account": "me", "renewedBy": "none"
        })];
        let view = compose(&[], Some(&report), &sign_in, &[], &empty_inventory(), NOW);
        assert_eq!(view.rows[0].health, "ended");
        assert_eq!(view.rows[0].health_text, "Static token ended");
        assert_eq!(view.rows[0].ends_text, "ended 1 day ago");
        assert_eq!(view.counts.needs_you, 1);
    }

    #[test]
    fn a_static_token_ending_soon_reads_as_ending_soon() {
        let report = json!({"runner": "ubuntu", "generatedAt": iso(NOW), "stale": false, "needsYou": [],
            "signIns": [{"host": "mac", "profile": "me", "state": "not_signed_in", "autoRenew": false}]});
        let sign_in = [json!({
            "name": "me", "provider": "claude", "platform": "mac", "machine": "mac",
            "loggedOutAt": iso(NOW + 2 * HOUR_MS), "state": "critical", "fixCommand": "",
            "staticToken": "sha256:b5d781900a1859d1", "account": "me", "renewedBy": "none"
        })];
        let view = compose(&[], Some(&report), &sign_in, &[], &empty_inventory(), NOW);
        assert_eq!(view.rows[0].health, "expiring");
        assert_eq!(view.rows[0].health_text, "Static token ends soon");
        assert_eq!(view.rows[0].ends_text, "in 2 hours");
        assert_eq!(view.counts.expiring, 1);
        let later = [json!({
            "name": "me", "provider": "claude", "platform": "mac", "machine": "mac",
            "loggedOutAt": iso(NOW + 31 * DAY_MS), "state": "ok", "fixCommand": "",
            "staticToken": "sha256:b5d781900a1859d1", "account": "me", "renewedBy": "none"
        })];
        let view = compose(&[], Some(&report), &later, &[], &empty_inventory(), NOW);
        assert_eq!(view.rows[0].health, "ok");
        assert_eq!(view.rows[0].health_text, "Static token");
    }

    #[test]
    fn every_row_says_where_its_login_lives_in_words_only() {
        let report = json!({"runner": "ubuntu", "generatedAt": iso(NOW), "stale": false, "needsYou": [],
        "signIns": [
            {"host": "mac", "profile": "me", "email": "a@example.com", "state": "ok",
             "signInEndsAt": iso(NOW + 20 * DAY_MS), "autoRenew": true},
            {"host": "1070ti", "profile": "gmail", "email": "b@example.com", "state": "ok",
             "signInEndsAt": iso(NOW + 20 * DAY_MS), "autoRenew": true},
            {"host": "windows", "profile": "party", "state": "not_signed_in", "autoRenew": false}
        ]});
        let sign_in = [json!({
            "name": "party", "provider": "claude", "platform": "windows", "machine": "windows",
            "loggedOutAt": iso(NOW + 300 * DAY_MS), "state": "ok", "fixCommand": "",
            "staticToken": "sha256:b5d781900a1859d1", "account": "party", "renewedBy": "none"
        })];
        let accounts = [
            json!({"id": "codex:t3", "provider": "codex", "email": "c@example.com", "platform": "ubuntu",
                   "source": "Codex T3 login on Ubuntu", "status": "ok"}),
            json!({"id": "codex:saved", "provider": "codex", "email": "d@example.com", "platform": "ubuntu",
                   "source": "Codex saved login on Ubuntu", "status": "ok"}),
            json!({"id": "antigravity:1", "provider": "antigravity", "email": "e@example.com",
                   "platform": "ubuntu", "source": "native-consumer", "status": "ok"}),
            json!({"id": "qwen:1", "provider": "qwen", "label": "Qwen", "platform": "windows",
                   "source": "Pasted Qwen console session", "status": "ok"}),
            json!({"id": "qwen:2", "provider": "qwen", "label": "Qwen 2", "platform": "mac",
                   "source": "Safari console on Mac", "status": "ok"}),
            json!({"id": "zai:1", "provider": "zai", "label": "Z key", "platform": "ubuntu",
                   "source": "Dashboard key on Ubuntu", "status": "ok"}),
            json!({"id": "kimi:1", "provider": "kimi-code", "label": "K key", "platform": "ubuntu",
                   "source": "User environment on Ubuntu", "status": "ok"}),
            json!({"id": "opencode:1", "provider": "opencode-go", "label": "O key", "platform": "ubuntu",
                   "source": "OpenCode on Ubuntu", "status": "ok"}),
            json!({"id": "claude:desk", "provider": "claude", "email": "f@example.com", "platform": "mac",
                   "source": "Claude desktop on Mac", "status": "ok"}),
            json!({"id": "cursor:1", "provider": "cursor", "label": "Cursor", "platform": "windows",
                   "source": "Cursor API key", "status": "ok"}),
            json!({"id": "zai:2", "provider": "zai", "label": "Verified", "platform": "ubuntu",
                   "source": "Verified quota on Ubuntu /home/u/.zai sk-SECRET", "status": "ok"}),
        ];
        let mut inventory = empty_inventory();
        for (index, provider, location) in [
            (0, "codex", Location::T3Home),
            (1, "codex", Location::SavedCopy),
            (2, "antigravity", Location::AntigravityCli),
        ] {
            inventory
                .get_mut(&("ubuntu".into(), provider))
                .expect("fixture tool")
                .last_read
                .as_mut()
                .expect("read")
                .rows
                .push(ToolLogin {
                    account: accounts[index]["email"].as_str().map(str::to_owned),
                    location,
                    ends_at: None,
                    changed_at: None,
                    renewable: false,
                });
        }
        let view = compose(&accounts, Some(&report), &sign_in, &[], &inventory, NOW);
        let place = |account: &str| {
            view.rows
                .iter()
                .find(|row| row.account == account)
                .map(|row| row.location.clone())
                .unwrap_or_else(|| panic!("{account} missing"))
        };
        assert_eq!(place("a@example.com"), "Mac Keychain");
        assert_eq!(place("b@example.com"), "Sign-in file");
        assert_eq!(place("party"), "Claude settings");
        assert_eq!(place("c@example.com"), "T3 instance home");
        assert_eq!(place("d@example.com"), "AAC saved copy");
        assert_eq!(place("e@example.com"), "Antigravity CLI");
        assert_eq!(place("Qwen"), "Pasted browser session");
        assert_eq!(place("Qwen 2"), "Browser session");
        assert_eq!(place("Z key"), "AAC key store");
        assert_eq!(place("K key"), "Environment variable");
        assert_eq!(place("O key"), "OpenCode settings");
        assert_eq!(place("f@example.com"), "Claude desktop app");
        assert_eq!(place("Cursor"), "AAC key store");
        assert_eq!(place("Verified"), "Not published");
        let out = serde_json::to_string(&view).expect("test value");
        assert!(!out.contains("SECRET") && !out.contains("/home/"), "{out}");
    }

    #[test]
    fn a_t3_sign_in_names_the_tool_that_owns_it() {
        let mut inventory = empty_inventory();
        let mut accounts = Vec::new();
        for (provider, email) in [("codex", "c@example.com"), ("antigravity", "a@example.com")] {
            inventory
                .get_mut(&("1070ti".into(), provider))
                .and_then(|snapshot| snapshot.last_read.as_mut())
                .expect("1070ti inventory")
                .rows
                .push(ToolLogin {
                    account: Some(email.into()),
                    location: Location::T3Home,
                    ends_at: None,
                    changed_at: None,
                    renewable: false,
                });
            accounts.push(
                json!({"provider": provider, "email": email, "host": "1070ti",
                "source": "T3 sign-in on 1070ti", "status": "ok"}),
            );
        }
        let view = compose(&accounts, None, &[], &[], &inventory, NOW);
        let tool = |account: &str| {
            view.rows
                .iter()
                .find(|row| row.account == account)
                .map(|row| (row.tool.clone(), row.location.clone()))
                .unwrap_or_else(|| panic!("{account} missing"))
        };
        assert_eq!(
            tool("c@example.com"),
            ("T3 Codex".into(), "T3 instance home".into())
        );
        assert_eq!(
            tool("a@example.com"),
            ("T3 Antigravity".into(), "T3 instance home".into())
        );
    }

    #[test]
    fn claude_profiles_only_the_sign_in_scan_found_are_listed_per_computer_with_their_end() {
        let sign_in = [
            json!({"name": "me", "provider": "claude", "platform": "mac", "machine": "mac",
                   "configDir": "~/.claude-me", "accessExpiresAt": null,
                   "refreshExpiresAt": iso(NOW + 25 * DAY_MS), "loggedOutAt": iso(NOW + 20 * DAY_MS),
                   "state": "ok", "fixCommand": ""}),
            json!({"name": "spare", "provider": "claude", "platform": "nas1", "machine": "nas1",
                   "refreshExpiresAt": iso(NOW + 3 * DAY_MS), "loggedOutAt": null,
                   "state": "ok", "fixCommand": "", "email": "s@example.com"}),
            json!({"name": "old", "provider": "claude", "platform": "nas1", "machine": "nas1",
                   "loggedOutAt": iso(NOW - DAY_MS), "state": "logged_out", "fixCommand": ""}),
            json!({"name": "work", "provider": "claude", "platform": "mac", "machine": "mac",
                   "state": "unavailable", "fixCommand": "",
                   "error": "keychain locked or access not allowed"}),
            json!({"name": "empty", "provider": "claude", "platform": "odroid", "machine": "odroid",
                   "state": "unavailable", "fixCommand": "", "error": "credentials file missing or unreadable"}),
            json!({"name": "ubuntu", "provider": "claude", "platform": "ubuntu", "machine": "ubuntu",
                   "state": "unavailable", "fixCommand": "", "error": "no collection route from this host"}),
            json!({"name": "codex", "provider": "codex", "platform": "mac", "machine": "mac",
                   "configDir": "~/.codex/auth.json", "state": "unsupported", "fixCommand": ""}),
        ];
        let accounts = [
            json!({"id": "claude:s", "provider": "claude", "email": "s@example.com",
                               "host": "nas1", "status": "ok"}),
        ];
        let view = compose(&accounts, None, &sign_in, &[], &empty_inventory(), NOW);
        let ids: Vec<&str> = view.rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "claude:nas1:old",
                "claude:nas1:spare",
                "claude:mac:work",
                "claude:mac:me"
            ]
        );
        let me = &view.rows[3];
        assert_eq!(me.account, "me");
        assert_eq!(me.computer, "Mac");
        assert_eq!(me.location, "Mac Keychain");
        assert_eq!(me.ends_text, "in 20 days");
        assert_eq!(me.ends_at.as_deref(), Some(iso(NOW + 20 * DAY_MS).as_str()));
        assert_eq!(me.kind, "tool");
        assert_eq!(me.renewer, "You");
        assert_eq!(me.health, "ok");
        let spare = &view.rows[1];
        assert_eq!(spare.account, "s@example.com");
        assert_eq!(spare.location, "Sign-in file");
        assert_eq!(spare.health, "expiring");
        assert_eq!(spare.ends_text, "in 3 days");
        assert_eq!(view.rows[0].health, "needs_you");
        assert_eq!(view.rows[0].health_text, "Signed out");
        assert_eq!(view.rows[2].health, "unknown");
        assert_eq!(view.rows[2].health_text, "Keychain not readable");
        assert_eq!(view.counts.needs_you, 1);
        assert_eq!(view.counts.expiring, 1);
        assert_eq!(view.notes.len(), 2, "{:?}", view.notes);
        assert!(view.notes[0].contains("sign-in scan"), "{:?}", view.notes);
        assert_eq!(
            view.notes[1],
            "The sign-in scan on Ubuntu was incomplete: some of its Claude profiles may be missing."
        );
        let out = serde_json::to_string(&view).expect("test value");
        assert!(
            !out.contains(".claude-me") && !out.contains("auth.json"),
            "{out}"
        );
    }

    #[test]
    fn the_renewal_report_wins_over_the_scan_for_a_profile_both_know() {
        let report = json!({"runner": "ubuntu", "generatedAt": iso(NOW), "stale": false, "needsYou": [],
            "signIns": [{"host": "mac", "profile": "me", "email": "a@example.com", "state": "ok",
                         "signInEndsAt": iso(NOW + 29 * DAY_MS), "autoRenew": true,
                         "lastRenewAt": iso(NOW - DAY_MS)}]});
        let sign_in = [
            json!({"name": "me", "provider": "claude", "platform": "mac", "machine": "mac",
                   "loggedOutAt": iso(NOW + 2 * DAY_MS), "state": "ok", "fixCommand": ""}),
            json!({"name": "spare", "provider": "claude", "platform": "odroid", "machine": "odroid",
                   "loggedOutAt": iso(NOW + 12 * DAY_MS), "state": "ok", "fixCommand": ""}),
        ];
        let view = compose(&[], Some(&report), &sign_in, &[], &empty_inventory(), NOW);
        assert_eq!(view.rows.len(), 2);
        let me = view
            .rows
            .iter()
            .find(|r| r.id == "claude:mac:me")
            .expect("the report row");
        assert_eq!(me.kind, "renewed");
        assert_eq!(me.ends_text, "in 29 days");
        assert_eq!(me.last_renewal, "1 day ago");
        let spare = view
            .rows
            .iter()
            .find(|r| r.id == "claude:odroid:spare")
            .expect("the scan row");
        assert_eq!(spare.computer, "Odroid");
        assert_eq!(spare.ends_text, "in 12 days");
        assert!(view.notes.is_empty(), "{:?}", view.notes);
    }

    #[test]
    fn an_incomplete_scan_is_said_once_per_computer_and_lists_no_row() {
        let incomplete = json!({"name": "saved-profiles", "provider": "claude", "configDir": "discovery",
            "platform": "mac", "machine": "mac", "state": "unavailable", "fixCommand": "",
            "error": "profile discovery was incomplete; this machine's list may be missing homes"});
        let view = compose(
            &[],
            None,
            &[incomplete.clone(), incomplete],
            &[],
            &empty_inventory(),
            NOW,
        );
        assert!(view.rows.is_empty());
        assert_eq!(view.notes.len(), 2);
        assert_eq!(
            view.notes[1],
            "The sign-in scan on Mac was incomplete: some of its Claude profiles may be missing."
        );
    }

    fn delivered(
        kind: &str,
        provider: &str,
        expires: Option<String>,
        health: &str,
    ) -> DeliveredLogin {
        DeliveredLogin {
            login_id: "0a1b2c3d".into(),
            kind: kind.into(),
            provider: provider.into(),
            account: format!("{provider}:me"),
            account_label: "me@example.com".into(),
            fingerprint: "sha256:b5d781900a1859d1".into(),
            expires_at: expires,
            ends_text: String::new(),
            health: health.into(),
            holders: vec![
                aac_api::login_delivery::LoginHolder {
                    computer: "mac".into(),
                    delivered_at: iso(NOW - 3 * DAY_MS),
                    fingerprint: "sha256:b5d781900a1859d1".into(),
                    state: "ok".into(),
                    profiles: Vec::new(),
                    tools: Vec::new(),
                },
                aac_api::login_delivery::LoginHolder {
                    computer: "nas1".into(),
                    delivered_at: iso(NOW - DAY_MS),
                    fingerprint: String::new(),
                    state: "unreadable".into(),
                    profiles: Vec::new(),
                    tools: Vec::new(),
                },
            ],
        }
    }

    #[test]
    fn each_delivered_static_login_is_listed_on_every_computer_that_holds_it() {
        let token = delivered(
            "claude-token",
            "claude",
            Some(iso(NOW + 365 * DAY_MS)),
            "ok",
        );
        let view = compose(
            &[],
            Some(
                &json!({"runner": "ubuntu", "generatedAt": iso(NOW), "stale": false,
            "needsYou": [], "signIns": []}),
            ),
            &[],
            &[token],
            &empty_inventory(),
            NOW,
        );
        assert_eq!(view.rows.len(), 2);
        let nas1 = &view.rows[0];
        assert_eq!(nas1.id, "static:0a1b2c3d:nas1");
        assert_eq!(nas1.health, "unknown");
        assert_eq!(nas1.health_text, "Not readable");
        assert_eq!(nas1.ends_at, None);
        assert_eq!(nas1.ends_text, "Not known");
        assert_eq!(nas1.last_renewal, "");
        let mac = &view.rows[1];
        assert_eq!(mac.id, "static:0a1b2c3d:mac");
        assert_eq!(mac.account, "me@example.com");
        assert_eq!(mac.computer, "Mac");
        assert_eq!(mac.tool, "Claude Code token");
        assert_eq!(mac.location, "AAC logins folder");
        assert_eq!(mac.kind, "static");
        assert_eq!(mac.kind_label, "Static token");
        assert_eq!(mac.ends_text, "in 365 days");
        assert_eq!(mac.renewer, "You, by hand");
        assert_eq!(mac.health, "ok");
        assert_eq!(mac.health_text, "Delivered");
        assert_eq!(mac.last_renewal, "delivered 3 days ago");
        let out = serde_json::to_string(&view).expect("test value");
        assert!(!out.contains("b5d781900a1859d1"), "{out}");
    }

    #[test]
    fn fix_m1_only_a_matching_copy_carries_the_end_and_a_different_copy_is_not_called_older() {
        let mut key = delivered("api-key", "zai", Some(iso(NOW + 30 * DAY_MS)), "ok");
        for (holder, state) in key.holders.iter_mut().zip(["differs", "unchecked"]) {
            holder.state = state.into();
            holder.fingerprint = "sha256:5566778899aabbcc".into();
        }
        for state in ["other-account", "wrong-computer"] {
            key.holders.push(aac_api::login_delivery::LoginHolder {
                computer: format!("{state}-host"),
                delivered_at: iso(NOW - DAY_MS),
                state: state.into(),
                ..Default::default()
            });
        }
        let view = compose(
            &[],
            None,
            &[],
            std::slice::from_ref(&key),
            &empty_inventory(),
            NOW,
        );
        let statics: Vec<&LoginRow> = view.rows.iter().filter(|r| r.kind == "static").collect();
        assert_eq!(statics.len(), 4);
        for row in &statics {
            assert_eq!(row.ends_at, None, "{}", row.id);
            assert_eq!(row.ends_text, "Not known", "{}", row.id);
            assert_eq!(row.last_renewal, "", "{}", row.id);
        }
        let mac = statics
            .iter()
            .find(|r| r.id == "static:0a1b2c3d:mac")
            .expect("test value");
        assert_eq!(mac.health_text, "Different copy here");
        assert!(
            !serde_json::to_string(&view)
                .expect("test value")
                .contains("Older copy")
        );
        key.fingerprint = String::new();
        let view = compose(&[], None, &[], &[key], &empty_inventory(), NOW);
        let mac = view
            .rows
            .iter()
            .find(|r| r.id == "static:0a1b2c3d:mac")
            .expect("test value");
        assert_eq!(mac.health_text, "Computers disagree");
    }

    #[test]
    fn holder_end_a_copy_with_another_end_date_shows_no_date() {
        let mut token = delivered(
            "claude-token",
            "claude",
            Some(iso(NOW + 700 * DAY_MS)),
            "ok",
        );
        token.holders[1].state = "other-end".into();
        token.holders[1].fingerprint = token.fingerprint.clone();
        let view = compose(&[], None, &[], &[token], &empty_inventory(), NOW);
        let nas1 = view
            .rows
            .iter()
            .find(|r| r.id == "static:0a1b2c3d:nas1")
            .expect("test value");
        assert_eq!(nas1.health_text, "Other end date here");
        assert_eq!(nas1.ends_at, None);
        assert_eq!(nas1.ends_text, "Not known");
        assert_eq!(nas1.last_renewal, "");
    }

    #[test]
    fn fix_m2_a_computer_the_scan_could_not_read_gets_a_note_and_no_row() {
        let sign_in = [
            json!({"name": "nas1", "provider": "claude", "platform": "nas1", "machine": "nas1",
                   "state": "unavailable", "fixCommand": "", "error": "collection unavailable"}),
            json!({"name": "ubuntu", "provider": "claude", "platform": "ubuntu", "machine": "ubuntu",
                   "state": "unavailable", "fixCommand": "", "error": "no collection route from this host"}),
            json!({"name": "nas1", "provider": "claude", "platform": "nas1", "machine": "nas1",
                   "state": "unavailable", "fixCommand": "", "error": "collection unavailable"}),
        ];
        let view = compose(&[], None, &sign_in, &[], &empty_inventory(), NOW);
        assert!(view.rows.is_empty(), "{:?}", view.rows);
        let unread: Vec<&String> = view
            .notes
            .iter()
            .filter(|n| n.starts_with("The sign-in scan on"))
            .collect();
        assert_eq!(
            unread,
            [
                "The sign-in scan on Nas1 was incomplete: some of its Claude profiles may be missing.",
                "The sign-in scan on Ubuntu was incomplete: some of its Claude profiles may be missing."
            ]
        );
    }

    #[test]
    fn a_delivered_api_key_ending_soon_reads_as_ending_and_a_rotating_kind_lists_nothing() {
        let key = delivered("api-key", "zai", Some(iso(NOW + 10 * DAY_MS)), "expiring");
        let rotating = delivered("claude-signin", "claude", None, "ok");
        let view = compose(
            &[],
            Some(
                &json!({"runner": "ubuntu", "generatedAt": iso(NOW), "stale": false,
            "needsYou": [], "signIns": []}),
            ),
            &[],
            &[key, rotating],
            &empty_inventory(),
            NOW,
        );
        let mac = view
            .rows
            .iter()
            .find(|row| row.id == "static:0a1b2c3d:mac")
            .expect("the Mac row");
        assert_eq!(mac.kind_label, "API key");
        assert_eq!(mac.tool, "Z.ai Coding Plan API key");
        assert_eq!(mac.health, "expiring");
        assert_eq!(mac.ends_text, "in 10 days");
        assert_eq!(view.rows.len(), 2);
        assert_eq!(view.counts.expiring, 1);
    }

    #[test]
    fn f2_unsafe_settings_profile_is_reported_as_needing_attention() {
        let sign_in = [json!({
            "name": "work",
            "provider": "claude",
            "platform": "mac",
            "machine": "mac",
            "state": "unavailable",
            "fixCommand": "",
            "error": "credentials file missing or unreadable",
            "settingsWarning": "settings file is not private"
        })];
        let view = compose(&[], None, &sign_in, &[], &empty_inventory(), NOW);
        assert_eq!(view.rows.len(), 1);
        assert_eq!(view.rows[0].health, "needs_you");
        assert_eq!(view.rows[0].health_text, "Settings file not private");
        assert_eq!(view.rows[0].location, "Claude settings");
        assert_eq!(view.counts.needs_you, 1);

        let report_end = iso(NOW + 20 * DAY_MS);
        let report = json!({
            "runner": "ubuntu",
            "generatedAt": iso(NOW),
            "stale": false,
            "needsYou": [],
            "signIns": [{
                "host": "mac",
                "profile": "work",
                "email": "a@example.com",
                "state": "ok",
                "signInEndsAt": report_end,
                "autoRenew": true
            }]
        });
        let with_report = compose(&[], Some(&report), &sign_in, &[], &empty_inventory(), NOW);
        assert_eq!(with_report.rows.len(), 1);
        assert_eq!(with_report.rows[0].health, "needs_you");
        assert_eq!(with_report.rows[0].health_text, "Settings file not private");
        assert_eq!(with_report.rows[0].location, "Claude settings");
        assert_eq!(
            with_report.rows[0].ends_at.as_deref(),
            Some(report_end.as_str())
        );
        assert_eq!(with_report.counts.needs_you, 1);
    }

    fn codex_inventory_with(
        email: &str,
        hosts: &[&str],
    ) -> BTreeMap<(String, &'static str), ToolInventory> {
        let mut inventory = empty_inventory();
        for host in hosts {
            inventory
                .get_mut(&((*host).into(), "codex"))
                .and_then(|snapshot| snapshot.last_read.as_mut())
                .expect("fixture inventory")
                .rows
                .push(ToolLogin {
                    account: Some(email.to_lowercase()),
                    location: Location::CodexHome,
                    ends_at: None,
                    changed_at: None,
                    renewable: false,
                });
        }
        inventory
    }

    #[test]
    fn one_computers_dashboard_status_stays_on_that_computers_inventory_row() {
        let email = ["Fixture", "example.invalid"].join("@");
        let inventory = codex_inventory_with(&email, &["ubuntu", "mac"]);
        let accounts = [
            json!({"provider": "codex", "email": email, "host": "ubuntu",
            "source": "Codex local quota on Ubuntu", "status": "needs_sign_in"}),
            json!({"provider": "codex", "email": email, "host": "mac",
            "source": "Codex local quota on Mac", "status": "ok"}),
        ];
        let view = compose(&accounts, None, &[], &[], &inventory, NOW);
        let health_on = |host: &str| {
            let label = computer_label(host);
            view.rows
                .iter()
                .find(|row| row.computer == label)
                .map(|row| row.health_text.clone())
                .expect("a row on that computer")
        };
        assert_eq!(view.rows.len(), 2, "{:?}", view.rows);
        assert_eq!(health_on("ubuntu"), "Sign in again");
        assert_eq!(health_on("mac"), "Present");
        let hostless = [json!({"provider": "codex", "email": email,
            "source": "Codex local quota", "status": "needs_sign_in"})];
        let view = compose(&hostless, None, &[], &[], &inventory, NOW);
        assert_eq!(view.rows.len(), 3, "{:?}", view.rows);
        assert_eq!(
            view.rows.iter().filter(|row| row.read_at.is_some()).count(),
            2
        );
        assert!(
            view.rows
                .iter()
                .all(|row| row.health_text == "Sign in again")
        );
    }

    #[test]
    fn a_dashboard_row_stays_when_its_read_computer_lists_no_matching_login() {
        let email = ["Fixture", "example.invalid"].join("@");
        let other = ["Other", "example.invalid"].join("@");
        let accounts = [
            json!({"provider": "codex", "email": email, "host": "ubuntu",
            "source": "Codex local quota on Ubuntu", "status": "needs_sign_in"}),
        ];
        let view = compose(
            &accounts,
            None,
            &[],
            &[],
            &codex_inventory_with(&other, &["ubuntu"]),
            NOW,
        );
        assert!(
            view.rows
                .iter()
                .any(|row| row.account == email && row.health_text == "Sign in again"),
            "{:?}",
            view.rows
        );
        let matched = compose(
            &accounts,
            None,
            &[],
            &[],
            &codex_inventory_with(&email, &["ubuntu"]),
            NOW,
        );
        assert_eq!(matched.rows.len(), 1, "{:?}", matched.rows);
        assert!(matched.rows[0].read_at.is_some());
    }

    #[test]
    fn a_settings_warning_keeps_the_sign_in_label_it_would_hide() {
        let ended = iso(NOW - DAY_MS);
        let soon = iso(NOW + 5 * DAY_MS);
        for (state, logged_out, expected) in [
            ("logged_out", None, "Signed out, settings file not private"),
            (
                "ok",
                Some(ended.as_str()),
                "Ended, settings file not private",
            ),
            (
                "ok",
                Some(soon.as_str()),
                "Ends soon, settings file not private",
            ),
            ("ok", None, "Settings file not private"),
        ] {
            let sign_in = [json!({
                "name": "work",
                "provider": "claude",
                "platform": "mac",
                "machine": "mac",
                "state": state,
                "fixCommand": "",
                "loggedOutAt": logged_out,
                "settingsWarning": "settings file is not private"
            })];
            let view = compose(&[], None, &sign_in, &[], &empty_inventory(), NOW);
            assert_eq!(view.rows.len(), 1);
            assert_eq!(view.rows[0].health, "needs_you");
            assert_eq!(view.rows[0].health_text, expected);
        }
        let report = |state: &str, ends: &str| {
            json!({
                "runner": "ubuntu", "generatedAt": iso(NOW), "stale": false, "needsYou": [],
                "signIns": [{"host": "mac", "profile": "work", "email": "a@example.com",
                    "state": state, "signInEndsAt": ends, "autoRenew": false}]
            })
        };
        let sign_in = [
            json!({"name": "work", "provider": "claude", "platform": "mac",
            "machine": "mac", "state": "unavailable", "fixCommand": "",
            "error": "credentials file missing or unreadable",
            "settingsWarning": "settings file is not private"}),
        ];
        for (state, ends, expected) in [
            (
                "logged_out",
                soon.as_str(),
                "Signed out, settings file not private",
            ),
            ("ok", ended.as_str(), "Ended, settings file not private"),
            ("ok", soon.as_str(), "Ends soon, settings file not private"),
        ] {
            let view = compose(
                &[],
                Some(&report(state, ends)),
                &sign_in,
                &[],
                &empty_inventory(),
                NOW,
            );
            assert_eq!(view.rows.len(), 1);
            assert_eq!(view.rows[0].health, "needs_you");
            assert_eq!(view.rows[0].health_text, expected);
        }
    }

    #[test]
    fn a_login_only_in_the_older_backup_reads_as_a_leftover() {
        let login = DeliveredLogin {
            login_id: "01234567".into(),
            kind: "claude-token".into(),
            provider: "claude".into(),
            account: "claude:me".into(),
            fingerprint: "sha256:0000000000000000".into(),
            health: "ok".into(),
            ..DeliveredLogin::default()
        };
        let row = delivered_row(&login, "ubuntu", "backup-only", "2026-12-02T00:00:00Z", NOW)
            .expect("a row for the leftover copy");
        assert_eq!(row.health, "needs_you");
        assert_eq!(row.health_text, "Only an older backup here");
    }

    #[test]
    fn a_claude_desktop_key_that_cannot_be_read_names_the_computer_and_step() {
        let sign_in = [json!({
            "name": "Claude Desktop work",
            "provider": "claude",
            "email": "work@example.test",
            "platform": "windows",
            "machine": "windows",
            "state": "unavailable",
            "fixCommand": "",
            "error": aac_core::signin::CLAUDE_DESKTOP_UNREADABLE_STEP
        })];
        let view = compose(&[], None, &sign_in, &[], &empty_inventory(), NOW);
        let row = view
            .rows
            .iter()
            .find(|row| row.tool == "Claude Desktop")
            .expect("desktop row");
        assert_eq!(row.computer, "Windows");
        assert_eq!(row.account, "work@example.test");
        assert_eq!(row.location, "Claude desktop app");
        assert_eq!(row.health, "needs_you");
        assert_eq!(
            row.health_text,
            aac_core::signin::CLAUDE_DESKTOP_UNREADABLE_STEP
        );
        assert_eq!(view.counts.needs_you, 1);
    }

    fn health(provider: &str, source: &str, badge: Option<&str>) -> (String, String, String) {
        let mut account = serde_json::json!({
            "id": format!("{provider}:usage"), "provider": provider, "label": "Fixture",
            "platform": "ubuntu", "source": source, "status": "needs_sign_in"
        });
        if let Some(badge) = badge {
            account["badge"] = serde_json::json!(badge);
        }
        let row = account_row(&account).expect("a card row");
        (row.kind, row.health, row.health_text)
    }

    #[test]
    fn the_logins_card_calls_a_refused_key_a_key_and_a_signed_out_account_a_sign_in() {
        let refused_key = health("opencode-go", "OpenCode on Ubuntu", Some("New key needed"));
        assert_eq!(
            refused_key,
            (
                "static".to_owned(),
                "needs_you".to_owned(),
                "New key needed".to_owned()
            )
        );
        let refused_cursor = health("cursor", "Cursor API key", Some("New key needed"));
        assert_eq!(
            refused_cursor,
            (
                "static".to_owned(),
                "needs_you".to_owned(),
                "New key needed".to_owned()
            )
        );
        let signed_out = health("cursor", "Cursor desktop app on Ubuntu", None);
        assert_eq!(
            signed_out,
            (
                "tool".to_owned(),
                "needs_you".to_owned(),
                "Sign in again".to_owned()
            )
        );
    }

    #[test]
    fn the_logins_rows_the_page_check_draws_are_the_ones_the_card_makes() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../web-dashboard/tests/browser/checks/fixtures/key-badge-rows.json"
        );
        let text = std::fs::read_to_string(path).expect("the page check's rows");
        let fixture: serde_json::Value =
            serde_json::from_str(&text).expect("the page check's rows");
        let cases = fixture["logins"]
            .as_object()
            .expect("the page check's cases");
        assert!(!cases.is_empty());
        for (name, case) in cases {
            let row = account_row(&case["account"]).expect("a card row");
            let wanted = &case["row"];
            assert_eq!(
                row.health,
                wanted["health"].as_str().expect("health"),
                "{name}"
            );
            assert_eq!(
                row.health_text,
                wanted["healthText"].as_str().expect("the row's words"),
                "{name}"
            );
            assert_eq!(row.kind, wanted["kind"].as_str().expect("kind"), "{name}");
            assert_eq!(
                row.renewer,
                wanted["renewer"].as_str().expect("renewer"),
                "{name}"
            );
        }
    }
}
