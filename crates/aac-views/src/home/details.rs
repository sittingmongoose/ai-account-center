//! Details' word groups: view-model.mjs `readingGroup` and `openLine`, claude-signins.mjs's facts, group and note,
//! antigravity-data.mjs's plan and service facts and its plan note, and reset-rows.mjs's provider modes and rows.
//!
//! Words only, like `home/mod.rs`: the rows read the account (and, for Claude, the renewal DTO) and return the
//! sentences and label/value pairs the Details panel draws. The clock and the zone are the injected ones [`Ctx`]
//! carries, so every group is testable off the browser. The view composer that draws them is PORT row 32.

use super::windows::{Win, clears_text, status_word};
use super::{Acc, Ctx};
use crate::js::*;
use serde_json::{Map, Value};
use std::collections::BTreeSet;

use aac_api::details::{Fact, FactGroup, ResetRow, SignInGroup, SignInRow};

/// The services Google keeps separate limits for; a failed read names its own.
const SERVICE_NAMES: [(&str, &str); 2] = [
    ("cli", "T3 (Antigravity CLI)"),
    ("app", "The Antigravity app"),
];

/// antigravity-data.mjs `antigravityServiceFacts`: a quota service that failed this read.
pub fn antigravity_service_facts(account: Acc) -> Vec<Fact> {
    if !is_str(account.get("provider"), "antigravity") {
        return Vec::new();
    }
    let Some(Value::Array(windows)) = account.get("windows") else {
        return Vec::new();
    };
    let mut facts = Vec::new();
    for (service, name) in SERVICE_NAMES {
        let failed = windows.iter().any(|w| {
            is_str(get(Some(w), "status"), "unavailable")
                && super::windows::antigravity_service(get(Some(w), "key").and_then(Value::as_str))
                    == service
        });
        if failed {
            facts.push(Fact {
                label: "Notice".into(),
                value: format!(
                    "{name} quota could not be read this time; its pools show Unavailable. The other readings are live."
                ),
                mono: false,
            });
        }
    }
    facts
}

/// `^Claude (?:Sonnet|Opus) (\d+\.\d+)$`: the captured version.
fn claude_version(model: &str) -> Option<&str> {
    let rest = model.strip_prefix("Claude ")?;
    let rest = rest
        .strip_prefix("Sonnet ")
        .or_else(|| rest.strip_prefix("Opus "))?;
    let (major, minor) = rest.split_once('.')?;
    (!major.is_empty()
        && !minor.is_empty()
        && major.bytes().all(|b| b.is_ascii_digit())
        && minor.bytes().all(|b| b.is_ascii_digit()))
    .then_some(rest)
}

/// `/^Orchestrator \(.+\)$/`.
fn orchestrator(model: &str) -> bool {
    model
        .strip_prefix("Orchestrator (")
        .and_then(|rest| rest.strip_suffix(')'))
        .is_some_and(|inner| !inner.is_empty() && !inner.chars().any(is_line_terminator))
}

/// antigravity-data.mjs `antigravityPlanFacts`: the plan's models, grouped.
pub fn antigravity_plan_facts(account: Acc) -> Vec<Fact> {
    let plan = if is_str(account.get("provider"), "antigravity") {
        obj(account.get("antigravityPlan"))
    } else {
        None
    };
    let Some(plan) = plan else {
        return Vec::new();
    };
    let Some(Value::Array(list)) = plan.get("models") else {
        return Vec::new();
    };
    let models: Vec<&str> = list
        .iter()
        .filter_map(|m| match m {
            Value::String(s) => Some(s.as_str()),
            _ => None,
        })
        .collect();
    let versions: Vec<&str> = models
        .iter()
        .filter_map(|m| claude_version(m))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut groups: Vec<String> = Vec::new();
    if models.iter().any(|m| m.starts_with("Gemini ")) {
        groups.push("Gemini".into());
    }
    if models.iter().any(|m| orchestrator(m)) {
        groups.push("Orchestrator".into());
    }
    if !versions.is_empty() {
        groups.push(format!("Claude {}", versions.join("/")));
    }
    if models.contains(&"GPT-OSS-120B") {
        groups.push("GPT-OSS".into());
    }
    for model in &models {
        if !model.starts_with("Gemini ")
            && !orchestrator(model)
            && claude_version(model).is_none()
            && *model != "GPT-OSS-120B"
        {
            groups.push((*model).into());
        }
    }
    let value = if groups.len() == 1 && groups[0] == "Gemini" {
        "Gemini only".to_string()
    } else if groups.is_empty() {
        "None".to_string()
    } else {
        groups.join("; ")
    };
    vec![Fact {
        label: "Models".into(),
        value,
        mono: false,
    }]
}

/// antigravity-data.mjs `antigravityPlanNote`: the plan's paragraphs, wrapped to 40 columns with a leading blank
/// line each (the Slint note's height).
pub fn antigravity_plan_note(account: Acc) -> String {
    let plan = if is_str(account.get("provider"), "antigravity") {
        obj(account.get("antigravityPlan"))
    } else {
        None
    };
    let Some(plan) = plan else {
        return String::new();
    };
    let mut paragraphs: Vec<String> = Vec::new();
    if let Some(Value::String(summary)) = plan.get("summary") {
        paragraphs.push(summary.clone());
    }
    if let Some(Value::Array(models)) = plan.get("models") {
        let words: Vec<&str> = models
            .iter()
            .filter_map(|m| match m {
                Value::String(s) => Some(s.as_str()),
                _ => None,
            })
            .collect();
        paragraphs.push(format!(
            "Models: {}",
            if words.is_empty() {
                "None".to_string()
            } else {
                words.join(", ")
            }
        ));
    }
    if let Some(Value::String(class)) = plan.get("class")
        && ["pro", "ultra", "ultra-5x", "ultra-20x"].contains(&class.as_str())
    {
        paragraphs.push("Family members sharing this plan may share one quota pool.".into());
    }
    let mut lines: Vec<String> = Vec::new();
    for paragraph in paragraphs {
        let mut wrapped = vec![String::new()];
        for word in paragraph.split(js_whitespace) {
            let last = wrapped.len() - 1;
            let current = &wrapped[last];
            if !current.is_empty() && utf16_len(current) + utf16_len(word) + 1 > 40 {
                wrapped.push(word.to_string());
            } else {
                let mut line = current.clone();
                if !line.is_empty() {
                    line.push(' ');
                }
                line.push_str(word);
                wrapped[last] = line;
            }
        }
        lines.extend(wrapped);
    }
    lines.join("\n")
}

/// `^reset_credit_(used|expired|available|saved)_grant_\d+$`, as the row's state word.
fn claude_grant(key: &str) -> Option<&'static str> {
    let rest = key.strip_prefix("reset_credit_")?;
    let (state, number) = rest.split_once("_grant_")?;
    let state = match state {
        "used" => "used",
        "expired" => "expired",
        "available" => "ready",
        "saved" => "saved",
        _ => return None,
    };
    (!number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())).then_some(state)
}

/// `/^banked[_-]?resets/i`.
fn codex_banked(key: &str) -> bool {
    let chars: Vec<char> = key.chars().collect();
    ci_at(&chars, 0, "banked")
        && (ci_at(&chars, 6, "resets")
            || ((chars.get(6) == Some(&'_') || chars.get(6) == Some(&'-'))
                && ci_at(&chars, 7, "resets")))
}

/// `^reset-packs-(5h|weekly)$`, as the pack's kind.
fn zai_pack(key: &str) -> Option<&str> {
    match key {
        "reset-packs-5h" => Some("5h"),
        "reset-packs-weekly" => Some("weekly"),
        _ => None,
    }
}

/// reset-rows.mjs `resetsMode`.
pub fn resets_mode(provider: &str) -> &'static str {
    match provider {
        "claude" | "codex" => "claim",
        "zai" => "zai",
        "qwen" => "qwen",
        _ => "",
    }
}

/// reset-rows.mjs `isResetWindow`.
pub fn is_reset_window(account: Acc, w: &Win) -> bool {
    let key = w.key().unwrap_or("");
    match text(account.get("provider")) {
        "claude" => key == "reset_credits_available" || claude_grant(key).is_some(),
        "codex" => codex_banked(key),
        "zai" => zai_pack(key).is_some(),
        _ => false,
    }
}

/// Admit whole, nonnegative counts that are exact across the numeric wire.
fn count(v: Option<&Value>) -> Option<u64> {
    let n = finite(v)?;
    (n >= 0.0 && n <= aac_num::ecma::MAX_SAFE_INTEGER as f64 && n.fract() == 0.0)
        .then_some(n as u64)
}

/// `typeof value === 'string' ? Date.parse(value) : NaN`, as a time when it is one.
fn millis(v: Option<&Value>) -> R<Option<i64>> {
    match v {
        Some(Value::String(s)) => parse_date(s),
        _ => Ok(None),
    }
}

/// reset-rows.mjs `ms(...)` as the row's `expiresAtMs`: a parsed time, else `None`.
fn expires(v: Option<&Value>) -> R<Option<f64>> {
    Ok(millis(v)?.map(|t| t as f64))
}

/// reset-rows.mjs `refillWords`: a grant's `clears`, as one capitalised phrase.
fn refill_words(w: &Win) -> R<String> {
    let words = clears_text(w)?;
    let words = words.strip_prefix("refills ").unwrap_or(&words);
    if words.is_empty() {
        return Ok(String::new());
    }
    let joined = words.split(" + ").collect::<Vec<_>>().join(", ");
    title_word(&joined)
}

/// reset-rows.mjs `resetRowsOf`: one row per reset the reading lists, `windows` being the account's visible ones.
pub fn reset_rows_of(account: Acc, windows: &[Win]) -> R<Vec<ResetRow>> {
    let provider = text(account.get("provider"));
    let id = text(account.get("id"));
    let account_sample = valid_date(account.get("sampledAt"))?;
    let mut rows = Vec::new();
    for w in windows {
        let key = w.key().unwrap_or("");
        let sampled_at_ms = valid_date(w.get("sampledAt"))?
            .or(account_sample)
            .map(|t| t as f64);
        if provider == "claude" {
            let Some(state) = claude_grant(key) else {
                continue;
            };
            let Some(left) = count(w.get("remaining")) else {
                continue;
            };
            let limit = match w.get("limit") {
                None | Some(Value::Null) => 0,
                value => {
                    let Some(limit) = count(value) else {
                        continue;
                    };
                    limit
                }
            };
            rows.push(ResetRow {
                key: format!("{id}|{key}"),
                refills: refill_words(w)?,
                state: state.into(),
                left,
                count: 1.max(left).max(limit),
                expires_at_ms: expires(w.get("expiresAt"))?,
                sampled_at_ms,
                sampled: String::new(),
            });
        } else if provider == "codex" && codex_banked(key) {
            let Some(left) = count(w.get("remaining")) else {
                continue;
            };
            if left == 0 {
                continue;
            }
            rows.push(ResetRow {
                key: format!("{id}|{key}"),
                refills: "Eligible Codex usage windows".into(),
                state: "ready".into(),
                left,
                count: left,
                expires_at_ms: expires(w.get("expiresAt"))?,
                sampled_at_ms,
                sampled: String::new(),
            });
        } else if provider == "zai" {
            let Some(kind) = zai_pack(key) else {
                continue;
            };
            let refills = if kind == "5h" {
                "5-hour quota"
            } else {
                "Weekly quota"
            };
            let left = count(w.get("remaining"));
            let used = count(w.get("used"));
            if let Some(left) = left.filter(|l| *l > 0) {
                rows.push(ResetRow {
                    key: format!("{id}|{key}"),
                    refills: refills.into(),
                    state: "ready".into(),
                    left,
                    count: left,
                    expires_at_ms: expires(w.get("expiresAt"))?,
                    sampled_at_ms,
                    sampled: String::new(),
                });
            }
            if let Some(used) = used.filter(|u| *u > 0) {
                rows.push(ResetRow {
                    key: format!("{id}|{key}|used"),
                    refills: refills.into(),
                    state: "used".into(),
                    left: 0,
                    count: used,
                    expires_at_ms: None,
                    sampled_at_ms,
                    sampled: String::new(),
                });
            }
        }
    }
    Ok(rows)
}

/// One sentence per reading status, when the reading carries no message of its own.
const READING_WORDS: [(&str, &str); 5] = [
    ("Live", "Read from the provider at the last refresh."),
    ("Cached", "This is the last successful reading."),
    (
        "Sign-in needed",
        "Sign in again so AAC can read this account.",
    ),
    ("Refresh failed", "The last refresh failed."),
    ("Unavailable", "AAC has no reading for this account."),
];

fn names_computer(source: &str, computer: &str) -> bool {
    let source = source.to_lowercase();
    let named = format!(" on {}", computer.to_lowercase());
    source.match_indices(&named).any(|(at, _)| {
        source[at + named.len()..]
            .chars()
            .next()
            .is_none_or(|next| !next.is_alphanumeric())
    })
}

pub(crate) fn sample_words(cx: &Ctx, sampled: i64) -> R<String> {
    Ok(format!(
        "{}, {}",
        cx.fmt.date_time(sampled)?,
        cx.relative_ms(sampled)
    ))
}

/// view-model.mjs `readingGroup`: when the reading was sampled, the status as the answer, then Read from and
/// Profile (Fetched only when it differs from Sampled by more than 90 s).
pub fn reading_group(cx: &Ctx, account: Acc, profile: &str) -> R<FactGroup> {
    let status = status_word(account)?;
    let sampled = valid_date(account.get("sampledAt"))?;
    let fetched = valid_date(account.get("fetchedAt"))?;
    let source = text(account.get("source"));
    let host = cx.host_label(account)?;
    let mut rows: Vec<Fact> = antigravity_plan_facts(account);
    rows.push(Fact {
        label: "Read from".into(),
        value: if source.is_empty() {
            format!("On {host}")
        } else if names_computer(source, &host) {
            source.into()
        } else {
            format!("{source}, on {host}")
        },
        mono: false,
    });
    if !profile.is_empty() {
        rows.push(Fact {
            label: "Profile".into(),
            value: profile.into(),
            mono: true,
        });
    }
    if let Some(fetched) = fetched
        && sampled.is_none_or(|sampled| (fetched - sampled).abs() > 90_000)
    {
        rows.push(Fact {
            label: "Fetched".into(),
            value: cx.fmt.date_time(fetched)?,
            mono: false,
        });
    }
    Ok(FactGroup {
        head: match sampled {
            None => "Never sampled".into(),
            Some(sampled) => sample_words(cx, sampled)?,
        },
        lead: format!("{status}."),
        rest: {
            let message = text(account.get("message"));
            if message.is_empty() {
                lookup(&READING_WORDS, status)?.unwrap_or("").into()
            } else {
                message.into()
            }
        },
        rows,
    })
}

/// The renewal DTO (`data.claudeSignIns`) when it carries a sign-in list.
fn renewal(data: &Value) -> Option<&Map<String, Value>> {
    let value = obj(data.get("claudeSignIns"))?;
    matches!(value.get("signIns"), Some(Value::Array(_))).then_some(value)
}

/// `String(email || '').trim().toLowerCase()`, proven for ASCII only.
fn address(email: Option<&str>) -> R<String> {
    let t = trim(email.unwrap_or(""));
    if !t.is_ascii() {
        return Err(Decline("case-map"));
    }
    Ok(t.to_ascii_lowercase())
}

/// The `needsYou` list filtered to one account (or every account when `email` is absent).
fn needs_for<'a>(data: &'a Value, email: Option<&str>) -> R<Vec<&'a Value>> {
    let Some(r) = renewal(data) else {
        return Ok(Vec::new());
    };
    let want = match email {
        Some(email) => Some(address(Some(email))?),
        None => None,
    };
    Ok(array(r.get("needsYou"))
        .iter()
        .filter(|need| {
            truthy(Some(*need))
                && match &want {
                    None => true,
                    Some(a) => is_str(get(Some(*need), "email"), a),
                }
        })
        .collect())
}

/// A notice for each distinct renewal step that needs a person.
pub fn sign_in_notices(data: &Value) -> impl Iterator<Item = (String, String, String)> + '_ {
    needs_for(data, None)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|need| {
            let email = need["email"].as_str()?;
            let reason = need["reason"].as_str()?;
            let since = need["since"].as_str().unwrap_or_default();
            let body = need["how"]
                .as_str()
                .filter(|how| !how.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    result_word(need.get("reason")).unwrap_or_else(|_| reason.replace('_', " "))
                });
            Some((
                format!("{email}|{reason}|{since}"),
                format!("Claude sign-in needs you · {email}"),
                body,
            ))
        })
}

/// This account's sign-ins on every computer, Mac first then the other computers in the registry's order.
pub fn sign_ins_for<'a>(cx: &Ctx, data: &'a Value, email: Option<&str>) -> R<Vec<&'a Value>> {
    let Some(r) = renewal(data) else {
        return Ok(Vec::new());
    };
    let addr = match email {
        Some(email) => address(Some(email))?,
        None => String::new(),
    };
    if addr.is_empty() {
        return Ok(Vec::new());
    }
    let mut rows: Vec<&Value> = array(r.get("signIns"))
        .iter()
        .filter(|row| is_str(get(Some(*row), "email"), &addr))
        .collect();
    let order: Vec<&str> = ["mac", "windows"]
        .into_iter()
        .chain(
            cx.computers
                .iter()
                .map(|(id, _)| id.as_str())
                .filter(|id| *id != "mac" && *id != "windows"),
        )
        .collect();
    let rank = |row: &Value| match get(Some(row), "host") {
        Some(Value::String(h)) => order.iter().position(|id| id == h).unwrap_or(9),
        _ => 9,
    };
    let mut failed = None;
    let mut keyed = Vec::new();
    for row in rows.drain(..) {
        keyed.push((rank(row), string_of(get(Some(row), "profile"))?, row));
    }
    keyed.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| match cx.fmt.compare(&a.1, &b.1) {
                Ok(o) => o,
                Err(d) => {
                    failed = Some(d);
                    std::cmp::Ordering::Equal
                }
            })
    });
    if let Some(d) = failed {
        return Err(d);
    }
    Ok(keyed.into_iter().map(|(_, _, row)| row).collect())
}

/// `HOST_LABELS[host] || host`.
fn host_word(cx: &Ctx, host: &str) -> R<String> {
    lookup(&[], host)?;
    Ok(cx
        .computers
        .iter()
        .find(|(id, _)| id == host)
        .map(|(_, label)| label.clone())
        .unwrap_or_else(|| host.to_string()))
}

/// A host field's word, `String(undefined)` when it is absent.
fn host_of(cx: &Ctx, value: Option<&Value>) -> R<String> {
    let host = string_of(value)?;
    host_word(cx, &host)
}

/// `row.host`'s word.
fn row_host(cx: &Ctx, row: &Value) -> R<String> {
    host_of(cx, get(Some(row), "host"))
}

const RESULT_WORDS: [(&str, &str); 9] = [
    ("renewed", "renewed"),
    ("waiting_for_you", "waiting for you"),
    ("end_not_moved", "did not save"),
    ("login_failed", "login failed"),
    ("no_login_link", "login did not start"),
    ("wrong_account", "wrong browser account"),
    ("wrong_account_saved", "saved another account"),
    ("claude_not_found", "Claude Code not found"),
    ("", ""),
];

/// `RESULT_WORDS[value] || value.replace(/_/g, ' ')` for a string, "" otherwise.
fn result_word(value: Option<&Value>) -> R<String> {
    let Some(Value::String(value)) = value else {
        return Ok(String::new());
    };
    Ok(match lookup(&RESULT_WORDS, value)? {
        Some(word) => word.into(),
        None => value.replace('_', " "),
    })
}

const NEED_WORDS: [(&str, &str); 5] = [
    ("captcha", "A CAPTCHA in its Chrome window"),
    (
        "mail_link_missing",
        "Sign in to claude.ai in its Chrome window",
    ),
    (
        "browser_signin_failed",
        "Sign in to claude.ai in its Chrome window",
    ),
    ("wrong_account", "Its Chrome profile is on another account"),
    ("renewal_failing", "Renewal keeps failing"),
];

/// `NEED_WORDS[reason] || resultWord(reason)`.
fn need_word(reason: Option<&Value>) -> R<String> {
    let Some(Value::String(r)) = reason else {
        return Ok(String::new());
    };
    Ok(match lookup(&NEED_WORDS, r)? {
        Some(word) => word.into(),
        None => result_word(reason)?,
    })
}

/// What is wrong with one sign-in, in two or three words; "" when nothing is.
fn row_problem(row: &Value, now: i64) -> R<String> {
    let state = get(Some(row), "state");
    if is_str(state, "logged_out") || is_str(state, "no_refresh_token") {
        return Ok("Logged out".into());
    }
    if is_str(state, "unreadable") {
        return Ok("Not readable".into());
    }
    if is_str(state, "not_signed_in") {
        return Ok("Not signed in".into());
    }
    let Some(end) = valid_date(get(Some(row), "signInEndsAt"))? else {
        return Ok("End not reported".into());
    };
    if end <= now {
        return Ok("Ended".into());
    }
    match get(Some(row), "lastResult") {
        Some(Value::String(result)) if result != "renewed" => Ok(format!(
            "Last try: {}",
            result_word(Some(&Value::String(result.clone())))?
        )),
        _ => Ok(String::new()),
    }
}

/// One row's state in a few words (`rowWords`).
fn row_words(cx: &Ctx, row: &Value, now: i64) -> R<String> {
    let state = get(Some(row), "state");
    if is_str(state, "logged_out") || is_str(state, "no_refresh_token") {
        return Ok("logged out".into());
    }
    if is_str(state, "unreadable") {
        return Ok("not readable".into());
    }
    if is_str(state, "not_signed_in") {
        return Ok("not signed in".into());
    }
    let Some(end) = valid_date(get(Some(row), "signInEndsAt"))? else {
        return Ok("end not reported".into());
    };
    let mut parts = vec![format!(
        "{} {}",
        if end <= now { "ended" } else { "ends" },
        cx.fmt.date_time(end)?
    )];
    let last = get(Some(row), "lastResult");
    if is_str(last, "renewed") {
        match valid_date(get(Some(row), "lastRenewAt"))? {
            Some(at) => parts.push(format!("renewed {}", cx.fmt.day(at)?)),
            // A renewed row with no readable time is said its own way, as the JS `else if` does.
            None => parts.push("last try: renewed".into()),
        }
    } else if truthy(last) {
        parts.push(format!("last try: {}", result_word(last)?));
    }
    if is_false(get(Some(row), "autoRenew")) {
        parts.push("not renewed automatically".into());
    } else if let Some(renew) = valid_date(get(Some(row), "renewFrom"))?
        && renew > now
    {
        parts.push(format!("renews from {}", cx.fmt.day(renew)?));
    } else if is_str(state, "ok") {
        parts.push("renewing now".into());
    }
    Ok(parts.join(" · "))
}

/// The browser session that approves this account's renewals, or "".
fn browser_session(cx: &Ctx, r: &Map<String, Value>, email: Option<&str>) -> R<String> {
    let Some(email) = email else {
        return Ok(String::new());
    };
    let addr = address(Some(email))?;
    let Some(session) = array(r.get("browserSessions"))
        .iter()
        .find(|b| is_str(get(Some(*b), "email"), &addr))
    else {
        return Ok(String::new());
    };
    if is_false(get(Some(session), "signedIn")) {
        return Ok("Signed out: the next renewal needs one CAPTCHA".into());
    }
    match valid_date(get(Some(session), "sessionEndsAt"))? {
        Some(end) => Ok(format!("Signed in until {}", cx.fmt.date_time(end)?)),
        None => Ok("Signed in".into()),
    }
}

/// claude-signins.mjs `claudeSignInFacts`: the runner, any person-only step, then one line per computer and profile.
pub fn claude_sign_in_facts(cx: &Ctx, data: &Value, email: Option<&str>) -> R<Vec<Fact>> {
    let Some(r) = renewal(data) else {
        return Ok(Vec::new());
    };
    let rows = sign_ins_for(cx, data, email)?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let mut facts = Vec::new();
    for need in needs_for(data, email)? {
        facts.push(Fact {
            label: "Needs you".into(),
            value: need_word(get(Some(need), "reason"))?,
            mono: false,
        });
    }
    let browser_error = match str_field(r.get("browserError"))? {
        Some(error) if !error.is_empty() => Some(error.to_string()),
        _ => None,
    };
    let runner = host_of(cx, r.get("runner"))?;
    facts.push(Fact {
        label: "Sign-in renewal".into(),
        value: match &browser_error {
            Some(error) => error.clone(),
            None if truthy(r.get("stale")) => format!(
                "Stopped: the runner on {runner} last reported {}",
                match valid_date(r.get("generatedAt"))? {
                    Some(at) => cx.fmt.date_time(at)?,
                    None => "long ago".into(),
                }
            ),
            None => format!("Automatic, by the runner on {runner}"),
        },
        mono: false,
    });
    let session = browser_session(cx, r, email)?;
    if !session.is_empty() {
        facts.push(Fact {
            label: "Browser session".into(),
            value: session,
            mono: false,
        });
    }
    for row in rows {
        let profile = match get(Some(row), "profile") {
            Some(Value::String(p)) if p != "default" => format!(" {p}"),
            _ => String::new(),
        };
        facts.push(Fact {
            label: format!("Sign-in · {}{profile}", row_host(cx, row)?),
            value: row_words(cx, row, cx.fmt.now)?,
            mono: false,
        });
    }
    Ok(facts)
}

/// claude-signins.mjs `claudeSignInGroup`: the count that is good, the answer as one sentence, one table row per
/// computer and profile (problems first, then the soonest end) and the browser session. `None` without a runner or
/// sign-ins.
pub fn claude_sign_in_group(cx: &Ctx, data: &Value, email: Option<&str>) -> R<Option<SignInGroup>> {
    let Some(r) = renewal(data) else {
        return Ok(None);
    };
    let sign_ins = sign_ins_for(cx, data, email)?;
    if sign_ins.is_empty() {
        return Ok(None);
    }
    let mut rows = Vec::new();
    for row in sign_ins {
        let end = valid_date(get(Some(row), "signInEndsAt"))?;
        let problem = row_problem(row, cx.fmt.now)?;
        let profile = match get(Some(row), "profile") {
            Some(Value::String(p)) if !p.is_empty() => p.clone(),
            _ => "default".to_string(),
        };
        let renews = if is_false(get(Some(row), "autoRenew")) {
            "Not automatic".to_string()
        } else if let Some(from) = valid_date(get(Some(row), "renewFrom"))?
            && from > cx.fmt.now
        {
            cx.fmt.day(from)?
        } else if is_str(get(Some(row), "state"), "ok") && problem.is_empty() {
            "Now".to_string()
        } else {
            String::new()
        };
        rows.push((
            SignInRow {
                computer: row_host(cx, row)?,
                profile,
                ends: match end {
                    Some(end) => cx.fmt.date_time(end)?,
                    None => "Not reported".into(),
                },
                renews,
                problem,
            },
            end,
        ));
    }
    rows.sort_by(|a, b| {
        a.0.problem
            .is_empty()
            .cmp(&b.0.problem.is_empty())
            .then_with(|| {
                let inf = i64::MAX;
                a.1.unwrap_or(inf).cmp(&b.1.unwrap_or(inf))
            })
    });
    let good = rows
        .iter()
        .filter(|(row, _)| row.problem.is_empty())
        .count();
    let needs: Vec<String> = needs_for(data, email)?
        .into_iter()
        .map(|need| need_word(get(Some(need), "reason")))
        .collect::<R<_>>()?;
    let browser_error = match str_field(r.get("browserError"))? {
        Some(error) if !error.is_empty() => Some(error.to_string()),
        _ => None,
    };
    let runner = host_of(cx, r.get("runner"))?;
    let first = rows
        .iter()
        .find(|(row, end)| row.problem.is_empty() && end.is_some())
        .map(|(row, end)| (row, *end));
    let (lead, rest) = if let Some(error) = &browser_error {
        ("Renewal browser unavailable.".to_string(), error.clone())
    } else if !needs.is_empty() {
        ("Needs you.".to_string(), format!("{}.", needs.join(". ")))
    } else if truthy(r.get("stale")) {
        (
            "Renewal stopped.".to_string(),
            format!(
                "The runner on the {runner} last reported {}.",
                match valid_date(r.get("generatedAt"))? {
                    Some(at) => cx.fmt.date_time(at)?,
                    None => "long ago".into(),
                }
            ),
        )
    } else if good < rows.len() {
        (
            format!(
                "{} of {} {} a look.",
                rows.len() - good,
                rows.len(),
                if rows.len() - good == 1 {
                    "needs"
                } else {
                    "need"
                }
            ),
            format!("The runner on the {runner} renews the others automatically."),
        )
    } else {
        let first_end = match first {
            Some((row, Some(end))) => format!(
                " The first ends {}{}.",
                cx.fmt.day(end)?,
                if !row.renews.is_empty() && row.renews != "Now" && row.renews != "Not automatic" {
                    format!(" and renews from {}", row.renews)
                } else {
                    String::new()
                }
            ),
            _ => String::new(),
        };
        (
            "Renewed automatically".to_string(),
            format!("by the runner on the {runner}.{first_end}"),
        )
    };
    Ok(Some(SignInGroup {
        head: format!("{good} of {} good", rows.len()),
        lead,
        rest,
        rows: rows.into_iter().map(|(row, _)| row).collect(),
        browser_session: browser_session(cx, r, email)?,
    }))
}

/// claude-signins.mjs `claudeSignInNote`: what exactly to do, in the runner's own words ("" when nothing is needed).
pub fn claude_sign_in_note(data: &Value, email: Option<&str>) -> R<String> {
    let mut words = Vec::new();
    for need in needs_for(data, email)? {
        let how = get(Some(need), "how");
        if truthy(how) {
            words.push(string_of(how)?);
        }
    }
    Ok(words.join(" "))
}

#[cfg(test)]
mod tests {
    use super::super::windows::{self, Win};
    use super::*;
    use crate::js::{Ranks, STYLES, Zone};
    use serde_json::json;
    use std::sync::Arc;

    /// 2026-11-11T14:47:00Z, the instant the JS suites pin (reset-rows.test.mjs).
    const NOW: i64 = 1_794_408_420_000;

    /// The page's path to the words: a UTC zone over the whole time domain and the clock injected, so every
    /// group is testable off the browser.
    fn ctx() -> Ctx {
        let zone = Zone::proven(0, aac_num::ecma::MAX_TIME, &[[0, 0]])
            .expect("a UTC zone over the whole time domain");
        Ctx {
            fmt: Fmt::fed(Arc::new(Ranks::new()), STYLES[0], zone, NOW),
            computers: vec![
                ("mac".into(), "Mac".into()),
                ("windows".into(), "Windows".into()),
                ("nas1".into(), "Nas1".into()),
            ],
            updated_at: None,
            memo: None,
            partial_quota_numbers: false,
        }
    }

    fn acc(account: &Value) -> Acc<'_> {
        account.as_object().expect("an account")
    }

    fn wins(account: &Value) -> Vec<Win<'_>> {
        array(account.get("windows"))
            .iter()
            .filter_map(|w| obj(Some(w)).map(windows::stand_in))
            .collect()
    }

    fn facts(account: Acc<'_>) -> Vec<(String, String)> {
        antigravity_plan_facts(account)
            .into_iter()
            .map(|f| (f.label, f.value))
            .collect()
    }

    #[test]
    fn plan_models_group_under_short_names() {
        let ultra = json!({
            "provider": "antigravity",
            "antigravityPlan": {
                "class": "ultra",
                "summary": "Refreshes every 5 hours up to a weekly limit.",
                "models": [
                    "Gemini 4 Neon", "Gemini 4 Carbon", "Gemini 4 Argon", "Gemini 4 Hydrogen",
                    "Orchestrator (Neon)", "Orchestrator (Carbon)", "Orchestrator (Argon)",
                    "Gemini 3.8 Flash", "Claude Sonnet 5.5", "Claude Opus 5.5", "GPT-OSS-120B"
                ],
                "thirdPartyModels": true,
                "creditsOverage": true
            }
        });
        assert_eq!(
            facts(acc(&ultra)),
            vec![(
                "Models".to_string(),
                "Gemini; Orchestrator; Claude 5.5; GPT-OSS".to_string()
            )]
        );
        let gemini =
            json!({"provider": "antigravity", "antigravityPlan": {"models": ["Gemini 3.8 Flash"]}});
        assert_eq!(
            facts(acc(&gemini)),
            vec![("Models".to_string(), "Gemini only".to_string())]
        );
        let empty = json!({"provider": "antigravity", "antigravityPlan": {"models": []}});
        assert_eq!(
            facts(acc(&empty)),
            vec![("Models".to_string(), "None".to_string())]
        );
        // No plan, another provider, or a plan without a model list: no row.
        assert!(facts(acc(&json!({"provider": "antigravity"}))).is_empty());
        assert!(
            facts(acc(
                &json!({"provider": "claude", "antigravityPlan": {"models": ["Gemini 4 Neon"]}})
            ))
            .is_empty()
        );
        assert!(
            facts(acc(
                &json!({"provider": "antigravity", "antigravityPlan": {"models": "Gemini 4 Neon"}})
            ))
            .is_empty()
        );
        // Two Claude versions sort and join with "/".
        let two = json!({"provider": "antigravity", "antigravityPlan": {"models": ["Claude Opus 5.5", "Claude Sonnet 5.4"]}});
        assert_eq!(
            facts(acc(&two)),
            vec![("Models".to_string(), "Claude 5.4/5.5".to_string())]
        );
        // A model the groups do not name keeps its own words, in order.
        let extra = json!({"provider": "antigravity", "antigravityPlan": {"models": ["Gemini 4 Neon", "Llama 7"]}});
        assert_eq!(
            facts(acc(&extra)),
            vec![("Models".to_string(), "Gemini; Llama 7".to_string())]
        );
    }

    #[test]
    fn the_plan_note_names_every_paragraph_and_wraps_at_40() {
        let ultra = json!({
            "provider": "antigravity",
            "antigravityPlan": {
                "class": "ultra",
                "summary": "Refreshes every 5 hours up to a weekly limit.",
                "models": ["Gemini 4 Neon", "Orchestrator (Carbon)", "Claude Sonnet 5.5"]
            }
        });
        let note = antigravity_plan_note(acc(&ultra));
        let flat = note.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(flat.contains("Refreshes every 5 hours up to a weekly limit."));
        assert!(flat.contains("Models: Gemini 4 Neon, Orchestrator (Carbon), Claude Sonnet 5.5"));
        assert!(flat.contains("Family members sharing this plan may share one quota pool."));
        for line in note.split('\n') {
            assert!(line.encode_utf16().count() <= 40, "{line:?}");
        }
        // The paragraphs are lines of one note: no blank lines unless a paragraph is empty.
        assert!(note.starts_with("Refreshes every 5 hours"));
        assert!(!note.contains("\n\n"));
        // The four sharing classes get the family line; another class does not; no plan keeps the note empty.
        let pro = json!({"provider": "antigravity", "antigravityPlan": {"class": "pro", "models": ["Gemini 4 Neon"]}});
        assert!(antigravity_plan_note(acc(&pro)).contains("Family members"));
        let free = json!({"provider": "antigravity", "antigravityPlan": {"class": "free", "models": ["Gemini 4 Neon"]}});
        assert!(!antigravity_plan_note(acc(&free)).contains("Family members"));
        assert_eq!(
            antigravity_plan_note(acc(&json!({"provider": "antigravity"}))),
            ""
        );
        // A line reaching 40 keeps its last word; the next word moves to its own line.
        let exact = json!({"provider": "antigravity", "antigravityPlan": {"summary": "1234567890123456789012345678901234 56789"}});
        let note = antigravity_plan_note(acc(&exact));
        let lines: Vec<&str> = note.split('\n').collect();
        assert_eq!(lines, vec!["1234567890123456789012345678901234 56789"]);
        let over = json!({"provider": "antigravity", "antigravityPlan": {"summary": "12345678901234567890123456789012345 56789"}});
        let note = antigravity_plan_note(acc(&over));
        let lines: Vec<&str> = note.split('\n').collect();
        assert_eq!(lines, vec!["12345678901234567890123456789012345", "56789"]);
    }

    #[test]
    fn a_failed_service_names_itself_and_a_healthy_one_says_nothing() {
        let failed = json!({
            "provider": "antigravity",
            "windows": [
                {"key": "cli-gemini-5h", "status": "unavailable"},
                {"key": "cli-3p-weekly", "status": "unavailable"},
                {"key": "gemini-weekly", "status": "ok"}
            ]
        });
        let notice = antigravity_service_facts(acc(&failed));
        assert_eq!(notice.len(), 1);
        assert_eq!(notice[0].label, "Notice");
        assert_eq!(
            notice[0].value,
            "T3 (Antigravity CLI) quota could not be read this time; its pools show Unavailable. The other readings are live."
        );
        // Both services failing is two notices; the app's keyword is its own.
        let both = json!({
            "provider": "antigravity",
            "windows": [{"key": "cli-x", "status": "unavailable"}, {"key": "gemini-x", "status": "unavailable"}]
        });
        let words: Vec<String> = antigravity_service_facts(acc(&both))
            .into_iter()
            .map(|f| f.value)
            .collect();
        assert_eq!(words.len(), 2);
        assert!(words[1].starts_with("The Antigravity app quota could not be read this time;"));
        assert!(
            antigravity_service_facts(acc(
                &json!({"provider": "antigravity", "windows": [{"key": "cli-x", "status": "ok"}]})
            ))
            .is_empty()
        );
        assert!(antigravity_service_facts(acc(&json!({"provider": "claude", "windows": [{"key": "cli-x", "status": "unavailable"}]}))).is_empty());
    }

    #[test]
    fn resets_work_differently_per_provider() {
        assert_eq!(resets_mode("claude"), "claim");
        assert_eq!(resets_mode("codex"), "claim");
        assert_eq!(resets_mode("zai"), "zai");
        assert_eq!(resets_mode("qwen"), "qwen");
        assert_eq!(resets_mode("cursor"), "");
    }

    #[test]
    fn a_retained_grant_keeps_its_own_sample_time() {
        let account = json!({"id": "claude:one", "provider": "claude", "sampledAt": "2026-12-02T18:52:58.269Z", "windows": [
            {"key": "reset_credit_available_grant_1", "kind": "balance", "remaining": 1, "limit": 1, "status": "cached", "sampledAt": "2026-12-02T16:53:58.269Z"},
            {"key": "reset_credit_available_grant_2", "kind": "balance", "remaining": 1, "limit": 1}
        ]});
        let rows = reset_rows_of(acc(&account), &wins(&account)).expect("rows");
        let at = |text: &str| parse_date(text).expect("date").expect("time") as f64;
        assert_eq!(
            rows.iter().map(|r| r.sampled_at_ms).collect::<Vec<_>>(),
            vec![
                Some(at("2026-12-02T16:53:58.269Z")),
                Some(at("2026-12-02T18:52:58.269Z"))
            ]
        );
        let unsampled = json!({"id": "claude:one", "provider": "claude", "windows": [
            {"key": "reset_credit_available_grant_1", "kind": "balance", "remaining": 1, "limit": 1}
        ]});
        let rows = reset_rows_of(acc(&unsampled), &wins(&unsampled)).expect("rows");
        assert_eq!(rows[0].sampled_at_ms, None);
        assert!(rows[0].sampled.is_empty());
    }

    #[test]
    fn each_claude_grant_is_its_own_row_and_the_total_is_not() {
        let text = format!(
            r#"{{"id":"claude:party","provider":"claude","windows":[
              {{"key":"reset_credits_available","kind":"balance","remaining":2,"unit":"resets"}},
              {{"key":"reset_credit_available_grant_1","kind":"balance","remaining":1,"limit":1,"unit":"resets","expiresAt":"{e29}","clears":["seven_day","seven_day_overage_included"]}},
              {{"key":"reset_credit_used_grant_3","kind":"balance","remaining":0,"limit":1,"unit":"resets","expiresAt":"{e118}","clears":["seven_day_overage_included"]}},
              {{"key":"reset_credit_saved_grant_4","kind":"balance","remaining":1,"limit":1,"unit":"resets"}},
              {{"key":"reset_credit_available_grant_5","kind":"balance","remaining":null,"unit":"resets"}},
              {{"key":"extra_usage","kind":"extra_usage","enabled":false}}
            ]}}"#,
            e29 = "2026-12-10T14:47:00Z",
            e118 = "2027-03-09T14:47:00Z",
        );
        let account: Value = serde_json::from_str(&text).expect("account");
        let wins = wins(&account);
        let rows = reset_rows_of(acc(&account), &wins).expect("rows");
        let seen: Vec<(&str, &str, u64)> = rows
            .iter()
            .map(|r| (r.state.as_str(), r.refills.as_str(), r.left))
            .collect();
        assert_eq!(
            seen,
            vec![
                ("ready", "Weekly, Fable included usage", 1),
                ("used", "Fable included usage", 0),
                ("saved", "", 1),
            ],
            "a grant with no count is left out, never shown as zero"
        );
        assert_eq!(rows[0].key, "claude:party|reset_credit_available_grant_1");
        assert_eq!(rows[0].expires_at_ms, Some(1_796_914_020_000.0));
        assert_eq!(rows[2].expires_at_ms, None);
        assert_eq!(rows[0].count, 1);
        assert!(is_reset_window(acc(&account), &wins[0]));
        assert!(!is_reset_window(acc(&account), &wins[5]));
    }

    #[test]
    fn reset_counts_preserve_large_integers_and_decline_inexact_rows() {
        let claude = json!({
            "id":"claude:fixture","provider":"claude","windows":[
                {"key":"reset_credit_available_grant_1","remaining":4_500_000_000_u64,"limit":5_000_000_000_u64},
                {"key":"reset_credit_used_grant_2","remaining":0,"limit":9_007_199_254_740_992_u64},
                {"key":"reset_credit_saved_grant_3","remaining":1.5}
            ]
        });
        let rows = reset_rows_of(acc(&claude), &wins(&claude)).expect("Claude rows");
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].left, rows[0].count),
            (4_500_000_000, 5_000_000_000)
        );

        let zai = json!({
            "id":"zai:fixture","provider":"zai","windows":[
                {"key":"reset-packs-5h","remaining":4_500_000_000_u64,"used":5_000_000_000_u64},
                {"key":"reset-packs-weekly","remaining":9_007_199_254_740_992_u64,"used":2}
            ]
        });
        let rows = reset_rows_of(acc(&zai), &wins(&zai)).expect("Z.ai rows");
        assert_eq!(
            rows.iter()
                .map(|row| (row.left, row.count))
                .collect::<Vec<_>>(),
            [(4_500_000_000, 4_500_000_000), (0, 5_000_000_000), (0, 2)]
        );
    }

    #[test]
    fn codex_banked_groups_and_zai_cards_become_rows() {
        let codex: Value = serde_json::from_str(
            r#"{"id":"codex:a","provider":"codex","windows":[
              {"key":"banked_resets","kind":"balance","remaining":2,"unit":"resets","expiresAt":"2026-11-16T14:47:00Z"},
              {"key":"banked_resets_2","kind":"balance","remaining":0,"unit":"resets"}
            ]}"#,
        )
        .expect("codex");
        let rows = reset_rows_of(acc(&codex), &wins(&codex)).expect("rows");
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].state.as_str(), rows[0].left, rows[0].count),
            ("ready", 2, 2)
        );
        assert_eq!(rows[0].refills, "Eligible Codex usage windows");
        assert_eq!(rows[0].expires_at_ms, Some(1_794_840_420_000.0));

        let zai: Value = serde_json::from_str(
            r#"{"id":"zai:a","provider":"zai","windows":[
              {"key":"reset-packs-5h","kind":"balance","remaining":2,"used":1,"limit":3,"unit":"packs","expiresAt":"2026-11-11T15:47:00Z"},
              {"key":"reset-packs-weekly","kind":"balance","remaining":0,"used":0,"limit":0,"unit":"packs"}
            ]}"#,
        )
        .expect("zai");
        let rows = reset_rows_of(acc(&zai), &wins(&zai)).expect("rows");
        let seen: Vec<(&str, &str, u64)> = rows
            .iter()
            .map(|r| (r.refills.as_str(), r.state.as_str(), r.count))
            .collect();
        assert_eq!(
            seen,
            vec![("5-hour quota", "ready", 2), ("5-hour quota", "used", 1)]
        );
        assert!(rows.iter().all(|r| r.key.starts_with("zai:a|reset-packs-")));
        // The pack keys are windows; a plain usage window is not.
        assert!(is_reset_window(acc(&zai), &wins(&zai)[0]));
        assert!(!is_reset_window(
            acc(&json!({"id":"z","provider":"zai"})),
            &wins(&json!({"windows":[{"key":"5h"}]}))[0]
        ));
    }

    #[test]
    fn read_from_names_the_computer_once() {
        let read_from = |account: Value| {
            reading_group(&ctx(), acc(&account), "")
                .expect("group")
                .rows
                .into_iter()
                .find(|row| row.label == "Read from")
                .map(|row| row.value)
                .expect("Read from")
        };
        assert_eq!(
            read_from(json!({"provider": "claude", "status": "ok",
                "source": "Verified quota on Windows", "platform": "windows"})),
            "Verified quota on Windows"
        );
        assert_eq!(
            read_from(json!({"provider": "codex", "status": "ok",
                "source": "Codex T3 login on 1070ti", "platform": "ubuntu", "host": "1070ti"})),
            "Codex T3 login on 1070ti"
        );
        assert_eq!(
            read_from(json!({"provider": "claude", "status": "ok",
                "source": "Verified quota on Nas1 (fallback)", "platform": "ubuntu", "host": "nas1"})),
            "Verified quota on Nas1 (fallback)"
        );
        assert_eq!(
            read_from(json!({"provider": "claude", "status": "ok",
                "source": "Verified quota on Windows", "platform": "mac"})),
            "Verified quota on Windows, on Mac"
        );
        assert_eq!(
            read_from(json!({"provider": "claude", "status": "ok",
                "source": "Account on Nas10", "platform": "ubuntu", "host": "nas1"})),
            "Account on Nas10, on Nas1"
        );
    }

    #[test]
    fn reading_says_when_the_status_and_each_fact_once() {
        let account = json!({
            "provider": "claude", "status": "cached",
            "sampledAt": "2026-11-11T14:46:00Z", "fetchedAt": "2026-11-11T14:46:10Z",
            "source": "Verified quota", "host": "windows",
            "message": "Showing the last successful reading; live usage is unavailable."
        });
        let g = reading_group(&ctx(), acc(&account), "party").expect("group");
        assert_eq!(g.lead, "Cached.");
        assert_eq!(
            g.rest,
            "Showing the last successful reading; live usage is unavailable."
        );
        assert_eq!(g.head, "Nov 11, 2:46 PM, 1m ago");
        let rows: Vec<(&str, &str)> = g
            .rows
            .iter()
            .map(|r| (r.label.as_str(), r.value.as_str()))
            .collect();
        assert_eq!(
            rows,
            vec![
                ("Read from", "Verified quota, on Windows"),
                ("Profile", "party")
            ]
        );
        assert!(g.rows[1].mono);

        // Fetched shows only when it differs from Sampled by more than 90 s.
        let later = json!({"provider": "claude", "status": "cached", "sampledAt": "2026-11-11T14:46:00Z",
            "fetchedAt": "2026-11-11T14:47:00Z", "source": "Verified quota", "host": "windows", "message": ""});
        let later = reading_group(&ctx(), acc(&later), "").expect("group");
        let labels: Vec<&str> = later.rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, vec!["Read from"]);
        let apart = json!({"provider": "claude", "status": "cached", "sampledAt": "2026-11-11T14:46:00Z",
            "fetchedAt": "2026-11-11T14:56:00Z", "source": "Verified quota", "host": "windows", "message": ""});
        let apart = reading_group(&ctx(), acc(&apart), "").expect("group");
        let labels: Vec<&str> = apart.rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, vec!["Read from", "Fetched"]);
        // A reading with no message says the word for its status; no sample is said, not invented.
        let bare =
            reading_group(&ctx(), acc(&json!({"status": "ok", "host": "mac"})), "").expect("group");
        assert_eq!(bare.rest, "Read from the provider at the last refresh.");
        assert_eq!(bare.head, "Never sampled");
        assert_eq!(bare.rows[0].value, "On Mac");
    }

    fn renewal(sign_ins: Value, extra: Value) -> Value {
        let mut base = json!({
            "runner": "mac", "generatedAt": "2026-11-11T14:46:00Z", "stale": false,
            "needsYou": [], "hosts": [], "signIns": sign_ins,
            "browserSessions": [{"email": "a@example.com", "signedIn": true, "sessionEndsAt": "2026-12-07T14:47:00Z"}]
        });
        for (k, v) in extra.as_object().expect("extra") {
            base[k] = v.clone();
        }
        base
    }

    fn data(renewal: Value) -> Value {
        json!({
            "accounts": [{"id": "c1", "provider": "claude", "email": "A@example.com", "status": "ok", "windows": []}],
            "claudeSignIns": renewal
        })
    }

    fn sign_in(host: &str, profile: &str, ends: &str, extra: Value) -> Value {
        let mut row = json!({
            "host": host, "profile": profile, "email": "a@example.com", "state": "ok",
            "signInEndsAt": ends, "autoRenew": true
        });
        for (k, v) in extra.as_object().expect("extra") {
            row[k] = v.clone();
        }
        row
    }

    #[test]
    fn sign_ins_list_the_runner_and_each_computer() {
        let d = data(renewal(
            json!([
                sign_in(
                    "nas1",
                    "default",
                    "2026-12-01T14:47:00Z",
                    json!({"renewFrom": "2026-11-27T14:47:00Z"})
                ),
                sign_in(
                    "mac",
                    "gmail",
                    "2026-11-21T14:47:00Z",
                    json!({"renewFrom": "2026-11-17T14:47:00Z", "lastResult": "renewed", "lastRenewAt": "2026-11-10T14:47:00Z"})
                )
            ]),
            json!({}),
        ));
        let facts = claude_sign_in_facts(&ctx(), &d, Some("a@example.com")).expect("facts");
        let labels: Vec<&str> = facts.iter().map(|f| f.label.as_str()).collect();
        assert_eq!(
            labels,
            vec![
                "Sign-in renewal",
                "Browser session",
                "Sign-in · Mac gmail",
                "Sign-in · Nas1"
            ]
        );
        assert_eq!(facts[0].value, "Automatic, by the runner on Mac");
        assert!(facts[1].value.starts_with("Signed in until "));
        assert_eq!(
            facts[2].value,
            "ends Nov 21, 2:47 PM · renewed Nov 10 · renews from Nov 17"
        );
        assert_eq!(facts[3].value, "ends Dec 1, 2:47 PM · renews from Nov 27");
        // Mac first is signInsFor's order, not the DTO's.
        assert_eq!(facts[2].label, "Sign-in · Mac gmail");

        // A missing end is said, never invented.
        let missing = data(renewal(
            json!([{ "host": "mac", "profile": "gmail", "email": "a@example.com",
            "state": "ok", "signInEndsAt": null }]),
            json!({}),
        ));
        let facts = claude_sign_in_facts(&ctx(), &missing, Some("a@example.com")).expect("facts");
        assert_eq!(facts.last().expect("row").value, "end not reported");

        // No runner, no new words.
        assert!(
            claude_sign_in_facts(&ctx(), &json!({}), Some("a@example.com"))
                .expect("facts")
                .is_empty()
        );
        assert!(
            claude_sign_in_facts(
                &ctx(),
                &data(renewal(json!([]), json!({}))),
                Some("a@example.com")
            )
            .expect("facts")
            .is_empty()
        );
    }

    #[test]
    fn a_person_only_step_and_a_stopped_runner_are_named() {
        let d = data(renewal(
            json!([sign_in("mac", "party", "2026-11-21T14:47:00Z", json!({}))]),
            json!({"needsYou": [{"email": "a@example.com", "reason": "captcha", "how": "Solve the CAPTCHA.", "since": null}]}),
        ));
        let facts = claude_sign_in_facts(&ctx(), &d, Some("a@example.com")).expect("facts");
        assert_eq!(facts[0].label, "Needs you");
        assert_eq!(facts[0].value, "A CAPTCHA in its Chrome window");
        let note = claude_sign_in_note(&d, Some("a@example.com")).expect("note");
        assert_eq!(note, "Solve the CAPTCHA.");
        // An unknown reason falls back to its own words.
        let unknown = data(renewal(
            json!([sign_in("mac", "party", "2026-11-21T14:47:00Z", json!({}))]),
            json!({"needsYou": [{"email": "a@example.com", "reason": "some_new_reason"}]}),
        ));
        let facts = claude_sign_in_facts(&ctx(), &unknown, Some("a@example.com")).expect("facts");
        assert_eq!(facts[0].value, "some new reason");

        let stopped = data(renewal(
            json!([sign_in("mac", "party", "2026-11-21T14:47:00Z", json!({}))]),
            json!({"stale": true}),
        ));
        let facts = claude_sign_in_facts(&ctx(), &stopped, Some("a@example.com")).expect("facts");
        assert_eq!(
            facts[0].value,
            "Stopped: the runner on Mac last reported Nov 11, 2:46 PM"
        );
        // A stale runner with no readable report says "long ago", never a made-up time.
        let unreadable = data(renewal(
            json!([sign_in("mac", "party", "2026-11-21T14:47:00Z", json!({}))]),
            json!({"stale": true, "generatedAt": null}),
        ));
        let facts =
            claude_sign_in_facts(&ctx(), &unreadable, Some("a@example.com")).expect("facts");
        assert_eq!(
            facts[0].value,
            "Stopped: the runner on Mac last reported long ago"
        );
    }

    #[test]
    fn the_browser_session_and_a_node_diagnostic_are_shown() {
        let out = data(renewal(
            json!([sign_in("mac", "party", "2026-11-21T14:47:00Z", json!({}))]),
            json!({"browserSessions": [{"email": "a@example.com", "signedIn": false, "sessionEndsAt": null}]}),
        ));
        let facts = claude_sign_in_facts(&ctx(), &out, Some("a@example.com")).expect("facts");
        let session = facts
            .iter()
            .find(|f| f.label == "Browser session")
            .expect("session");
        assert_eq!(
            session.value,
            "Signed out: the next renewal needs one CAPTCHA"
        );

        for error in [
            "Node.js executable not found on the renewal runner.",
            "Node.js could not be launched on the renewal runner.",
        ] {
            let d = data(renewal(
                json!([sign_in("mac", "party", "2026-11-21T14:47:00Z", json!({}))]),
                json!({"browserError": error}),
            ));
            let facts = claude_sign_in_facts(&ctx(), &d, Some("a@example.com")).expect("facts");
            assert_eq!(facts[0].value, error);
            let group = claude_sign_in_group(&ctx(), &d, Some("a@example.com"))
                .expect("group")
                .expect("some");
            assert_eq!(group.rest, error);
        }
    }

    #[test]
    fn the_sign_in_table_lists_the_soonest_end_first() {
        let d = data(renewal(
            json!([
                sign_in(
                    "nas1",
                    "party",
                    "2026-12-02T14:47:00Z",
                    json!({"renewFrom": "2026-11-28T14:47:00Z"})
                ),
                sign_in(
                    "windows",
                    "party",
                    "2026-11-30T14:47:00Z",
                    json!({"renewFrom": "2026-11-26T14:47:00Z"})
                ),
                sign_in(
                    "mac",
                    "party",
                    "2026-12-01T02:47:00Z",
                    json!({"renewFrom": "2026-11-27T02:47:00Z"})
                )
            ]),
            json!({}),
        ));
        let g = claude_sign_in_group(&ctx(), &d, Some("A@example.com"))
            .expect("group")
            .expect("some");
        assert_eq!(g.head, "3 of 3 good");
        assert_eq!(g.lead, "Renewed automatically");
        assert_eq!(
            g.rest,
            "by the runner on the Mac. The first ends Nov 30 and renews from Nov 26."
        );
        let rows: Vec<&str> = g.rows.iter().map(|r| r.computer.as_str()).collect();
        assert_eq!(rows, vec!["Windows", "Mac", "Nas1"]);
        assert!(
            g.rows
                .iter()
                .all(|r| r.problem.is_empty() && r.profile == "party")
        );
        assert!(g.browser_session.starts_with("Signed in until "));
        assert_eq!(g.rows[0].ends, "Nov 30, 2:47 PM");
        assert_eq!(g.rows[0].renews, "Nov 26");
    }

    #[test]
    fn a_problem_marks_its_own_row_and_comes_first() {
        let d = data(renewal(
            json!([
                sign_in("windows", "party", "2026-11-30T14:47:00Z", json!({})),
                sign_in(
                    "mac",
                    "party",
                    "2026-12-06T14:47:00Z",
                    json!({"state": "logged_out"})
                ),
                sign_in(
                    "nas1",
                    "default",
                    "2026-12-01T14:47:00Z",
                    json!({"autoRenew": false})
                )
            ]),
            json!({}),
        ));
        let g = claude_sign_in_group(&ctx(), &d, Some("a@example.com"))
            .expect("group")
            .expect("some");
        assert_eq!(g.head, "2 of 3 good");
        assert_eq!(g.lead, "1 of 3 needs a look.");
        assert_eq!(
            g.rest,
            "The runner on the Mac renews the others automatically."
        );
        let rows: Vec<(&str, &str)> = g
            .rows
            .iter()
            .map(|r| (r.computer.as_str(), r.problem.as_str()))
            .collect();
        assert_eq!(
            rows,
            vec![("Mac", "Logged out"), ("Windows", ""), ("Nas1", "")]
        );
        assert_eq!(g.rows[2].renews, "Not automatic");
        assert_eq!(g.rows[2].profile, "default");
        // Two needing a look says "need".
        let two = data(renewal(
            json!([
                sign_in(
                    "mac",
                    "party",
                    "2026-12-06T14:47:00Z",
                    json!({"state": "logged_out"})
                ),
                sign_in(
                    "windows",
                    "party",
                    "2026-12-06T14:47:00Z",
                    json!({"state": "unreadable"})
                ),
                sign_in("nas1", "party", "2026-11-30T14:47:00Z", json!({}))
            ]),
            json!({}),
        ));
        let g = claude_sign_in_group(&ctx(), &two, Some("a@example.com"))
            .expect("group")
            .expect("some");
        assert_eq!(g.lead, "2 of 3 need a look.");
        // No runner, no group.
        assert!(
            claude_sign_in_group(&ctx(), &json!({}), Some("a@example.com"))
                .expect("group")
                .is_none()
        );
    }
}
