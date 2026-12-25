//! What a refused credential is called, and the one sentence each word shows.

/// The words a refused credential can carry, in the order a row may meet them.
pub const REFUSED_CREDENTIAL_WORDS: [&str; 5] = [
    "settings_key",
    "opencode_key",
    "omp_key",
    "environment_key",
    "sign_in",
];

/// The sentence a refused credential's word shows, or None for a word not on the list.
pub fn refusal_sentence(word: &str) -> Option<&'static str> {
    match word {
        "settings_key" => Some("The provider no longer accepts this key; replace it in Settings."),
        "opencode_key" => {
            Some("The provider no longer accepts the key saved in OpenCode; replace it there.")
        }
        "omp_key" => Some("The provider no longer accepts the key saved in OMP; replace it there."),
        "environment_key" => {
            Some("The provider no longer accepts the key set in the environment; replace it there.")
        }
        "sign_in" => Some("Sign in again on the configured source to refresh usage."),
        _ => None,
    }
}

/// The sentence a refused key's row shows when the provider says that key has expired.
pub fn expired_refusal_sentence(word: &str) -> Option<&'static str> {
    match word {
        "settings_key" => Some("This key has expired; make a new one and replace it in Settings."),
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

/// The badge a row shows above its sentence, from the word that says what was refused.
pub fn refusal_badge(word: Option<&str>) -> &'static str {
    match word {
        Some("settings_key" | "opencode_key" | "omp_key" | "environment_key") => "New key needed",
        _ => "Sign-in needed",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_word_has_one_sentence_and_every_sentence_fits_the_narrowest_row() {
        assert_eq!(REFUSED_CREDENTIAL_WORDS.len(), 5);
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
            Some("The provider no longer accepts this key; replace it in Settings.")
        );
    }

    #[test]
    fn a_refused_key_is_badged_as_a_key_and_a_real_sign_in_keeps_its_sign_in_badge() {
        for word in ["settings_key", "opencode_key", "omp_key", "environment_key"] {
            assert_eq!(refusal_badge(Some(word)), "New key needed", "{word}");
        }
        assert_eq!(refusal_badge(Some("sign_in")), "Sign-in needed");
        assert_eq!(refusal_badge(None), "Sign-in needed");
        assert_eq!(refusal_badge(Some("key")), "Sign-in needed");
        assert_eq!(refusal_badge(Some("")), "Sign-in needed");
    }

    #[test]
    fn every_key_that_can_expire_says_so_and_where_to_replace_it() {
        for word in ["settings_key", "opencode_key", "omp_key", "environment_key"] {
            let sentence = expired_refusal_sentence(word)
                .unwrap_or_else(|| panic!("{word} has no expired sentence"));
            assert!(
                sentence.starts_with("This key has expired; make a new one and replace it in "),
                "{word}: {sentence}"
            );
            assert!(
                sentence.chars().count() <= 90,
                "{word}: {} characters, over the Windows row's 90: {sentence}",
                sentence.chars().count()
            );
            assert!(sentence.ends_with('.'), "{word}: {sentence}");
        }
        assert_eq!(expired_refusal_sentence("sign_in"), None);
        assert_eq!(expired_refusal_sentence("key"), None);
        assert_eq!(expired_refusal_sentence(""), None);
    }

    #[test]
    fn only_the_providers_own_word_swaps_the_sentence_for_the_expired_one() {
        for word in ["settings_key", "opencode_key", "omp_key", "environment_key"] {
            assert_eq!(
                row_refusal_sentence(word, true),
                expired_refusal_sentence(word),
                "{word}"
            );
            assert_eq!(
                row_refusal_sentence(word, false),
                refusal_sentence(word),
                "{word}"
            );
        }
        assert_eq!(
            row_refusal_sentence("sign_in", true),
            refusal_sentence("sign_in")
        );
        assert_eq!(row_refusal_sentence("", true), refusal_sentence(""));
    }
}
