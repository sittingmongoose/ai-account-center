//! What a refused credential is called, and the one sentence each word shows.

pub use aac_api::words::{NEW_KEY_BADGE, NextStep, next_step};

/// The words a refused credential can carry, in the order a row may meet them.
pub const REFUSED_CREDENTIAL_WORDS: [&str; 6] = [
    "settings_key",
    "opencode_key",
    "omp_key",
    "environment_key",
    "sign_in",
    "cursor_key",
];

/// The sentence a refused credential's word shows, or None for a word not on the list.
pub fn refusal_sentence(word: &str) -> Option<&'static str> {
    match word {
        "settings_key" => {
            Some("The provider no longer accepts this key; replace it on this account.")
        }
        "opencode_key" => {
            Some("The provider no longer accepts the key saved in OpenCode; replace it there.")
        }
        "omp_key" => Some("The provider no longer accepts the key saved in OMP; replace it there."),
        "environment_key" => {
            Some("The provider no longer accepts the key set in the environment; replace it there.")
        }
        "sign_in" => Some("Sign in again on the configured source to refresh usage."),
        "cursor_key" => {
            Some("The provider no longer accepts the Cursor key; run cursor-key set to replace it.")
        }
        _ => None,
    }
}

/// The sentence a refused key's row shows when the provider says that key has expired.
pub fn expired_refusal_sentence(word: &str) -> Option<&'static str> {
    match word {
        "settings_key" => {
            Some("This key has expired; make a new one and replace it on this account.")
        }
        "opencode_key" => Some("This key has expired; make a new one and replace it in OpenCode."),
        "omp_key" => Some("This key has expired; make a new one and replace it in OMP."),
        "environment_key" => {
            Some("This key has expired; make a new one and replace it in the environment.")
        }
        _ => None,
    }
}

/// The sentence a refused credential's row shows, saying the key has expired when the provider does.
pub fn row_refusal_sentence(word: &str, expired: bool) -> Option<&'static str> {
    if expired && let Some(sentence) = expired_refusal_sentence(word) {
        return Some(sentence);
    }
    refusal_sentence(word)
}

/// The badge a row carries when it says something its status word does not.
pub fn refusal_badge(word: Option<&str>) -> Option<&'static str> {
    match word {
        Some("settings_key" | "opencode_key" | "omp_key" | "environment_key" | "cursor_key") => {
            Some(NEW_KEY_BADGE)
        }
        _ => None,
    }
}

/// The sentence an answer that names its own cause shows, or None when a refusal owns the row.
pub fn answer_sentence(code: &str) -> Option<&'static str> {
    match code {
        "no_browser_cookie" => Some("Connect a browser quota session for the configured account."),
        "choose_team" => Some("Choose a team in the configured browser quota session."),
        "inactive_subscription" => Some("The configured account subscription is inactive."),
        "rate_limited" => {
            Some("Usage refresh is rate limited. The provider cooldown is being respected.")
        }
        "identity_mismatch" | "account_mismatch" => {
            Some("The configured source no longer matches this account.")
        }
        "source_changed" => Some("The configured sign-in changed; usage will refresh shortly."),
        "identity_unavailable" => Some("The configured account identity could not be verified."),
        "plan_mismatch" => {
            Some("The configured quota session no longer matches this subscription.")
        }
        "team_mismatch" => Some("The configured quota session no longer matches this team."),
        _ => None,
    }
}

/// Everything a refused credential's row says: the sentence and the badge together, or nothing
/// when the answer names a cause of its own and the row shows that instead.
fn refusal_row(
    answer: Option<&str>,
    credential: Option<&str>,
    expired: bool,
) -> Option<(&'static str, Option<&'static str>)> {
    if answer.is_some_and(|answer| answer_sentence(answer).is_some()) {
        return None;
    }
    if answer != Some("needs_sign_in") && credential.is_none() {
        return None;
    }
    let word = credential.unwrap_or("sign_in");
    let sentence = row_refusal_sentence(word, expired).or_else(|| refusal_sentence("sign_in"))?;
    Some((sentence, refusal_badge(credential)))
}

/// One answer's words for an account's row: what it says, the badge a refused credential carries,
/// and whether the row asks the person to sign in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowWords {
    /// The sentence the row says.
    pub sentence: &'static str,
    /// The badge, only for a refused credential.
    pub badge: Option<&'static str>,
    /// Whether the row asks for a sign-in.
    pub needs_sign_in: bool,
}

/// The answers that ask for a sign-in, whether or not they name a credential.
const SIGN_IN_ANSWERS: [&str; 3] = ["needs_sign_in", "no_browser_cookie", "choose_team"];

/// The words a row shows for an answer: the sentence of a cause it names itself, else the refusal
/// it names. One value, so no caller decides the sentence, the badge or the sign-in apart.
pub fn row_words(
    answer: Option<&str>,
    credential: Option<&str>,
    expired: bool,
) -> Option<RowWords> {
    if let Some(sentence) = answer.and_then(answer_sentence) {
        return Some(RowWords {
            sentence,
            badge: None,
            needs_sign_in: answer.is_some_and(|answer| SIGN_IN_ANSWERS.contains(&answer)),
        });
    }
    let (sentence, badge) = refusal_row(answer, credential, expired)?;
    Some(RowWords {
        sentence,
        badge,
        needs_sign_in: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_word_has_one_sentence_and_every_sentence_fits_the_narrowest_row() {
        assert_eq!(REFUSED_CREDENTIAL_WORDS.len(), 6);
        for word in REFUSED_CREDENTIAL_WORDS {
            let sentence =
                refusal_sentence(word).unwrap_or_else(|| panic!("{word} has no sentence"));
            assert!(
                sentence.chars().count() <= 90,
                "{word}: {} characters, over the Windows row's 90: {sentence}",
                sentence.chars().count()
            );
            assert!(sentence.ends_with('.'), "{word}: {sentence}");
        }
        assert_eq!(refusal_sentence("key"), None);
        assert_eq!(refusal_sentence(""), None);
        assert_eq!(
            refusal_sentence("settings_key"),
            Some("The provider no longer accepts this key; replace it on this account.")
        );
    }

    #[test]
    fn a_refused_key_carries_a_badge_of_its_own_and_a_real_sign_in_carries_none() {
        for word in [
            "settings_key",
            "opencode_key",
            "omp_key",
            "environment_key",
            "cursor_key",
        ] {
            assert_eq!(refusal_badge(Some(word)), Some("New key needed"), "{word}");
        }
        assert_eq!(refusal_badge(Some("sign_in")), None);
        assert_eq!(refusal_badge(None), None);
        assert_eq!(refusal_badge(Some("key")), None);
        assert_eq!(refusal_badge(Some("")), None);
    }

    #[test]
    fn every_key_that_can_expire_says_so_and_where_to_replace_it() {
        for word in ["settings_key", "opencode_key", "omp_key", "environment_key"] {
            let sentence = expired_refusal_sentence(word)
                .unwrap_or_else(|| panic!("{word} has no expired sentence"));
            assert!(
                sentence.starts_with("This key has expired; make a new one and replace it "),
                "{word}: {sentence}"
            );
            assert!(sentence.ends_with('.'), "{word}: {sentence}");
            assert!(
                sentence.chars().count() <= 90,
                "{word}: {} characters, over the Windows row's 90: {sentence}",
                sentence.chars().count()
            );
        }
        assert_eq!(expired_refusal_sentence("sign_in"), None);
        assert_eq!(expired_refusal_sentence("cursor_key"), None);
        assert_eq!(expired_refusal_sentence("key"), None);
        assert_eq!(expired_refusal_sentence(""), None);
    }

    #[test]
    fn only_the_providers_own_word_swaps_the_sentence_for_the_expired_one() {
        let cases = [
            (
                "settings_key",
                "This key has expired; make a new one and replace it on this account.",
                "The provider no longer accepts this key; replace it on this account.",
            ),
            (
                "opencode_key",
                "This key has expired; make a new one and replace it in OpenCode.",
                "The provider no longer accepts the key saved in OpenCode; replace it there.",
            ),
            (
                "omp_key",
                "This key has expired; make a new one and replace it in OMP.",
                "The provider no longer accepts the key saved in OMP; replace it there.",
            ),
            (
                "environment_key",
                "This key has expired; make a new one and replace it in the environment.",
                "The provider no longer accepts the key set in the environment; replace it there.",
            ),
        ];
        for (word, expired_sentence, plain) in cases {
            assert_eq!(
                row_refusal_sentence(word, true),
                Some(expired_sentence),
                "an expired {word}"
            );
            assert_eq!(row_refusal_sentence(word, false), Some(plain), "{word}");
        }
        assert_eq!(
            row_refusal_sentence("cursor_key", false),
            Some(
                "The provider no longer accepts the Cursor key; run cursor-key set to replace it."
            ),
            "cursor_key"
        );
        assert_eq!(
            row_refusal_sentence("cursor_key", true),
            Some(
                "The provider no longer accepts the Cursor key; run cursor-key set to replace it."
            ),
            "cursor_key has no expired sentence of its own"
        );
        assert_eq!(
            row_refusal_sentence("sign_in", true),
            Some("Sign in again on the configured source to refresh usage."),
            "a real sign-in has no expired sentence"
        );
        assert_eq!(row_refusal_sentence("", true), None, "no word, no sentence");
    }

    #[test]
    fn a_refused_credential_gets_its_sentence_and_its_badge_together_or_neither() {
        assert_eq!(
            refusal_row(Some("needs_sign_in"), Some("settings_key"), false),
            Some((
                "The provider no longer accepts this key; replace it on this account.",
                Some("New key needed")
            ))
        );
        assert_eq!(
            refusal_row(Some("key_rejected"), Some("cursor_key"), false),
            Some((
                "The provider no longer accepts the Cursor key; run cursor-key set to replace it.",
                Some("New key needed")
            ))
        );
        assert_eq!(
            refusal_row(Some("needs_sign_in"), None, false),
            Some((
                "Sign in again on the configured source to refresh usage.",
                None
            ))
        );
        assert_eq!(
            refusal_row(Some("needs_sign_in"), Some("opencode_key"), true),
            Some((
                "This key has expired; make a new one and replace it in OpenCode.",
                Some("New key needed")
            ))
        );
        for answer in ["no_browser_cookie", "choose_team", "rate_limited"] {
            assert_eq!(
                refusal_row(Some(answer), Some("settings_key"), false),
                None,
                "{answer} names its own cause"
            );
        }
        assert_eq!(
            refusal_row(Some("provider_error"), Some("settings_key"), false),
            refusal_row(None, Some("settings_key"), false),
            "a timeout says nothing about the key, so the refusal stands"
        );
        assert_eq!(
            refusal_row(Some("provider_error"), None, false),
            refusal_row(None, None, false)
        );
    }

    #[test]
    fn the_page_checks_rows_carry_the_words_this_code_writes() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../web-dashboard/tests/browser/checks/fixtures/key-badge-rows.json"
        );
        let text = std::fs::read_to_string(path).expect("the page check's rows");
        let rows: serde_json::Value = serde_json::from_str(&text).expect("the page check's rows");
        for (name, credential) in [
            ("opencode refused key", "opencode_key"),
            ("cursor refused key", "cursor_key"),
            ("opencode signed out", "sign_in"),
            ("cursor signed out", "sign_in"),
        ] {
            let (sentence, badge) = refusal_row(Some("needs_sign_in"), Some(credential), false)
                .expect("a refusal's words");
            let row = &rows["accounts"][name];
            assert_eq!(
                row["message"],
                serde_json::json!(sentence),
                "{name}: the page check's row says the sentence this code makes"
            );
            assert_eq!(
                row["badge"].as_str(),
                badge,
                "{name}: the page check's row carries the badge this code makes"
            );
        }
    }
}
