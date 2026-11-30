//! The words the "Open in Claude desktop" row shows: the progress line and the four sentences it can end on.
//!
//! They lived in `web-dashboard/public/claude-open.mjs` until wave 2 ("words") of `PORT-PLAN-public-js.md` moved them
//! here, the same way the transport words and the page tables moved: the file is the one owner
//! (`config/words/claude-open.json`), the runtime carries its bytes, and the page asks for them through the
//! `globalThis.aacWasm` seam inside a memoised function (rule A1 of `readonly/PORT-SEAM-DESIGN.md`).
//!
//! The row's own logic — which case it is, and whether a reported message replaces a sentence — stays in the page
//! module: it decides, it does not speak.

use wasm_bindgen::prelude::*;

/// `config/words/claude-open.json`: the platform names, the ` on {platform}` suffix, the progress templates and the
/// sentences by state.
const CLAUDE_OPEN: &str = include_str!("../../../config/words/claude-open.json");

/// The words, byte for byte the file above, for `claude-open.mjs` to parse inside a memoised function.
#[wasm_bindgen(js_name = claudeOpenWordsJson)]
pub fn claude_open_words_json() -> String {
    CLAUDE_OPEN.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn words() -> Value {
        serde_json::from_str(CLAUDE_OPEN).expect("the claude-open words are JSON")
    }

    fn keys(value: &Value) -> Vec<&str> {
        let mut keys: Vec<&str> = value
            .as_object()
            .expect("an object")
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        keys
    }

    #[test]
    fn every_state_the_row_can_show_has_its_word() {
        let words = words();
        assert_eq!(keys(&words["platforms"]), ["mac", "windows"]);
        assert_eq!(
            keys(&words["progress"]),
            ["checking", "copying", "copyingUnknown", "opened", "opening"]
        );
        assert_eq!(
            keys(&words["sentences"]),
            ["blocked_uncertain", "failed", "lost", "timeout"]
        );
    }

    #[test]
    fn the_count_and_the_platform_are_the_page_side_placeholders() {
        let words = words();
        let copying = words["progress"]["copying"].as_str().expect("copying");
        assert!(
            copying.contains("{done}") && copying.contains("{total}"),
            "{copying}"
        );
        assert_eq!(
            copying.matches('{').count(),
            2,
            "two placeholders: {copying}"
        );
        let on_platform = words["onPlatform"].as_str().expect("onPlatform");
        assert!(on_platform.contains("{platform}"), "{on_platform}");
        // The suffix is what joins the label to the progress line, so it starts with the space.
        assert!(on_platform.starts_with(' '), "{on_platform}");
    }

    #[test]
    fn every_sentence_is_one_plain_sentence_and_none_is_blank() {
        let words = words();
        for (state, sentence) in words["sentences"].as_object().expect("sentences") {
            let sentence = sentence.as_str().expect("a sentence");
            assert!(!sentence.is_empty(), "{state} is not blank");
            assert!(
                !sentence.contains('\n'),
                "{state} does not wrap: {sentence}"
            );
            assert!(
                sentence.ends_with('.'),
                "{state} is a sentence and ends with a full stop: {sentence}"
            );
        }
    }

    #[test]
    fn the_export_is_the_file_itself() {
        assert_eq!(claude_open_words_json(), CLAUDE_OPEN);
        assert_eq!(words()["platforms"]["windows"], "Windows");
    }
}
