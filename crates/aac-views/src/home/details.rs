//! Details' word groups: view-model.mjs `readingGroup` and `openLine`, claude-signins.mjs's facts, group and note,
//! antigravity-data.mjs's plan and service facts and its plan note, and reset-rows.mjs's provider modes and rows.
//!
//! Words only, like `home/mod.rs`: the rows read the account (and, for Claude, the renewal DTO) and return the
//! sentences and label/value pairs the Details panel draws. The clock and the zone are the injected ones [`Ctx`]
//! carries, so every group is testable off the browser. The view composer that draws them is PORT row 32.

use super::windows::{Win, clears_text, clears_text_by, status_word};
use super::{Acc, Ctx};
use crate::js::*;
use serde_json::{Map, Value};

use aac_api::details::{Fact, FactGroup, ResetRow, SignInGroup, SignInRow};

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

fn banked_key(key: &str) -> bool {
    let chars: Vec<char> = key.chars().collect();
    ci_at(&chars, 0, "banked")
        && (ci_at(&chars, 6, "resets")
            || ((chars.get(6) == Some(&'_') || chars.get(6) == Some(&'-'))
                && ci_at(&chars, 7, "resets")))
}

fn zai_pack(key: &str) -> Option<&str> {
    aac_num::zai_windows::reset_pack_kind(key).map(aac_num::zai_windows::ResetPackKind::short)
}

/// reset-rows.mjs `resetsMode`. AAC claims an Antigravity reset only with a login of its own.
pub fn resets_mode(provider: &str, own_login: bool) -> &'static str {
    match provider {
        "claude" | "codex" => "claim",
        "antigravity" if own_login => "claim",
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
        "codex" | "antigravity" => banked_key(key),
        "zai" => zai_pack(key).is_some(),
        _ => false,
    }
}

fn count(v: Option<&Value>) -> Option<u64> {
    let n = finite(v)?;
    (n >= 0.0 && n <= aac_num::ecma::MAX_SAFE_INTEGER as f64 && n.fract() == 0.0)
        .then_some(n as u64)
}

fn millis(v: Option<&Value>) -> R<Option<i64>> {
    match v {
        Some(Value::String(s)) => parse_date(s),
        _ => Ok(None),
    }
}

fn expires(v: Option<&Value>) -> R<Option<f64>> {
    Ok(millis(v)?.map(|t| t as f64))
}

fn refill_words(w: &Win) -> R<String> {
    finish_refill_words(&clears_text(w)?)
}

/// The same words for a reset, with each bucket named by the limit this account carries under
/// that key; a bucket the account does not carry keeps Google's words.
fn refill_words_by_key(w: &Win, windows: &[Win]) -> R<String> {
    let words = clears_text_by(w, |id| {
        windows
            .iter()
            .find(|other| other.key() == Some(id))
            .map(|other| text(other.get("label")).to_owned())
            .filter(|label| !label.is_empty())
    })?;
    finish_refill_words(&words)
}

fn finish_refill_words(words: &str) -> R<String> {
    let words = words.strip_prefix("refills ").unwrap_or(words);
    if words.is_empty() {
        return Ok(String::new());
    }
    let joined = words.split(" + ").collect::<Vec<_>>().join(", ");
    title_word(&joined)
}

fn banked_words(provider: &str) -> &'static str {
    match provider {
        "codex" => "Eligible Codex usage windows",
        "antigravity" => "Eligible Antigravity usage windows",
        _ => "",
    }
}

/// What one Antigravity reset refills: its buckets by the names of the limits that carry them.
fn antigravity_refills(w: &Win, windows: &[Win]) -> R<String> {
    let granted = refill_words_by_key(w, windows)?;
    Ok(if granted.is_empty() {
        banked_words("antigravity").into()
    } else {
        granted
    })
}

/// The same words for a reset and the limits of one fresh list, before they are an account's row.
pub fn banked_refills(buckets: &Value, limits: &[Value]) -> R<String> {
    let mut reset = serde_json::Map::new();
    reset.insert("clears".into(), buckets.clone());
    let limits: Vec<Win> = limits
        .iter()
        .filter_map(Value::as_object)
        .map(super::windows::stand_in)
        .collect();
    antigravity_refills(&super::windows::stand_in(&reset), &limits)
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
        } else if matches!(provider, "codex" | "antigravity") && banked_key(key) {
            let Some(left) = count(w.get("remaining")) else {
                continue;
            };
            if left == 0 {
                continue;
            }
            let refills = if provider == "antigravity" {
                antigravity_refills(w, windows)?
            } else {
                Some(refill_words(w)?)
                    .filter(|granted| !granted.is_empty())
                    .unwrap_or_else(|| banked_words(provider).into())
            };
            rows.push(ResetRow {
                key: format!("{id}|{key}"),
                refills,
                state: if provider == "antigravity"
                    && w.get("claimable") != Some(&Value::Bool(true))
                {
                    "saved".into()
                } else {
                    "ready".into()
                },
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

/// Details' sentence for a reading: what the account says, else what its status says.
pub fn reading_rest<'a>(status: &str, message: &'a str) -> R<&'a str> {
    if !message.is_empty() {
        return Ok(message);
    }
    Ok(lookup(&READING_WORDS, status)?.unwrap_or(""))
}

/// The words a row draws behind a reading's age: the account's own, and nothing else.
pub fn kept_reason(account: Acc) -> R<String> {
    Ok(text(account.get("message")).to_owned())
}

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
    let mut rows: Vec<Fact> = Vec::new();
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
        rest: reading_rest(&status, text(account.get("message")))?.into(),
        rows,
    })
}

fn renewal(data: &Value) -> Option<&Map<String, Value>> {
    let value = obj(data.get("claudeSignIns"))?;
    matches!(value.get("signIns"), Some(Value::Array(_))).then_some(value)
}

fn address(email: Option<&str>) -> R<String> {
    let t = trim(email.unwrap_or(""));
    if !t.is_ascii() {
        return Err(Decline("case-map"));
    }
    Ok(t.to_ascii_lowercase())
}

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

fn host_word(cx: &Ctx, host: &str) -> R<String> {
    lookup(&[], host)?;
    Ok(cx
        .computers
        .iter()
        .find(|(id, _)| id == host)
        .map(|(_, label)| label.clone())
        .unwrap_or_else(|| host.to_string()))
}

fn host_of(cx: &Ctx, value: Option<&Value>) -> R<String> {
    let host = string_of(value)?;
    host_word(cx, &host)
}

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

fn need_word(reason: Option<&Value>) -> R<String> {
    let Some(Value::String(r)) = reason else {
        return Ok(String::new());
    };
    Ok(match lookup(&NEED_WORDS, r)? {
        Some(word) => word.into(),
        None => result_word(reason)?,
    })
}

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
    let renewal_off = matches!(r.get("enabled"), Some(Value::Bool(false)));
    let renewal = match &browser_error {
        Some(error) => Some(error.clone()),
        None if renewal_off => None,
        None if truthy(r.get("stale")) => Some(format!(
            "Stopped: the runner on {runner} last reported {}",
            match valid_date(r.get("generatedAt"))? {
                Some(at) => cx.fmt.date_time(at)?,
                None => "long ago".into(),
            }
        )),
        None => Some(format!("Automatic, by the runner on {runner}")),
    };
    if let Some(value) = renewal {
        facts.push(Fact {
            label: "Sign-in renewal".into(),
            value,
            mono: false,
        });
    }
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

    const NOW: i64 = 1_794_408_420_000;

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
        assert_eq!(resets_mode("claude", false), "claim");
        assert_eq!(resets_mode("codex", false), "claim");
        assert_eq!(resets_mode("zai", false), "zai");
        assert_eq!(resets_mode("qwen", false), "qwen");
        assert_eq!(resets_mode("cursor", false), "");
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
                {"key": aac_num::zai_windows::ResetPackKind::FiveHour.key(), "remaining":4_500_000_000_u64,"used":5_000_000_000_u64},
                {"key": aac_num::zai_windows::ResetPackKind::Weekly.key(), "remaining":9_007_199_254_740_992_u64,"used":2}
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

        let zai = json!({"id":"zai:a","provider":"zai","windows":[
          {"key": aac_num::zai_windows::ResetPackKind::FiveHour.key(), "kind":"balance","remaining":2,"used":1,"limit":3,"unit":"packs","expiresAt":"2026-11-11T15:47:00Z"},
          {"key": aac_num::zai_windows::ResetPackKind::Weekly.key(), "kind":"balance","remaining":0,"used":0,"limit":0,"unit":"packs"}
        ]});
        let rows = reset_rows_of(acc(&zai), &wins(&zai)).expect("rows");
        let seen: Vec<(&str, &str, u64)> = rows
            .iter()
            .map(|r| (r.refills.as_str(), r.state.as_str(), r.count))
            .collect();
        assert_eq!(
            seen,
            vec![("5-hour quota", "ready", 2), ("5-hour quota", "used", 1)]
        );
        assert_eq!(
            rows[0].key,
            format!(
                "zai:a|{}",
                aac_num::zai_windows::ResetPackKind::FiveHour.key()
            )
        );
        assert_eq!(
            rows[1].key,
            format!(
                "zai:a|{}|used",
                aac_num::zai_windows::ResetPackKind::FiveHour.key()
            )
        );
        assert!(is_reset_window(acc(&zai), &wins(&zai)[0]));
        assert!(!is_reset_window(
            acc(&json!({"id":"z","provider":"zai"})),
            &wins(&json!({"windows":[{"key":"5h"}]}))[0]
        ));
    }

    #[test]
    fn antigravity_banked_resets_are_read_as_rows_with_their_own_refill_words() {
        let account = json!({"id":"antigravity:b","provider":"antigravity","windows":[
          {"key":"banked_resets","kind":"balance","remaining":2,"unit":"resets","claimable":true,
           "clears":["weekly"],"expiresAt":"2026-11-16T14:47:00Z","sampledAt":"2026-11-09T14:47:00Z"},
          {"key":"banked_resets_2","kind":"balance","remaining":1,"unit":"resets",
           "reason":"usage-below-threshold"},
          {"key":"gemini-5h","kind":"rate_limit","usedPercent":12.0}
        ]});
        let rows = reset_rows_of(acc(&account), &wins(&account)).expect("rows");
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert_eq!(
            (
                rows[0].state.as_str(),
                rows[0].left,
                rows[0].refills.as_str()
            ),
            ("ready", 2, "Weekly")
        );
        assert_eq!(rows[0].expires_at_ms, Some(1_794_840_420_000.0));
        assert_eq!(
            (
                rows[1].state.as_str(),
                rows[1].refills.as_str(),
                rows[1].expires_at_ms
            ),
            ("saved", "Eligible Antigravity usage windows", None)
        );
        assert!(is_reset_window(acc(&account), &wins(&account)[0]));
        assert!(
            !is_reset_window(acc(&account), &wins(&account)[2]),
            "a meter is not a reset"
        );
    }

    #[test]
    fn an_antigravity_reset_names_the_limits_this_account_carries() {
        let account = json!({"id":"antigravity:c","provider":"antigravity","windows":[
          {"key":"banked_resets","kind":"balance","remaining":2,"unit":"resets","claimable":true,
           "clears":["gemini-weekly","3p-5h"]},
          {"key":"gemini-weekly","label":"Gemini Models · Weekly","kind":"rate_limit","usedPercent":32.0}
        ]});
        let rows = reset_rows_of(acc(&account), &wins(&account)).expect("rows");
        assert_eq!(
            rows[0].refills, "Gemini Models · Weekly, 3p 5h",
            "the refill words are not this account's own names: {}",
            rows[0].refills
        );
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
        assert_eq!(facts[2].label, "Sign-in · Mac gmail");

        let missing = data(renewal(
            json!([{ "host": "mac", "profile": "gmail", "email": "a@example.com",
            "state": "ok", "signInEndsAt": null }]),
            json!({}),
        ));
        let facts = claude_sign_in_facts(&ctx(), &missing, Some("a@example.com")).expect("facts");
        assert_eq!(facts.last().expect("row").value, "end not reported");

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
        for extra in [
            json!({"enabled": false}),
            json!({"enabled": false, "stale": true}),
        ] {
            let off = data(renewal(
                json!([sign_in("mac", "party", "2026-11-21T14:47:00Z", json!({}))]),
                extra,
            ));
            let facts = claude_sign_in_facts(&ctx(), &off, Some("a@example.com")).expect("facts");
            assert!(
                facts.iter().all(|f| f.label != "Sign-in renewal"),
                "{facts:?}"
            );
            assert!(
                facts.iter().any(|f| f.label.starts_with("Sign-in · ")),
                "{facts:?}"
            );
        }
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
        assert!(
            claude_sign_in_group(&ctx(), &json!({}), Some("a@example.com"))
                .expect("group")
                .is_none()
        );
    }
}
