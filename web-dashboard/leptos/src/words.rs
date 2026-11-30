//! The words Accounts shares with Home, Details and the cards.
//!
//! `view-model.mjs` is where these live today, and every wave-3 module that draws an account row reads them from
//! there (`accounts-view.mjs:11` imports nine of them, `accounts-controller.mjs:24` two). The wave-3 port builds the
//! Accounts view in Rust, so the words it needs are here once, with the meanings the JavaScript gives them: the same
//! five ruler words `view-model.mjs` exports, the account-name rule, the plan label (including Cursor's table), the
//! update total and the catalog-pending test.
//!
//! The words that read a time parse with the browser's own `Date.parse` ([`relative`]), so they are exercised on the
//! host through the measured age ([`relative_ms`]); everything else takes plain values and is tested directly.

use serde_json::Value;
use std::sync::OnceLock;

/// `config/tables/cursor-plans.json`: the Cursor and X plan codes and their display names, the table
/// `cursor-data.mjs` serves the page through the seam.
const CURSOR_PLANS: &str = include_str!("../../../config/tables/cursor-plans.json");

/// One run of text in a page's line (`view-model.mjs` `run`): the words, whether they are emphasised, and the tone
/// word the stylesheet colours by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    pub strong: bool,
    pub tone: String,
}

/// view-model.mjs `run(value, strong = false, tone = '')`.
pub fn run(text: impl Into<String>, strong: bool, tone: &str) -> Run {
    Run {
        text: text.into(),
        strong,
        tone: tone.to_string(),
    }
}

/// view-model.mjs `duration`: `2d 5h`, `2h 5m`, `1m` (never `0m`).
pub fn duration(ms: i64) -> String {
    let m = ms.max(0) / 60_000;
    let (h, d) = (m / 60, m / 60 / 24);
    if d >= 1 {
        format!("{d}d {}h", h % 24)
    } else if h >= 1 {
        format!("{h}h {}m", m % 60)
    } else {
        format!("{}m", m.max(1))
    }
}

/// view-model.mjs `relative`, of an age the caller has already measured against the page's clock.
pub fn relative_ms(delta: i64) -> String {
    if delta < 10_000 {
        "just now".into()
    } else {
        format!("{} ago", duration(delta))
    }
}

/// view-model.mjs `relative(value, now)`: the age of a server time, or `""` when it does not parse.
pub fn relative(value: &str, now_ms: f64) -> String {
    match parsed(value) {
        Some(t) => relative_ms((now_ms - t) as i64),
        None => String::new(),
    }
}

/// `Date.parse(value)` as the browser answers it: `None` where JavaScript gives `NaN`.
pub fn parsed(value: &str) -> Option<f64> {
    if value.is_empty() {
        return None;
    }
    let ms = js_sys::Date::parse(value);
    (!ms.is_nan()).then_some(ms)
}

/// view-model.mjs `statusWord`: the reading's own word, never an invented one.
pub fn status_word(status: &str) -> &'static str {
    match status {
        "ok" => "Live",
        "cached" => "Cached",
        "needs_sign_in" => "Sign-in needed",
        "error" => "Refresh failed",
        _ => "Unavailable",
    }
}

/// view-model.mjs `planLabel`: a Cursor code through its table, a short code title-cased, a longer name as it is.
pub fn plan_label(plan: &str, provider: &str) -> String {
    if provider == "cursor" {
        return cursor_plan_label(plan);
    }
    if plan.is_empty() {
        return String::new();
    }
    if plan.encode_utf16().count() <= 5 {
        title_word(plan)
    } else {
        plan.to_string()
    }
}

/// cursor-data.mjs `cursorPlanLabel`: the X and legacy tables' label for a code, else the code itself.
pub fn cursor_plan_label(plan: &str) -> String {
    static TABLE: OnceLock<Value> = OnceLock::new();
    let table = TABLE.get_or_init(|| serde_json::from_str(CURSOR_PLANS).unwrap_or(Value::Null));
    for key in ["xPlans", "legacyPlans"] {
        let label = table[key]
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["code"].as_str() == Some(plan)))
            .and_then(|row| row["label"].as_str());
        if let Some(label) = label {
            return label.to_string();
        }
    }
    plan.to_string()
}

/// view-model.mjs `platformLabel`: the computer registry's label, `Linux` for the shared Ubuntu sources, a
/// title-cased id otherwise, and `Unknown` for none.
pub fn platform_label(id: &str) -> String {
    if let Some((_, label)) = crate::host_labels::host_labels()
        .into_iter()
        .find(|(host, _)| host == id)
    {
        return label;
    }
    if id == "linux" {
        return "Linux".into();
    }
    if id.is_empty() {
        return "Unknown".into();
    }
    title_word(id)
}

/// view-model.mjs `accountName`: the name the owner gave the account is the heading and its email the line under it.
/// A label that only repeats the email or the provider's own name is no name; then the heading stays the email, else
/// the label. `owner_email` (typed where the provider reports none) shows only without a provider email.
/// Returns (heading, email line).
pub fn account_name(
    email: &str,
    owner_email: &str,
    label: &str,
    provider_label: &str,
    fallback: &str,
) -> (String, String) {
    let email = if email.is_empty() { owner_email } else { email };
    let same =
        |a: &str, b: &str| !a.is_empty() && !b.is_empty() && a.to_lowercase() == b.to_lowercase();
    let named = !label.is_empty() && !same(label, email) && !same(label, provider_label);
    let heading = if named {
        label
    } else if !email.is_empty() {
        email
    } else if !label.is_empty() {
        label
    } else {
        fallback
    };
    (
        heading.to_string(),
        if named {
            email.to_string()
        } else {
            String::new()
        },
    )
}

/// view-model.mjs `claudeSignInNeeded`: the computers the server says need a sign-in before Open, as
/// `Mac`, `Windows` or `Mac and Windows`; `""` when none.
pub fn claude_sign_in_needed(platforms: &[&str]) -> String {
    ["mac", "windows"]
        .iter()
        .filter(|platform| platforms.contains(platform))
        .map(|platform| if *platform == "mac" { "Mac" } else { "Windows" })
        .collect::<Vec<_>>()
        .join(" and ")
}

/// view-model.mjs `updateTotal`: the rows a run expects — the job's own count when it has one, else one row per app on
/// every registered computer.
pub fn update_total(expected: Option<f64>, hosts: usize, apps_per_host: u32) -> f64 {
    match expected {
        Some(n) if n.is_finite() && n > 0.0 => n,
        _ => (hosts as f64) * (apps_per_host as f64),
    }
}

/// view-model.mjs `isCatalogPending`: a failed row whose reason is that the app is not registered yet.
pub fn is_catalog_pending(status: &str, message: &str) -> bool {
    (status == "restart_failed" || status == "failed") && message.contains("not registered yet")
}

/// The first character upper-cased, the rest unchanged (the JS `word[0].toUpperCase() + word.slice(1)`).
fn title_word(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_read_in_the_pages_own_units() {
        // view-model.mjs `duration`: days and hours, hours and minutes, then whole minutes with a floor of one.
        assert_eq!(duration(0), "1m");
        assert_eq!(duration(59_999), "1m");
        assert_eq!(duration(30 * 60_000), "30m");
        assert_eq!(duration(3_600_000), "1h 0m");
        assert_eq!(duration(2 * 3_600_000 + 5 * 60_000), "2h 5m");
        assert_eq!(duration(26 * 3_600_000), "1d 2h");
        assert_eq!(duration(-5), "1m", "a clock skew is not a negative age");
    }

    #[test]
    fn relatives_say_just_now_under_ten_seconds_and_the_age_after() {
        // view-model.mjs `relative`: `just now` below ten seconds, else the duration and ` ago`.
        assert_eq!(relative_ms(0), "just now");
        assert_eq!(relative_ms(9_999), "just now");
        assert_eq!(relative_ms(10_000), "1m ago");
        assert_eq!(relative_ms(26 * 3_600_000), "1d 2h ago");
        assert_eq!(relative_ms(-1), "just now");
    }

    #[test]
    fn status_words_are_the_pages_own_and_unknown_is_unavailable() {
        assert_eq!(status_word("ok"), "Live");
        assert_eq!(status_word("cached"), "Cached");
        assert_eq!(status_word("needs_sign_in"), "Sign-in needed");
        assert_eq!(status_word("error"), "Refresh failed");
        assert_eq!(status_word("unavailable"), "Unavailable");
        assert_eq!(status_word("something-else"), "Unavailable");
        assert_eq!(status_word(""), "Unavailable");
    }

    #[test]
    fn plan_labels_title_case_only_short_codes_and_read_cursors_table() {
        assert_eq!(plan_label("pro", "claude"), "Pro");
        assert_eq!(plan_label("max", "claude"), "Max");
        assert_eq!(plan_label("", "claude"), "");
        assert_eq!(
            plan_label("team plan", "claude"),
            "team plan",
            "six characters stay as they are"
        );
        assert_eq!(plan_label("TEAM", "codex"), "TEAM");
        // Cursor's codes are the canonical table's words, not a title-cased code.
        assert_eq!(plan_label("unified_ultra", "cursor"), "X Ultra");
        assert_eq!(plan_label("pro_plus", "cursor"), "Pro+");
        assert_eq!(plan_label("ultra", "cursor"), "Cursor Ultra");
        assert_eq!(plan_label("made-up", "cursor"), "made-up");
        assert_eq!(cursor_plan_label("super"), "X Super");
    }

    #[test]
    fn platform_labels_come_from_the_registry_with_linux_and_unknown_last() {
        let registry = crate::host_labels::host_labels();
        for (id, label) in &registry {
            assert_eq!(&platform_label(id), label, "{id}");
        }
        assert_eq!(platform_label("linux"), "Linux");
        assert_eq!(platform_label(""), "Unknown");
        assert_eq!(platform_label("nas1"), "Nas1");
    }

    #[test]
    fn an_accounts_heading_is_the_name_the_owner_gave_it_and_its_email_the_line_under() {
        // The four cases view-model.mjs `accountName` decides, plus the fallback.
        let named = account_name("me@x", "", "Work", "Claude", "Account identity unavailable");
        assert_eq!(named, ("Work".into(), "me@x".into()));
        let repeated_email =
            account_name("me@x", "", "ME@X", "Claude", "Account identity unavailable");
        assert_eq!(repeated_email, ("me@x".into(), String::new()));
        let provider_name = account_name(
            "me@x",
            "",
            "claude",
            "Claude",
            "Account identity unavailable",
        );
        assert_eq!(provider_name, ("me@x".into(), String::new()));
        let owner = account_name("", "typed@x", "", "Claude", "Account identity unavailable");
        assert_eq!(owner, ("typed@x".into(), String::new()));
        assert_eq!(
            account_name("", "", "", "Claude", "Account identity unavailable"),
            ("Account identity unavailable".into(), String::new())
        );
    }

    #[test]
    fn claude_sign_ins_name_only_the_computers_that_need_one() {
        assert_eq!(claude_sign_in_needed(&[]), "");
        assert_eq!(claude_sign_in_needed(&["mac"]), "Mac");
        assert_eq!(claude_sign_in_needed(&["windows"]), "Windows");
        assert_eq!(
            claude_sign_in_needed(&["windows", "mac"]),
            "Mac and Windows"
        );
        assert_eq!(claude_sign_in_needed(&["linux"]), "");
    }

    #[test]
    fn update_totals_prefer_the_jobs_own_count_and_never_a_zero() {
        assert_eq!(update_total(Some(24.0), 3, 12), 24.0);
        assert_eq!(update_total(None, 3, 12), 36.0);
        assert_eq!(
            update_total(Some(0.0), 2, 12),
            24.0,
            "a zero count is no count"
        );
        assert_eq!(update_total(Some(f64::NAN), 2, 12), 24.0);
        assert_eq!(update_total(Some(-4.0), 1, 12), 12.0);
    }

    #[test]
    fn a_failed_row_names_the_catalog_pending_reason_only() {
        assert!(is_catalog_pending("failed", "app not registered yet"));
        assert!(is_catalog_pending(
            "restart_failed",
            "The app is not registered yet."
        ));
        assert!(!is_catalog_pending("failed", "disk full"));
        assert!(!is_catalog_pending("done", "app not registered yet"));
        assert!(!is_catalog_pending("", ""));
    }

    #[test]
    fn runs_carry_their_own_text_emphasis_and_tone() {
        assert_eq!(
            run("62,500 credits remaining", true, "warn"),
            Run {
                text: "62,500 credits remaining".into(),
                strong: true,
                tone: "warn".into()
            }
        );
        assert!(!run(7.to_string(), false, "").strong);
    }

    #[test]
    fn every_word_is_the_view_models_own() {
        // `view-model.mjs` owns this vocabulary; the page crate is a copy of it until steps 7-15 delete the module,
        // so the copy is pinned to the owner's own source at compile time.
        const PAGE: &str = include_str!("../../public/view-model.mjs");
        for word in [
            "just now",
            " ago",
            "'Live'",
            "'Cached'",
            "'Sign-in needed'",
            "'Refresh failed'",
            "Unavailable",
            "Unknown",
            "Linux",
            "not registered yet",
            "UPDATE_APPS_PER_HOST = 12",
        ] {
            assert!(PAGE.contains(word), "not in view-model.mjs: {word}");
        }
    }
}
