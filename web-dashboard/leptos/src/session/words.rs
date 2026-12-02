//! The sign-in page's words and rules, ported from the retired `public/auth-view.mjs` and `public/transport.mjs`.
//! Pure: no web API is reached (the clock and `Date.parse` are injected), so every test here runs on the host. The
//! tests are those two files' own assertions, by name (their Node tests were retired with them).

use serde_json::Value;

pub const SESSION_KEY: &str = "aac-signed-in-at";
pub const SEEN_KEY: &str = "aac-session-seen-at";
pub const LIFETIME_KEY: &str = "aac-session-hours";
pub const ANALYTICS_SAVED_KEY: &str = "aac.analytics.saved.v1";
/// The offline card retries while it is shown (DESIGN-MOBILE.md 4.6).
pub const OFFLINE_RETRY_SECONDS: i64 = 15;

/// How this browser reaches the dashboard (transport.mjs `transportOf`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    Https,
    Loopback,
    Http,
}

pub fn transport_of(protocol: &str, hostname: &str) -> Transport {
    if protocol == "https:" {
        return Transport::Https;
    }
    let host = hostname
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_lowercase();
    if host == "localhost" || host == "::1" || host.starts_with("127.") {
        Transport::Loopback
    } else {
        Transport::Http
    }
}

/// The sign-in card's network note; `check` is GET /api/auth/check. The words are `config/words/transport.json`'s
/// (`crate::transport`); which one wins is this branch.
pub fn transport_note(transport: Transport, check: Option<&Value>) -> &'static str {
    match transport {
        Transport::Https => crate::transport::note("https"),
        Transport::Loopback => crate::transport::note("loopback"),
        Transport::Http => {
            let trusted = check
                .and_then(|c| c.get("connection"))
                .and_then(|c| c.get("trusted"))
                .and_then(Value::as_bool);
            if trusted == Some(true) {
                return crate::transport::trusted();
            }
            match check
                .and_then(|c| c.get("trustedLocalNetwork"))
                .and_then(Value::as_bool)
            {
                Some(true) => crate::transport::note("untrusted"),
                Some(false) => crate::transport::note("plainTrustOff"),
                None => crate::transport::note("plain"),
            }
        }
    }
}

/// Password strength, a hint and never a gate (the server's rule is 8 code points to 72 bytes). lv 0..5.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Strength {
    pub lv: u8,
    pub pct: f64,
    pub word: String,
    pub hint: String,
    /// The setup form's confirmation line: set by the caller, never by the password alone.
    pub matches: bool,
}

pub fn strength(password: &str) -> Strength {
    if password.is_empty() {
        return Strength {
            lv: 0,
            pct: 0.0,
            word: String::new(),
            hint: "At least 8 characters. Longer is stronger.".into(),
            matches: false,
        };
    }
    let len = password.chars().count();
    let kinds = [
        password.chars().any(|c| c.is_ascii_lowercase()),
        password.chars().any(|c| c.is_ascii_uppercase()),
        password.chars().any(|c| c.is_ascii_digit()),
        password.chars().any(|c| !c.is_ascii_alphanumeric()),
    ]
    .into_iter()
    .filter(|k| *k)
    .count();
    let mut chars = password.chars();
    let same = match chars.next() {
        Some(first) => chars.all(|c| c == first),
        None => false,
    };
    let lower = password.to_lowercase();
    let common = ["password", "12345678", "qwerty", "letmein", "admin"]
        .iter()
        .any(|word| lower.starts_with(word));
    if len < 8 {
        let missing = 8 - len;
        return Strength {
            lv: 1,
            pct: 14.0 + len as f64 * 2.0,
            word: "Too short".into(),
            hint: format!(
                "{missing} more character{} needed",
                if missing == 1 { "" } else { "s" }
            ),
            matches: false,
        };
    }
    if password.len() > 72 {
        return Strength {
            lv: 1,
            pct: 100.0,
            word: "Too long".into(),
            hint: "Keep it within 72 bytes".into(),
            matches: false,
        };
    }
    if same || common {
        return Strength {
            lv: 2,
            pct: 30.0,
            word: "Weak".into(),
            hint: "Easy to guess; avoid common words".into(),
            matches: false,
        };
    }
    let score = (if len >= 20 {
        3.0
    } else if len >= 14 {
        2.0
    } else if len >= 10 {
        1.0
    } else {
        0.0
    }) + (if kinds >= 3 { 1.0 } else { 0.0 })
        + (if kinds >= 2 { 0.5 } else { 0.0 });
    if score >= 3.0 {
        return Strength {
            lv: 5,
            pct: 100.0,
            word: "Strong".into(),
            hint: format!(
                "{len} characters, {kinds} kind{}",
                if kinds == 1 { "" } else { "s" }
            ),
            matches: false,
        };
    }
    if score >= 2.0 {
        return Strength {
            lv: 4,
            pct: 80.0,
            word: "Good".into(),
            hint: format!("{len} characters; 14 or more is stronger"),
            matches: false,
        };
    }
    if score >= 1.0 {
        return Strength {
            lv: 3,
            pct: 58.0,
            word: "Fair".into(),
            hint: "Add length: a few words with dashes works well".into(),
            matches: false,
        };
    }
    Strength {
        lv: 2,
        pct: 36.0,
        word: "Weak".into(),
        hint: "Add length or mix letters, digits and symbols".into(),
        matches: false,
    }
}

/// First-run form check. Returns the field and message of the first problem, or None.
pub fn validate_setup(
    username: &str,
    password: &str,
    confirm: &str,
    code: &str,
    code_required: bool,
) -> Option<(&'static str, String)> {
    let user = username.trim();
    let mut chars = user.chars();
    let rest: Vec<char> = chars.clone().collect();
    let valid_user = matches!(chars.next(), Some(c) if c.is_ascii_alphabetic())
        && (2..=63).contains(&rest.len())
        && rest
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_');
    if !valid_user {
        return Some((
            "user",
            "Start the username with a letter; use 3 or more letters, numbers, - or _.".into(),
        ));
    }
    if password.chars().count() < 8 {
        return Some(("pass", "Use at least 8 characters for the password.".into()));
    }
    if password.len() > 72 {
        return Some((
            "pass",
            "Keep the password within 72 bytes; bcrypt ignores the rest.".into(),
        ));
    }
    if confirm != password {
        return Some((
            "confirm",
            "The confirmation doesn't match the password.".into(),
        ));
    }
    if code_required {
        let key: String = code.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        if key.is_empty() {
            return Some((
                "code",
                "Enter the setup code from the server. It proves you can reach that machine."
                    .into(),
            ));
        }
        if key.len() != 8 {
            return Some((
                "code",
                "That setup code isn't right. It has 8 letters and digits.".into(),
            ));
        }
    }
    None
}

/// One header's value, by name (case-insensitive).
pub fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

/// The limiter's window in minutes from RateLimit-Policy ("5;w=900"); 15 when it is not sent.
pub fn limit_window_minutes(headers: &[(String, String)]) -> u32 {
    let policy = header(headers, "RateLimit-Policy").unwrap_or("");
    let seconds = find_after(policy, "w=")
        .and_then(|rest| {
            rest.chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
                .parse::<u32>()
                .ok()
        })
        .unwrap_or(900) as f64;
    ((seconds / 60.0).round() as u32).max(1)
}

fn find_after<'a>(text: &'a str, needle: &str) -> Option<&'a str> {
    text.find(needle).map(|at| &text[at + needle.len()..])
}

/// Tries left from RateLimit-Remaining, or None when the server does not say.
pub fn tries_left(headers: &[(String, String)]) -> Option<u32> {
    let raw = header(headers, "RateLimit-Remaining")?;
    let value = raw.trim().parse::<f64>().ok()?;
    (value >= 0.0 && value.fract() == 0.0 && value <= u32::MAX as f64).then_some(value as u32)
}

pub fn tries_line(left: Option<u32>, window_minutes: u32) -> String {
    let Some(left) = left else {
        return String::new();
    };
    if left == 0 {
        return format!(
            "That was the last try; the next one pauses sign-in for {window_minutes} minutes."
        );
    }
    format!(
        "{left} {} left before sign-in pauses for {window_minutes} minutes.",
        if left == 1 { "try" } else { "tries" }
    )
}

/// Seconds to wait from Retry-After (or RateLimit-Reset); None when the server does not say.
pub fn retry_seconds(
    headers: &[(String, String)],
    now_ms: f64,
    parse_date: &dyn Fn(&str) -> Option<f64>,
) -> Option<u32> {
    for name in ["Retry-After", "RateLimit-Reset"] {
        let Some(raw) = header(headers, name) else {
            continue;
        };
        if raw.is_empty() {
            continue;
        }
        if let Ok(n) = raw.trim().parse::<f64>()
            && n.is_finite()
            && n > 0.0
        {
            return Some(n.ceil() as u32);
        }
        if let Some(at) = parse_date(raw) {
            return Some((((at - now_ms) / 1000.0).ceil() as i64).max(1) as u32);
        }
    }
    None
}

/// The rate-limited banner: "Try again in 15 minutes", the clock time it opens, and the countdown's start.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Limited {
    pub title: String,
    pub body: String,
    pub until: String,
    pub seconds: u32,
}

pub fn limited_view(seconds: Option<u32>, now_ms: f64, clock: &dyn Fn(f64) -> String) -> Limited {
    let Some(seconds) = seconds.filter(|s| *s > 0) else {
        return Limited {
            title: "Try again later".into(),
            body: "Too many tries from this address. Sign-in opens again after a short pause."
                .into(),
            until: String::new(),
            seconds: 0,
        };
    };
    let minutes = seconds.div_ceil(60);
    let title = if seconds < 60 {
        format!("Try again in {seconds} seconds")
    } else {
        format!(
            "Try again in {minutes} {}",
            if minutes == 1 { "minute" } else { "minutes" }
        )
    };
    Limited {
        title,
        body: "Too many tries from this address. Sign-in opens again at".into(),
        until: clock(now_ms + seconds as f64 * 1000.0),
        seconds,
    }
}

/// When the server reports no session but this browser had one: why it ended.
pub fn ended_reason(at: Option<f64>, hours: i64, now_ms: f64) -> Option<&'static str> {
    let at = at?;
    if hours <= 0 {
        return Some("ended");
    }
    if now_ms - at >= hours as f64 * 3_600_000.0 - 60_000.0 {
        Some("expired")
    } else {
        Some("ended")
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Banner {
    pub title: String,
    pub body: String,
}

pub fn expired_banner(reason: &str, hours: i64) -> Banner {
    let reason = if reason == "expired" && hours <= 0 {
        "ended"
    } else {
        reason
    };
    if reason == "revoked" {
        return Banner {
            title: "Signed out from another browser".into(),
            body: "This browser was signed out from another one, with Sign out other browsers, a password change or Sign out all devices. Sign in again to continue.".into(),
        };
    }
    let lasts = if hours >= 24 && hours % 24 == 0 {
        match hours {
            24 => "1 day".into(),
            168 => "7 days".into(),
            720 => "30 days".into(),
            2160 => "90 days".into(),
            8760 => "1 year".into(),
            h => format!("{} days", h / 24),
        }
    } else {
        format!("{hours} hours")
    };
    if reason == "expired" {
        Banner {
            title: format!("Signed out after {lasts}"),
            body: format!(
                "Sessions on this dashboard end after {lasts} without use. Your trays stayed connected."
            ),
        }
    } else {
        Banner {
            title: "Your session ended".into(),
            body: "The dashboard signed this browser out before its session ran out, for example after a password change or with Remember me off. Your trays stayed connected.".into(),
        }
    }
}

/// The words for a refused sign-in that is not a wrong password or a pause. A 500 never counts as a wrong password.
pub fn login_failure(status: Option<u16>, network: bool) -> &'static str {
    match status {
        Some(500) | Some(502) | Some(503) => "Sign-in failed on the dashboard. Try again.",
        _ if network => "The dashboard did not answer. Check the connection and try again.",
        Some(400) => "Enter your username and password.",
        _ => "Sign-in failed. Try again.",
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Offline {
    pub title: String,
    pub strong: String,
    pub body: String,
    pub meta: String,
}

pub fn offline_view(host: &str, tried_at_ms: f64, clock: &dyn Fn(f64) -> String) -> Offline {
    Offline {
        title: "Can't reach the dashboard".into(),
        strong: host.to_string(),
        body: "did not answer. Check this device's connection, or that the dashboard computer is awake.".into(),
        meta: format!(
            "Last tried {} · trying again every {OFFLINE_RETRY_SECONDS} s",
            clock(tried_at_ms)
        ),
    }
}

/// The first-run form's refusals in plain words: (field, message); an empty field is a banner only.
pub fn setup_failure(
    status: Option<u16>,
    code: Option<&str>,
    tries_left: Option<u32>,
    reason: Option<&str>,
    check: Option<&Value>,
) -> (&'static str, String) {
    match code {
        Some("setup_code_required") | Some("setup_code_invalid") => {
            let left = match tries_left {
                None => String::new(),
                Some(0) => " That was the last try before a 15-minute pause.".into(),
                Some(n) => format!(" {n} {} left.", if n == 1 { "try" } else { "tries" }),
            };
            (
                "code",
                format!("That setup code isn't right. It has 8 letters and digits.{left}"),
            )
        }
        Some("secure_transport_required") => {
            let trusted = check
                .and_then(|c| c.get("trustedLocalNetwork"))
                .and_then(Value::as_bool);
            if trusted == Some(true) {
                ("", "This address is not on your trusted local network. Set up sign-in from your home network, or on the dashboard computer itself.".into())
            } else {
                ("", "Setting up from another computer needs local network trust, which is off. Set up sign-in on the dashboard computer itself, or run ai-account-center dashboard auth setup there.".into())
            }
        }
        Some("invalid_username") => (
            "user",
            "Start the username with a letter; use 3 or more letters, numbers, - or _.".into(),
        ),
        Some("weak_password") => (
            "pass",
            if reason == Some("too_long") {
                "Keep the password within 72 bytes; bcrypt ignores the rest.".into()
            } else {
                "Use at least 8 characters for the password.".into()
            },
        ),
        Some("managed_by_env") => (
            "",
            "The sign-in comes from environment variables on the dashboard computer, so it is set up there."
                .into(),
        ),
        Some("rate_limited") => (
            "code",
            "Too many tries from this address. Wait 15 minutes, then try again.".into(),
        ),
        _ if status.is_some_and(|s| s >= 500) => (
            "",
            "The sign-in could not be created on the dashboard. Try again.".into(),
        ),
        _ => ("", "The sign-in could not be created. Try again.".into()),
    }
}

/// A refused sign-out in plain words (account-actions.mjs `signOutFailureText`, through its `errorText`).
pub fn sign_out_failure(network: bool, status: Option<u16>, code: Option<&str>) -> Banner {
    if network {
        return Banner {
            title: "Not signed out".into(),
            body: "The dashboard did not answer, so this browser is still signed in. Check the connection and try again.".into(),
        };
    }
    if let Some(code) = code.filter(|c| !c.is_empty())
        && status.is_none_or(|s| s < 500)
    {
        let (title, body) = match code {
            "auth_required" => (
                "Signed out",
                "This browser is no longer signed in. Sign in again to continue.",
            ),
            "session_revoked" => (
                "Signed out from another browser",
                "Sign in again to continue.",
            ),
            "device_scope" => (
                "Not allowed from a tray",
                "This needs a browser session on the dashboard.",
            ),
            "origin_required" => (
                "Refused for safety",
                "The request did not come from this dashboard page. Reload the page and try again.",
            ),
            "json_required" | "invalid_json" | "unexpected_query" | "body_too_large" => (
                "The request was not understood",
                "Reload the page and try again.",
            ),
            "invalid_body" => (
                "That was not accepted",
                "Something in the request was not in the expected form. Check what you typed and try again.",
            ),
            "not_found" => (
                "Not on this server",
                "This dashboard does not have that route. It may need an update.",
            ),
            "token_in_query" => (
                "Refused for safety",
                "A device token must never be sent in an address.",
            ),
            "internal_error" => (
                "Something failed on the dashboard",
                "Nothing was changed. Try again.",
            ),
            _ => ("That did not work", "Try again."),
        };
        return Banner {
            title: title.into(),
            body: body.into(),
        };
    }
    Banner {
        title: "Not signed out".into(),
        body: "Sign-out failed on the dashboard. Try again.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    fn no_date(_: &str) -> Option<f64> {
        None
    }

    fn clock(_: f64) -> String {
        "3:05 PM".into()
    }

    #[test]
    fn password_strength_is_a_hint_with_the_concept_levels() {
        let empty = strength("");
        assert_eq!(
            (
                empty.lv,
                empty.pct,
                empty.word.as_str(),
                empty.hint.as_str()
            ),
            (0, 0.0, "", "At least 8 characters. Longer is stronger.")
        );
        assert_eq!(strength("abc").word, "Too short");
        assert_eq!(strength("abc").hint, "5 more characters needed");
        assert_eq!(strength("password123").word, "Weak");
        assert_eq!(strength("abcdefghij").word, "Fair");
        assert_eq!(strength("abcdefghijklmn").word, "Good");
        assert_eq!(strength("summit-ledger-42").word, "Strong");
        assert_eq!(strength("Summit-Ledger-42-Atlas!").word, "Strong");
        assert_eq!(strength(&"x".repeat(73)).word, "Too long");
    }

    #[test]
    fn the_first_run_form_checks_the_username_password_confirmation_and_code() {
        let ok = (
            "operator",
            "summit-ledger-42",
            "summit-ledger-42",
            "K7QF-2MXD",
        );
        assert_eq!(validate_setup(ok.0, ok.1, ok.2, ok.3, false), None);
        assert_eq!(validate_setup(ok.0, ok.1, ok.2, ok.3, true), None);
        assert_eq!(
            validate_setup("1x", ok.1, ok.2, ok.3, false).unwrap().0,
            "user"
        );
        assert_eq!(
            validate_setup(ok.0, "short", "short", ok.3, false)
                .unwrap()
                .0,
            "pass"
        );
        assert_eq!(
            validate_setup(ok.0, ok.1, "other", ok.3, false).unwrap().0,
            "confirm"
        );
        assert_eq!(
            validate_setup(ok.0, ok.1, ok.2, "", true).unwrap().0,
            "code"
        );
        assert_eq!(
            validate_setup(ok.0, ok.1, ok.2, "ABC", true).unwrap().1,
            "That setup code isn't right. It has 8 letters and digits."
        );
    }

    #[test]
    fn tries_left_and_the_pause_come_from_the_login_limiter_headers() {
        let h = headers(&[
            ("RateLimit-Policy", "5;w=900"),
            ("RateLimit-Remaining", "3"),
        ]);
        assert_eq!(limit_window_minutes(&h), 15);
        assert_eq!(tries_left(&h), Some(3));
        assert_eq!(
            tries_line(Some(3), 15),
            "3 tries left before sign-in pauses for 15 minutes."
        );
        assert_eq!(
            tries_line(Some(1), 15),
            "1 try left before sign-in pauses for 15 minutes."
        );
        assert!(tries_line(Some(0), 15).starts_with("That was the last try"));
        assert_eq!(tries_line(None, 15), "");
        assert_eq!(tries_left(&headers(&[])), None);
        assert_eq!(limit_window_minutes(&headers(&[])), 15);
        assert_eq!(
            retry_seconds(&headers(&[("Retry-After", "877")]), 0.0, &no_date),
            Some(877)
        );
        assert_eq!(
            retry_seconds(&headers(&[("RateLimit-Reset", "30")]), 0.0, &no_date),
            Some(30)
        );
        assert_eq!(retry_seconds(&headers(&[]), 0.0, &no_date), None);
    }

    #[test]
    fn the_rate_limited_banner_says_when_sign_in_opens_again_and_never_invents_a_time() {
        let view = limited_view(Some(877), 0.0, &clock);
        assert_eq!(view.title, "Try again in 15 minutes");
        assert_eq!(view.seconds, 877);
        assert!(!view.until.is_empty());
        assert_eq!(
            limited_view(Some(40), 0.0, &clock).title,
            "Try again in 40 seconds"
        );
        let later = limited_view(None, 0.0, &clock);
        assert_eq!(later.title, "Try again later");
        assert_eq!(later.until, "");
    }

    #[test]
    fn a_session_that_ended_is_told_apart_from_one_that_ran_out() {
        let now = 1_000_000_000.0;
        assert_eq!(ended_reason(None, 24, now), None);
        assert_eq!(
            ended_reason(Some(now - 25.0 * 3_600_000.0), 24, now),
            Some("expired")
        );
        assert_eq!(
            ended_reason(Some(now - 3_600_000.0), 24, now),
            Some("ended")
        );
        assert_eq!(
            ended_reason(Some(now - 8.0 * 24.0 * 3_600_000.0), 168, now),
            Some("expired")
        );
        assert!(
            expired_banner("expired", 168)
                .body
                .contains("end after 7 days without use")
        );
        assert!(!expired_banner("ended", 168).body.contains("restarted"));
        assert_eq!(
            expired_banner("expired", 24).title,
            "Signed out after 1 day"
        );
        assert_eq!(
            expired_banner("expired", 720).title,
            "Signed out after 30 days"
        );
        assert_eq!(
            expired_banner("expired", 8760).title,
            "Signed out after 1 year"
        );
        assert_eq!(
            expired_banner("expired", 36).title,
            "Signed out after 36 hours"
        );
        assert_eq!(expired_banner("ended", 24).title, "Your session ended");
        // with the lifetime unknown, an ended session is never called expired after a made-up length
        assert_eq!(
            ended_reason(Some(now - 30.0 * 24.0 * 3_600_000.0), 0, now),
            Some("ended")
        );
        assert_eq!(expired_banner("expired", 0).title, "Your session ended");
        assert_eq!(
            expired_banner("revoked", 168).title,
            "Signed out from another browser"
        );
    }

    #[test]
    fn the_network_note_follows_the_address_and_the_check() {
        assert_eq!(transport_of("https:", "aac.lan"), Transport::Https);
        assert_eq!(transport_of("http:", "localhost"), Transport::Loopback);
        assert_eq!(transport_of("http:", "127.0.0.1"), Transport::Loopback);
        assert_eq!(transport_of("http:", "[::1]"), Transport::Loopback);
        assert_eq!(transport_of("http:", "aac.lan"), Transport::Http);
        assert!(transport_note(Transport::Http, None).contains("plain HTTP"));
        let trusted = serde_json::json!({"connection": {"trusted": true}});
        assert!(
            transport_note(Transport::Http, Some(&trusted)).starts_with("Local network trusted.")
        );
        let untrusted = serde_json::json!({"trustedLocalNetwork": false});
        assert!(
            transport_note(Transport::Http, Some(&untrusted))
                .contains("local network trust is off")
        );
        let elsewhere = serde_json::json!({"trustedLocalNetwork": true});
        assert!(
            transport_note(Transport::Http, Some(&elsewhere))
                .contains("not on your trusted local network")
        );
    }

    /// transport-words.test.mjs "the note follows the address, then the check, and comes from the runtime": every case
    /// is the file's word (`config/words/transport.json`), picked by the address first and then the check.
    #[test]
    fn the_note_follows_the_address_then_the_check_and_is_the_files_word() {
        use crate::transport::{note, trusted};
        use serde_json::json;
        assert_eq!(transport_note(Transport::Https, None), note("https"));
        assert_eq!(transport_note(Transport::Loopback, None), note("loopback"));
        // The address wins over any check: an https or loopback address never shows the network's note.
        let trusted_check = json!({"connection": {"trusted": true}, "trustedLocalNetwork": true});
        assert_eq!(
            transport_note(Transport::Https, Some(&trusted_check)),
            note("https")
        );
        assert_eq!(
            transport_note(Transport::Loopback, Some(&trusted_check)),
            note("loopback")
        );
        // A trusted network wins over the plain-HTTP warning; an explicitly untrusted one does not.
        assert_eq!(
            transport_note(
                Transport::Http,
                Some(&json!({"connection": {"trusted": true}}))
            ),
            trusted()
        );
        assert_eq!(
            transport_note(Transport::Http, Some(&json!({"trustedLocalNetwork": true}))),
            note("untrusted")
        );
        assert_eq!(
            transport_note(
                Transport::Http,
                Some(&json!({"trustedLocalNetwork": false}))
            ),
            note("plainTrustOff")
        );
        assert_eq!(transport_note(Transport::Http, None), note("plain"));
        // A check that says nothing about trust is the plain-HTTP case, not a guess about the network.
        assert_eq!(
            transport_note(Transport::Http, Some(&json!({}))),
            note("plain")
        );
        // A connection that is not trusted falls through to what the network setting says.
        assert_eq!(
            transport_note(
                Transport::Http,
                Some(&json!({"connection": {"trusted": false}, "trustedLocalNetwork": true}))
            ),
            note("untrusted")
        );
    }

    /// transport-words.test.mjs "the transport itself is still the address's, not the network's".
    #[test]
    fn the_transport_is_the_addresss_not_the_networks() {
        assert_eq!(transport_of("https:", "nas1"), Transport::Https);
        assert_eq!(transport_of("http:", "localhost"), Transport::Loopback);
        assert_eq!(transport_of("http:", "127.0.0.1"), Transport::Loopback);
        assert_eq!(transport_of("http:", "::1"), Transport::Loopback);
        assert_eq!(transport_of("http:", "[::1]"), Transport::Loopback);
        // Any 127.x is this computer, and the rule has always read the prefix rather than the whole address.
        assert_eq!(transport_of("http:", "127.0.0.53"), Transport::Loopback);
        assert_eq!(transport_of("http:", "192.0.2.10"), Transport::Http);
        assert_eq!(transport_of("http:", "NAS1.LAN"), Transport::Http);
        assert_eq!(transport_of("http:", "LOCALHOST"), Transport::Loopback);
    }

    #[test]
    fn a_failed_sign_in_never_reads_a_500_as_a_wrong_password() {
        assert_eq!(
            login_failure(Some(500), false),
            "Sign-in failed on the dashboard. Try again."
        );
        assert_eq!(
            login_failure(None, true),
            "The dashboard did not answer. Check the connection and try again."
        );
        assert_eq!(
            login_failure(Some(400), false),
            "Enter your username and password."
        );
        assert_eq!(
            login_failure(Some(418), false),
            "Sign-in failed. Try again."
        );
    }

    #[test]
    fn the_offline_card_names_the_host_and_the_last_try() {
        let words = offline_view("dashboard.example.test:8443", 0.0, &clock);
        assert_eq!(words.title, "Can't reach the dashboard");
        assert_eq!(words.strong, "dashboard.example.test:8443");
        assert!(words.body.contains("did not answer"));
        assert_eq!(words.meta, "Last tried 3:05 PM · trying again every 15 s");
        assert_eq!(offline_view("", 0.0, &clock).strong, "");
    }

    #[test]
    fn the_first_run_refusals_in_plain_words() {
        let check = serde_json::json!({"trustedLocalNetwork": false});
        assert_eq!(
            setup_failure(Some(403), Some("setup_code_invalid"), Some(2), None, None),
            (
                "code",
                "That setup code isn't right. It has 8 letters and digits. 2 tries left."
                    .to_string()
            )
        );
        assert_eq!(
            setup_failure(Some(403), Some("setup_code_required"), None, None, None).0,
            "code"
        );
        assert!(
            setup_failure(
                Some(403),
                Some("secure_transport_required"),
                None,
                None,
                Some(&check)
            )
            .1
            .contains("local network trust, which is off")
        );
        let trusted = serde_json::json!({"trustedLocalNetwork": true});
        assert!(
            setup_failure(
                Some(403),
                Some("secure_transport_required"),
                None,
                None,
                Some(&trusted)
            )
            .1
            .contains("not on your trusted local network")
        );
        // Without network details the refusal gives no HTTPS or tunnel advice.
        let unknown = setup_failure(
            Some(403),
            Some("secure_transport_required"),
            None,
            None,
            None,
        )
        .1;
        assert!(!unknown.contains("HTTPS"), "{unknown}");
        assert!(!unknown.contains("tunnel"), "{unknown}");
        assert_eq!(
            setup_failure(Some(400), Some("invalid_username"), None, None, None).0,
            "user"
        );
        assert!(
            setup_failure(
                Some(400),
                Some("weak_password"),
                None,
                Some("too_long"),
                None
            )
            .1
            .contains("72 bytes")
        );
        assert!(
            setup_failure(Some(409), Some("managed_by_env"), None, None, None)
                .1
                .contains("environment variables")
        );
        assert!(
            setup_failure(Some(500), None, None, None, None)
                .1
                .contains("could not be created on the dashboard")
        );
    }

    /// auth-view.test.mjs "the sign-in screen states the remembered lifetime and words an unknown one without a
    /// number": the wiring between the sign-in page, its machine and the dashboard controller, read from their sources
    /// (this file is none of them, so a needle below cannot match itself).
    #[test]
    fn the_sign_in_screen_states_the_remembered_lifetime_and_words_an_unknown_one_without_a_number()
    {
        let page = include_str!("mod.rs");
        let machine = include_str!("machine.rs");
        let dashboard = include_str!("../dash/controller/accounts.rs");
        // The frame's sign-in page (mod.rs session_line, unit-tested there) words an unknown lifetime without a number.
        assert!(
            page.contains(r#"0 => "Session length is set in the dashboard's Settings".into()"#)
        );
        assert!(page.contains("session_line(view.with(|v| v.session_hours))"));
        assert!(!page.contains(r#""7 days""#));
        // The sign-in session starts from the remembered lifetime and learns it from setup; the dashboard controller
        // learns it from Settings' session read, so the next sign-in page states it.
        assert!(machine.contains("(env.store.get)(words::LIFETIME_KEY)"));
        assert!(machine.contains("fn learn_session_hours"));
        assert!(
            dashboard.contains(r#"state.accounts.state.signin["session"]["sessionTimeoutHours"]"#)
        );
        // Nothing of the sign-in is JavaScript any more: the state machine and its words live here.
        let public = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../public");
        assert!(public.is_dir(), "{public:?} is the public dir");
        for retired in ["frame-session.mjs", "auth-view.mjs", "transport.mjs"] {
            assert!(!public.join(retired).exists(), "{retired} is retired");
        }
    }

    #[test]
    fn a_refused_sign_out_is_worded_here_never_by_the_server() {
        assert_eq!(sign_out_failure(true, None, None).title, "Not signed out");
        assert_eq!(
            sign_out_failure(true, None, None).body,
            "The dashboard did not answer, so this browser is still signed in. Check the connection and try again."
        );
        assert_eq!(
            sign_out_failure(false, Some(500), None).body,
            "Sign-out failed on the dashboard. Try again."
        );
        assert_eq!(
            sign_out_failure(false, Some(403), Some("origin_required")).title,
            "Refused for safety"
        );
        assert_eq!(
            sign_out_failure(false, Some(400), Some("invalid_body")).title,
            "That was not accepted"
        );
        assert_eq!(
            sign_out_failure(false, Some(418), Some("teapot")).title,
            "That did not work"
        );
    }
}
