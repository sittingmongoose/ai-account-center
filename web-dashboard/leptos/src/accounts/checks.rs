//! The local checks the page runs before it sends anything (`public/account-actions.mjs`, the "local checks" block).
//!
//! Every one of these is the server's rule, said in the page's own words: a profile name the CLI would accept, a
//! Claude profile id, the account email a new profile will sign in as, an API key, a pasted web-session Cookie
//! header, an account's display name and email, and the password-change form. Each returns `None` when the value is
//! acceptable, or the exact sentence the page shows, so a check is a refusal and never a silent rewrite.
//!
//! They take plain values (never the browser), which is what lets the tests below hold the JavaScript's own cases.

/// `account-actions.mjs` `profileNameProblem`: the CLI's own rule — letters, digits, `-` and `_`, starting with a
/// letter or digit — with Antigravity's stricter 48-character lowercase form and Codex's two reserved words.
pub fn profile_name_problem(name: &str, taken: &[&str], provider: &str) -> Option<String> {
    let value = name.trim();
    if value.is_empty() {
        return Some("Name the profile first.".into());
    }
    if provider == "antigravity" {
        if !lower_words(value, 1, 48, true) {
            return Some(
                "Use up to 48 lowercase letters, digits, - or _, starting with a letter.".into(),
            );
        }
    } else {
        if value == "default" || value == "current" {
            return Some(format!("{value} is a reserved profile name."));
        }
        if !lower_words(value, 1, 64, false) {
            return Some(
                "Use up to 64 lowercase letters, digits, - or _, starting with a letter or digit."
                    .into(),
            );
        }
    }
    if taken
        .iter()
        .any(|other| other.to_lowercase() == value.to_lowercase())
    {
        return Some(format!("{value} is already a profile name."));
    }
    None
}

/// `account-actions.mjs` `claudeIdProblem`: the server's `^[a-z][a-z0-9-]{1,31}$`.
pub fn claude_id_problem(id: &str, taken: &[&str]) -> Option<String> {
    let value = id.trim();
    if value.is_empty() {
        return Some("Name the profile first.".into());
    }
    if !lower_words(value, 2, 32, true) || value.contains('_') {
        return Some("Use 2 to 32 lowercase letters, digits or -, starting with a letter.".into());
    }
    if taken.contains(&value) {
        return Some(format!("{value} is already a Claude profile."));
    }
    None
}

/// `account-actions.mjs` `claudeEmailProblem`: the account a new Claude profile will sign in as.
pub fn claude_email_problem(value: &str) -> Option<String> {
    let email = value.trim();
    if email.is_empty() {
        return Some("Enter the account email first.".into());
    }
    if email.chars().count() > 254 || !email_shaped(email) {
        return Some("That is not an account email.".into());
    }
    None
}

/// `account-actions.mjs` `keyProblem`: 8 to 512 printable ASCII characters, no whitespace. The key is never echoed
/// (no message contains it).
pub fn key_problem(key: &str) -> Option<String> {
    if key.is_empty() {
        return Some("Paste the key first.".into());
    }
    if key.chars().any(char::is_whitespace) {
        return Some("The key has a space or line break in it. Paste it again.".into());
    }
    if !key.chars().all(|c| ('\u{21}'..='\u{7e}').contains(&c)) {
        return Some("The key has a character a key cannot contain. Paste it again.".into());
    }
    if key.chars().count() < 8 {
        return Some("That is too short to be a key.".into());
    }
    if key.chars().count() > 512 {
        return Some("That is too long to be a key.".into());
    }
    None
}

/// `account-actions.mjs` `webSessionProblem`: a pasted Cookie header, checked against the surface it is for and never
/// echoed. `surface` is `muse`, `opencode-wallet` or `qwen`; any other surface only gets the general checks.
pub fn web_session_problem(raw: &str, surface: &str) -> Option<String> {
    let value = raw.trim();
    if value.is_empty() {
        return Some("Paste the Cookie header first.".into());
    }
    if value.chars().count() > 32_768 {
        return Some("That pasted session is larger than allowed.".into());
    }
    if value.chars().any(|c| c == '\0' || c == '\r' || c == '\n') {
        return Some(
            "The pasted session has a line break or control character. Paste the Cookie header on one line."
                .into(),
        );
    }
    match surface {
        "muse" => {
            if token_start(value, "dca:") || lowercase_starts(value, "sk-") {
                return Some(
                    "That looks like a CLI or API token, not a dev.meta.ai browser Cookie header."
                        .into(),
                );
            }
            if !cookie_named(value, &["llama_dev_sess", "llm_sess"]) {
                return Some(
                    "Paste the Cookie header from dev.meta.ai containing llama_dev_sess or llm_sess."
                        .into(),
                );
            }
        }
        "opencode-wallet" => {
            if !cookie_named(value, &["auth", "__Host-console_session"]) {
                return Some(
                    "Paste the Cookie header from opencode.ai/console containing auth or __Host-console_session."
                        .into(),
                );
            }
        }
        "qwen" if !value.contains('=') && !value.starts_with('{') => {
            return Some("Paste the Cookie header from the Qwen console (name=value; ...).".into());
        }
        _ => {}
    }
    None
}

/// `account-actions.mjs` `labelProblem`: an account's display name, checked the way the server checks a label (1 to
/// 48 characters, something non-space, no control or format characters).
pub fn label_problem(name: &str) -> Option<String> {
    let value = name.trim();
    if value.is_empty() {
        return Some("Name the account first.".into());
    }
    if value.chars().count() > 48 {
        return Some("Keep it within 48 characters.".into());
    }
    if value.chars().any(forbidden_in_words) {
        return Some("That name has a character a name cannot contain.".into());
    }
    None
}

/// `account-actions.mjs` `emailProblem`: the owner's display email beside a name (one `@`, a dot in the domain with
/// something on both sides, no spaces or control characters, at most 254 characters). Empty clears the email.
pub fn email_problem(email: &str) -> Option<String> {
    let value = email.trim();
    if value.is_empty() {
        return None;
    }
    let shaped = match value.split_once('@') {
        Some((local, domain)) if !local.is_empty() => {
            !domain.contains('@')
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
        }
        _ => false,
    };
    let bad = value
        .chars()
        .any(|c| c.is_whitespace() || forbidden_in_words(c) || c == '\u{a0}' || c == '\u{feff}');
    if !shaped || value.chars().count() > 254 || bad {
        return Some("That email does not look like name@example.com.".into());
    }
    None
}

/// `account-actions.mjs` `suggestName`: the next free `prefix-N`, skipping a name in use.
pub fn suggest_name(prefix: &str, taken: &[&str]) -> String {
    let lower: Vec<String> = taken.iter().map(|name| name.to_lowercase()).collect();
    let start = taken.len() + 1;
    for n in start.max(1)..100 {
        let name = format!("{prefix}-{n}");
        if !lower.contains(&name) {
            return name;
        }
    }
    format!("{prefix}-new")
}

/// `account-actions.mjs` `passwordProblem`: the password-change form, as the field it is about and the sentence to
/// show, or `None`. The length rules are the server's: 8 characters at least, 72 bytes at most (bcrypt's limit).
pub fn password_problem(
    current: &str,
    next: &str,
    confirm: &str,
) -> Option<(&'static str, String)> {
    if current.is_empty() {
        return Some(("cur", "Enter your current password.".into()));
    }
    if next.chars().count() < 8 {
        return Some(("new", "Use at least 8 characters.".into()));
    }
    if next.len() > 72 {
        return Some((
            "new",
            "Keep it within 72 bytes; bcrypt ignores the rest.".into(),
        ));
    }
    if next == current {
        return Some((
            "new",
            "Choose a password different from the current one.".into(),
        ));
    }
    if confirm != next {
        return Some(("conf", "Doesn't match the new password.".into()));
    }
    None
}

/// A profile id or name of lowercase letters, digits, `-` and `_`: `min` to `max` of them, starting with a letter
/// (`letter_first`) or a letter/digit.
fn lower_words(value: &str, min: usize, max: usize, letter_first: bool) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    let first_ok = if letter_first {
        first.is_ascii_lowercase()
    } else {
        first.is_ascii_lowercase() || first.is_ascii_digit()
    };
    first_ok
        && (min..=max).contains(&value.chars().count())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// `/\s@/`-free `name@domain.tld` shape (`account-actions.mjs` `claudeEmailProblem`'s expression).
fn email_shaped(value: &str) -> bool {
    let mut parts = value.splitn(2, '@');
    let (Some(local), Some(domain)) = (parts.next(), parts.next()) else {
        return false;
    };
    !local.is_empty()
        && !local.contains(char::is_whitespace)
        && !domain.is_empty()
        && !domain.contains(char::is_whitespace)
        && !domain.contains('@')
        && match domain.rfind('.') {
            Some(dot) => dot > 0 && dot + 1 < domain.chars().count(),
            None => false,
        }
}

/// The control, format, line- and paragraph-separator characters the page's classes refuse — `\p{Cc}`, `\p{Cf}`,
/// `\p{Zl}` and `\p{Zp}`, the last three spelled out because std has no Unicode general-category table.
fn forbidden_in_words(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{00ad}'
                | '\u{0600}'..='\u{0605}'
                | '\u{061c}'
                | '\u{06dd}'
                | '\u{070f}'
                | '\u{0890}'..='\u{0891}'
                | '\u{08e2}'
                | '\u{180e}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{2029}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{2064}'
                | '\u{2066}'..='\u{206f}'
                | '\u{feff}'
                | '\u{fff9}'..='\u{fffb}'
                | '\u{110bd}'
                | '\u{110cd}'
                | '\u{13430}'..='\u{1343f}'
                | '\u{1bca0}'..='\u{1bca3}'
                | '\u{1d173}'..='\u{1d17a}'
                | '\u{e0001}'
                | '\u{e0020}'..='\u{e007f}'
        )
}

/// `/(?:^|[;=\s])dca:/i` without the regex crate: the token at the start or after a separator.
fn token_start(value: &str, token: &str) -> bool {
    let lower = value.to_lowercase();
    let token = token.to_lowercase();
    let mut from = 0;
    while let Some(at) = lower[from..].find(&token) {
        let start = from + at;
        let before = lower[..start].chars().next_back();
        if before.is_none_or(|c| c == ';' || c == '=' || c.is_whitespace()) {
            return true;
        }
        from = start + token.len();
    }
    false
}

/// `value.startsWith(token)` without case sensitivity.
fn lowercase_starts(value: &str, token: &str) -> bool {
    value.to_lowercase().starts_with(&token.to_lowercase())
}

/// `/(?:^|;\s*)(?:a|b)=/i`: one of the named cookies is present — at the start, or after a `;` with only
/// whitespace between it and the name (the page's own expression).
fn cookie_named(value: &str, names: &[&str]) -> bool {
    let lower = value.to_lowercase();
    for name in names {
        let needle = format!("{}=", name.to_lowercase());
        let mut from = 0;
        while let Some(at) = lower[from..].find(&needle) {
            let start = from + at;
            let head = &lower[..start];
            let after_semicolon = head
                .rfind(';')
                .is_some_and(|semi| head[semi + 1..].chars().all(char::is_whitespace));
            if head.is_empty() || after_semicolon {
                return true;
            }
            from = start + needle.len();
        }
    }
    false
}

/// `auth-view.mjs` `strength`: the change-password strength hint, one keystroke's worth.
pub fn strength(password: &str) -> serde_json::Value {
    use serde_json::json;
    let pw = password;
    if pw.is_empty() {
        return json!({ "lv": 0, "pct": 0, "word": "",
                       "hint": "At least 8 characters. Longer is stronger." });
    }
    let length = pw.chars().count();
    let kinds = [
        pw.chars().any(|c| c.is_ascii_lowercase()),
        pw.chars().any(|c| c.is_ascii_uppercase()),
        pw.chars().any(|c| c.is_ascii_digit()),
        pw.chars().any(|c| !c.is_ascii_alphanumeric()),
    ]
    .iter()
    .filter(|kind| **kind)
    .count();
    let plain = {
        let mut chars = pw.chars();
        let repeated = chars.next().is_some_and(|first| chars.all(|c| c == first));
        let lower = pw.to_lowercase();
        repeated
            || ["password", "12345678", "qwerty", "letmein", "admin"]
                .iter()
                .any(|word| lower.starts_with(word))
    };
    if length < 8 {
        let short = 8 - length;
        return json!({ "lv": 1, "pct": 14 + length * 2, "word": "Too short",
                       "hint": format!("{short} more character{} needed", if short == 1 { "" } else { "s" }) });
    }
    if pw.len() > 72 {
        return json!({ "lv": 1, "pct": 100, "word": "Too long", "hint": "Keep it within 72 bytes" });
    }
    if plain {
        return json!({ "lv": 2, "pct": 30, "word": "Weak", "hint": "Easy to guess; avoid common words" });
    }
    let score = (if length >= 20 {
        3.0
    } else if length >= 14 {
        2.0
    } else if length >= 10 {
        1.0
    } else {
        0.0
    }) + if kinds >= 3 { 1.0 } else { 0.0 }
        + if kinds >= 2 { 0.5 } else { 0.0 };
    if score >= 3.0 {
        return json!({ "lv": 5, "pct": 100, "word": "Strong",
                       "hint": format!("{length} characters, {kinds} kind{}", if kinds == 1 { "" } else { "s" }) });
    }
    if score >= 2.0 {
        return json!({ "lv": 4, "pct": 80, "word": "Good",
                       "hint": format!("{length} characters; 14 or more is stronger") });
    }
    if score >= 1.0 {
        return json!({ "lv": 3, "pct": 58, "word": "Fair", "hint": "Add length: a few words with dashes works well" });
    }
    json!({ "lv": 2, "pct": 36, "word": "Weak", "hint": "Add length or mix letters, digits and symbols" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_names_follow_the_clis_rule_and_the_two_reserved_words() {
        // account-actions.test.mjs:111-114 and :178-184.
        assert_eq!(
            profile_name_problem("", &[], "codex").as_deref(),
            Some("Name the profile first.")
        );
        assert!(
            profile_name_problem("bad name", &[], "codex")
                .unwrap()
                .contains("letters, digits")
        );
        assert!(
            profile_name_problem("codex-1", &["codex-1"], "codex")
                .unwrap()
                .contains("already a profile name")
        );
        assert_eq!(profile_name_problem("codex-2", &["codex-1"], "codex"), None);
        assert_eq!(profile_name_problem("9lives", &[], "codex"), None);
        assert!(profile_name_problem("9lives", &[], "antigravity").is_some());
        for name in ["Work-2", "default", "current", &"a".repeat(65)] {
            assert!(profile_name_problem(name, &[], "codex").is_some(), "{name}");
        }
        assert_eq!(profile_name_problem(&"a".repeat(64), &[], "codex"), None);
        assert_eq!(
            profile_name_problem(&"a".repeat(48), &[], "antigravity"),
            None
        );
        assert!(profile_name_problem(&"a".repeat(49), &[], "antigravity").is_some());
        assert_eq!(
            profile_name_problem("default", &[], "antigravity"),
            None,
            "the reserved words are Codex's"
        );
        assert_eq!(
            profile_name_problem("  spaced  ", &[], "codex").as_deref(),
            None,
            "the value is trimmed first"
        );
    }

    #[test]
    fn claude_profile_ids_are_two_to_thirty_two_lowercase() {
        assert!(
            claude_id_problem("Party", &[])
                .unwrap()
                .contains("lowercase")
        );
        assert_eq!(claude_id_problem("party", &[]), None);
        assert!(
            claude_id_problem("party", &["party"])
                .unwrap()
                .contains("already a Claude profile")
        );
        assert!(
            claude_id_problem("p", &[]).is_some(),
            "one character is short"
        );
        assert_eq!(
            claude_id_problem(&format!("a{}", "b".repeat(31)), &[]),
            None
        );
        assert!(claude_id_problem(&format!("a{}", "b".repeat(32)), &[]).is_some());
        assert!(claude_id_problem("has_underscore", &[]).is_some());
    }

    #[test]
    fn keys_are_eight_to_five_hundred_and_twelve_printable_characters() {
        assert_eq!(key_problem("k-12345678"), None);
        assert!(key_problem("has space here").unwrap().contains("space"));
        assert!(key_problem("short").unwrap().contains("too short"));
        assert!(key_problem(&"x".repeat(513)).unwrap().contains("too long"));
        assert!(key_problem("ключ-12345678").unwrap().contains("character"));
        assert_eq!(key_problem(&"x".repeat(512)), None);
        assert_eq!(key_problem(""), Some("Paste the key first.".to_string()));
    }

    #[test]
    fn a_pasted_session_is_checked_against_its_surface_and_never_echoed() {
        let muse = "llama_dev_sess=abc; llm_sess=def";
        assert_eq!(web_session_problem(muse, "muse"), None);
        assert!(
            web_session_problem("dca:token", "muse")
                .unwrap()
                .contains("CLI or API token")
        );
        assert!(
            web_session_problem("sk-abc", "muse")
                .unwrap()
                .contains("CLI or API token")
        );
        assert!(
            web_session_problem("other=1", "muse")
                .unwrap()
                .contains("llama_dev_sess")
        );
        assert_eq!(web_session_problem("auth=xyz", "opencode-wallet"), None);
        assert!(
            web_session_problem("other=1", "opencode-wallet")
                .unwrap()
                .contains("__Host-console_session")
        );
        assert_eq!(web_session_problem("a=b", "qwen"), None);
        assert!(!web_session_problem("justtext", "qwen").unwrap().is_empty());
        assert!(
            web_session_problem("one\ntwo", "muse")
                .unwrap()
                .contains("line break")
        );
        assert!(web_session_problem("", "muse").unwrap().contains("Paste"));
        let long = format!("llama_dev_sess={}", "x".repeat(32_768));
        assert!(
            web_session_problem(&long, "muse")
                .unwrap()
                .contains("larger than allowed")
        );
        // `/(?:^|;\s*)(name)=/` is not "anywhere": a value after a `=` is not a cookie header line.
        assert!(web_session_problem("other=llama_dev_sess=1", "muse").is_some());
        assert!(web_session_problem("auth=written-in-a-book", "opencode-wallet").is_none());
        // Nothing in a message is the pasted value.
        for (raw, surface) in [("sk-secret-value", "muse"), ("dca:secret", "muse")] {
            let message = web_session_problem(raw, surface).expect("a refusal");
            assert!(!message.contains("secret"), "{message}");
        }
    }

    #[test]
    fn account_names_and_emails_are_checked_the_way_the_server_checks_them() {
        assert_eq!(label_problem("Work"), None);
        assert_eq!(label_problem(&"x".repeat(48)), None);
        assert_eq!(
            label_problem(""),
            Some("Name the account first.".to_string())
        );
        assert_eq!(
            label_problem("   "),
            Some("Name the account first.".to_string())
        );
        assert_eq!(
            label_problem(&"x".repeat(49)),
            Some("Keep it within 48 characters.".to_string())
        );
        assert_eq!(
            label_problem("a\u{8}b"),
            Some("That name has a character a name cannot contain.".to_string())
        );
        // U+0600 is a format character (\p{Cf}), not a control: the class list has to name it.
        assert!(label_problem("a\u{600}b").is_some());
        assert!(email_problem("a\u{600}b@example.com").is_some());
        assert_eq!(email_problem(""), None, "empty clears the email");
        assert_eq!(email_problem("me@example.com"), None);
        assert_eq!(
            email_problem("not-an-email"),
            Some("That email does not look like name@example.com.".to_string())
        );
        assert!(email_problem("@example.com").is_some());
        assert!(email_problem("me@example").is_some());
        assert!(email_problem("me @example.com").is_some());
        assert!(email_problem(&format!("{}@example.com", "x".repeat(250))).is_some());
    }

    #[test]
    fn suggested_names_skip_the_ones_in_use() {
        assert_eq!(suggest_name("codex", &["codex-2", "one"]), "codex-3");
        assert_eq!(suggest_name("codex", &[]), "codex-1");
        assert_eq!(suggest_name("codex", &["CODEX-1", "codex-2"]), "codex-3");
    }

    #[test]
    fn the_password_form_names_the_field_and_the_sentence() {
        assert_eq!(password_problem("a", "abcdefgh", "abcdefgh"), None);
        assert_eq!(
            password_problem("", "abcdefgh", "abcdefgh"),
            Some(("cur", "Enter your current password.".to_string()))
        );
        let long = "x".repeat(73);
        assert_eq!(
            password_problem("a", &long, &long).map(|(f, _)| f),
            Some("new")
        );
        assert_eq!(
            password_problem("same-as-current", "same-as-current", "same-as-current")
                .map(|(f, _)| f),
            Some("new"),
            "the same password is refused, and it is long enough to reach that rule"
        );
        assert_eq!(
            password_problem("a", "a", "a"),
            Some(("new", "Use at least 8 characters.".to_string()))
        );
        assert_eq!(
            password_problem("a", "abcdefgh", "abcdefgi"),
            Some(("conf", "Doesn't match the new password.".to_string()))
        );
        // 72 bytes is the limit, not 72 characters: a four-byte character counts four.
        let long = "\u{1f600}".repeat(19);
        assert!(
            password_problem("a", &long, &long)
                .unwrap()
                .1
                .contains("72 bytes")
        );
    }

    #[test]
    fn every_refusal_is_the_pages_own_sentence() {
        // The messages are copied from `account-actions.mjs`; a retyped word is a channel this test closes. The
        // module is read at compile time, so a sentence the page no longer says fails the page crate's own build.
        const PAGE: &str = include_str!("../../../public/account-actions.mjs");
        for sentence in [
            "Name the profile first.",
            "Use up to 48 lowercase letters, digits, - or _, starting with a letter.",
            "is a reserved profile name.",
            "Use up to 64 lowercase letters, digits, - or _, starting with a letter or digit.",
            "is already a profile name.",
            "Use 2 to 32 lowercase letters, digits or -, starting with a letter.",
            "is already a Claude profile.",
            "Enter the account email first.",
            "That is not an account email.",
            "Paste the key first.",
            "The key has a space or line break in it. Paste it again.",
            "The key has a character a key cannot contain. Paste it again.",
            "That is too short to be a key.",
            "That is too long to be a key.",
            "Paste the Cookie header first.",
            "That pasted session is larger than allowed.",
            "The pasted session has a line break or control character. Paste the Cookie header on one line.",
            "That looks like a CLI or API token, not a dev.meta.ai browser Cookie header.",
            "Paste the Cookie header from dev.meta.ai containing llama_dev_sess or llm_sess.",
            "Paste the Cookie header from opencode.ai/console containing auth or __Host-console_session.",
            "Paste the Cookie header from the Qwen console (name=value; ...).",
            "Name the account first.",
            "Keep it within 48 characters.",
            "That name has a character a name cannot contain.",
            "That email does not look like name@example.com.",
            "Enter your current password.",
            "Use at least 8 characters.",
            "Keep it within 72 bytes; bcrypt ignores the rest.",
            "Choose a password different from the current one.",
            "Doesn't match the new password.",
        ] {
            assert!(
                PAGE.contains(sentence),
                "not in account-actions.mjs: {sentence}"
            );
        }
    }
}
