//! The transport words: how this browser reaches the dashboard, and the sign-in card's network note.
//!
//! `config/words/transport.json` is the one owner of these sentences; the runtime compiles its bytes in and every Rust
//! caller reads them here: the sign-in card's note (`session/words.rs` `transport_note`), the Settings connection line
//! (`accounts/view/panels.rs`) and the trusted-network note (`accounts/view`). They lived in
//! `web-dashboard/public/transport.mjs` until that module was retired; the page no longer asks for them through the
//! `globalThis.aacWasm` seam, so there is no `transportWordsJson` export any more.

use serde_json::Value;
use std::sync::OnceLock;

/// `config/words/transport.json`: the three address labels (`{host}` stands for the address), the trusted-network
/// note, and the five sign-in notes by case.
const TRANSPORT: &str = include_str!("../../../config/words/transport.json");

/// The words, parsed once.
fn words() -> &'static Value {
    static WORDS: OnceLock<Value> = OnceLock::new();
    WORDS.get_or_init(|| {
        serde_json::from_str(TRANSPORT).expect("config/words/transport.json is JSON")
    })
}

fn word(value: &'static Value) -> &'static str {
    value.as_str().unwrap_or_default()
}

/// The address label: `HTTPS to 192.0.2.10`, `This computer, localhost:8080`, `Plain HTTP to NAS1`, or '' for a
/// transport the words do not name. The address is put in as it is, so a host that carries `$&` or `{host}` cannot
/// rewrite the label.
pub fn label(transport: &str, host: &str) -> String {
    match words()["labels"].get(transport).and_then(Value::as_str) {
        Some(label) => label.replacen("{host}", host, 1),
        None => String::new(),
    }
}

/// The note for an address on the trusted local network (Settings shows it beside the trust switch, and the sign-in
/// card when the check says this connection is trusted).
pub fn trusted() -> &'static str {
    word(&words()["trusted"])
}

/// The sign-in card's note for one case: `https`, `loopback`, `untrusted`, `plainTrustOff` or `plain`.
pub fn note(case: &str) -> &'static str {
    word(&words()["notes"][case])
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(!trusted().is_empty());
        for case in notes {
            assert!(!note(case).is_empty(), "{case} has a note");
        }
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
        let trusted = trusted();
        let untrusted = note("untrusted");
        let plain = note("plain");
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

    /// transport-words.test.mjs "every address label is the runtime's, with the address the browser asked for".
    #[test]
    fn every_address_label_carries_the_address_the_browser_asked_for() {
        assert_eq!(label("https", "nas1:8443"), "HTTPS to nas1:8443");
        assert_eq!(
            label("loopback", "localhost:8080"),
            "This computer, localhost:8080"
        );
        assert_eq!(
            label("http", "192.0.2.10:8080"),
            "Plain HTTP to 192.0.2.10:8080"
        );
        assert_eq!(label("carrier-pigeon", "nas1"), "");
        // The address goes in as it is: a host that looks like a pattern is not expanded.
        assert_eq!(label("https", "$&"), "HTTPS to $&");
        assert_eq!(label("https", "{host}"), "HTTPS to {host}");
    }

    /// The words the Rust callers carried as copies before this file became their one source, byte for byte: moving
    /// the callers onto the file changed no sentence.
    #[test]
    fn the_file_holds_the_words_the_callers_showed() {
        assert_eq!(
            note("https"),
            "This address uses HTTPS, so the password is encrypted on its way to the dashboard."
        );
        assert_eq!(
            note("loopback"),
            "You are on the dashboard computer itself, so the password never crosses the network."
        );
        assert_eq!(
            note("untrusted"),
            "This address is not on your trusted local network. Sign-in works, but password changes, keys and tray pairing stay off here."
        );
        assert_eq!(
            note("plainTrustOff"),
            "This address is plain HTTP and local network trust is off, so the password crosses your network unencrypted. Password changes, keys and tray pairing work once trust is turned on from the dashboard computer (Accounts & Settings, Sign-in & connection)."
        );
        assert_eq!(
            note("plain"),
            "This address is plain HTTP, so the password crosses your network unencrypted."
        );
        assert_eq!(
            trusted(),
            "Local network trusted. Passwords, keys and sign-in codes cross your home network without encryption."
        );
    }
}
