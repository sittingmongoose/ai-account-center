//! The transport words: how this browser reaches the dashboard, and the sign-in card's network note.
//!
//! These sentences lived in `web-dashboard/public/transport.mjs` until wave 2 ("words") of `PORT-PLAN-public-js.md`
//! moved them here, the same way the page tables moved in wave 1: the file is the one owner
//! (`config/words/transport.json`), the runtime carries its bytes, and the page asks for them through the
//! `globalThis.aacWasm` seam inside a memoised function (rule A1 of `readonly/PORT-SEAM-DESIGN.md`).
//!
//! Which note wins stays in `transport.mjs`: it is a branch over three keys with no words of its own, and a second
//! copy of that branch in the Node stub would be a behaviour the test compares against itself.

use wasm_bindgen::prelude::*;

/// `config/words/transport.json`: the three address labels (`{host}` stands for the address), the trusted-network
/// note, and the five sign-in notes by case.
const TRANSPORT: &str = include_str!("../../../config/words/transport.json");

/// The words, byte for byte the file above, for `transport.mjs` to parse inside a memoised function.
#[wasm_bindgen(js_name = transportWordsJson)]
pub fn transport_words_json() -> String {
    TRANSPORT.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn words() -> Value {
        serde_json::from_str(TRANSPORT).expect("the transport words are JSON")
    }

    #[test]
    fn every_case_the_page_picks_by_has_one_word() {
        let words = words();
        let mut labels: Vec<&str> = words["labels"]
            .as_object()
            .expect("labels")
            .keys()
            .map(String::as_str)
            .collect();
        labels.sort_unstable();
        assert_eq!(labels, ["http", "https", "loopback"]);
        let mut notes: Vec<&str> = words["notes"]
            .as_object()
            .expect("notes")
            .keys()
            .map(String::as_str)
            .collect();
        notes.sort_unstable();
        assert_eq!(
            notes,
            ["https", "loopback", "plain", "plainTrustOff", "untrusted"]
        );
        assert!(!words["trusted"].as_str().expect("trusted").is_empty());
    }

    #[test]
    fn every_label_takes_an_address_and_every_word_is_one_plain_sentence() {
        let words = words();
        for (kind, label) in words["labels"].as_object().expect("labels") {
            let label = label.as_str().expect("a label");
            assert!(
                label.contains("{host}"),
                "{kind} takes the address: {label}"
            );
            assert_eq!(
                label.matches("{host}").count(),
                1,
                "{kind} names the address once"
            );
        }
        let all = words["labels"]
            .as_object()
            .expect("labels")
            .values()
            .chain(words["notes"].as_object().expect("notes").values())
            .chain([&words["trusted"]]);
        for word in all {
            let word = word.as_str().expect("a word");
            assert!(!word.is_empty(), "no blank words");
            assert!(!word.contains('\n'), "no word wraps: {word}");
            assert!(!word.trim().ends_with(' '), "no trailing space: {word}");
        }
    }

    #[test]
    fn each_network_note_says_what_it_is_for() {
        let words = words();
        let trusted = words["trusted"].as_str().expect("trusted");
        let untrusted = words["notes"]["untrusted"].as_str().expect("untrusted");
        let plain = words["notes"]["plain"].as_str().expect("plain");
        // Trust is the trade-off: the words say the traffic is unencrypted, which is what trust accepts.
        assert!(trusted.contains("without encryption"), "{trusted}");
        // Untrusted says what stays off, so nobody looks for a password change that cannot happen.
        assert!(
            untrusted.to_lowercase().contains("password changes"),
            "{untrusted}"
        );
        assert!(untrusted.contains("stay off"), "{untrusted}");
        // Plain HTTP with nothing known is the short warning, not the trusted note.
        assert!(plain.contains("unencrypted"), "{plain}");
        assert_ne!(trusted, plain);
    }

    #[test]
    fn the_export_is_the_file_itself() {
        assert_eq!(transport_words_json(), TRANSPORT);
        assert_eq!(words()["labels"]["https"], "HTTPS to {host}");
    }
}
