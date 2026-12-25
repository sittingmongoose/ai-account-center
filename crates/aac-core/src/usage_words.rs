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
        "settings_key" => {
            Some("The provider no longer accepts this key; add a new key in Settings.")
        }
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
            Some("The provider no longer accepts this key; add a new key in Settings.")
        );
    }
}
