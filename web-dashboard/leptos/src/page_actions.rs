//! The action kinds the app frame's native pages may run.
//!
//! `dash.rs` (`act`) and `analytics/feed.rs` define these; the pages may run them and nothing else. They began as the
//! seam between `bridge.js` (which ran the dashboard in the frame's hidden iframe) and the frame; since G5 the
//! frame's own controllers run them and the classic app is retired (`Leptos finish`, step 9). The list used to live
//! twice — here and in `web-dashboard/public/frame-seam.mjs` — so a kind added to the frame and not to the page was
//! silently dropped (the OpenCode Go `remove-wallet` case in `tests/frame-seam.test.mjs`). It is one list now: the
//! page reads it through the `globalThis.aacWasm` seam.

use wasm_bindgen::prelude::*;

/// Every kind a page may run, in the order the seam has always listed them. `analytics-` kinds belong to the
/// Analytics controller, the rest to the dashboard's.
pub const PAGE_ACTIONS: &[&str] = &[
    "details",
    "details-closed",
    "launch",
    "accounts-show",
    "accounts-tray",
    "account-show",
    "account-tray",
    "account-rename",
    "add",
    "add-key",
    "replace-key",
    "paste-session",
    "remove-wallet",
    "web-session-region",
    "web-session-pick",
    "signin-again",
    "signin",
    "session-signin",
    "recheck",
    "flow-submit",
    "flow-cancel",
    "flow-done",
    "flow-retry",
    "flow-copy",
    "flow-open-url",
    "flow-open-app",
    "flow-recheck",
    "claude-host",
    "claude-open",
    "remove",
    "refuse",
    "line-cancel",
    "remove-commit",
    "restore",
    "restore-commit",
    "purge",
    "others-out",
    "network-off",
    "network-on",
    "session-lifetime",
    "time-zone",
    "cleanup-auto",
    "cleanup-now",
    "logsource-add",
    "logsource-remove",
    "pw-toggle",
    "pw-typing",
    "pw-submit",
    "device-revoke",
    "devices-revoke-all",
    "refresh-interval",
    "update-cancel",
    "update-retry",
    "install-app",
    "analytics-range",
    "analytics-custom",
    "analytics-provider",
    "analytics-split",
    "analytics-cache",
    "analytics-donut",
    "analytics-cbm-sort",
    "analytics-donut-open",
    "analytics-heat",
    "analytics-focus",
    "analytics-compare",
    "analytics-group",
    "analytics-layout",
];

/// The frame's own commands (`frame.rs`: Refresh and Update apps). A page never runs these through `act`, so they
/// are not in `PAGE_ACTIONS`; the header's two buttons are the only callers.
pub const FRAME_COMMANDS: &[&str] = &["refresh", "update-apps"];

/// The frame's commands as a JSON array.
#[wasm_bindgen(js_name = frameCommandsJson)]
pub fn frame_commands_json() -> String {
    quoted(FRAME_COMMANDS)
}

/// The list as a JSON array, for `frame-dashboard.mjs` to read inside a memoised function.
#[wasm_bindgen(js_name = pageActionsJson)]
pub fn page_actions_json() -> String {
    quoted(PAGE_ACTIONS)
}

/// A JSON array of the given words; the test below is what keeps it parseable.
fn quoted(words: &[&str]) -> String {
    let rows: Vec<String> = words.iter().map(|word| format!("\"{word}\"")).collect();
    format!("[{}]", rows.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_appears_once_and_the_frame_never_takes_them_back() {
        let mut sorted = PAGE_ACTIONS.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), PAGE_ACTIONS.len(), "a kind is listed twice");
        assert_eq!(PAGE_ACTIONS.len(), 67);
        for kind in [
            "details",
            "remove-wallet",
            "install-app",
            "pw-typing",
            "analytics-layout",
        ] {
            assert!(PAGE_ACTIONS.contains(&kind), "{kind} is a page action");
        }
        // The frame's own commands and the sign-in kinds are never page actions.
        for kind in [
            "navigate",
            "theme",
            "refresh",
            "update-apps",
            "logout",
            "auth-recheck",
            "analytics-refresh",
            "login",
            "setup",
            "login-overlay",
            "content-rect",
            "overlay-open",
        ] {
            assert!(!PAGE_ACTIONS.contains(&kind), "{kind} is not a page action");
        }
        assert!(
            PAGE_ACTIONS
                .iter()
                .filter(|kind| kind.starts_with("analytics-"))
                .count()
                == 13,
            "the Analytics controls"
        );
        // The frame's own commands are not page actions, and a page cannot reach them through `act`.
        assert_eq!(FRAME_COMMANDS, ["refresh", "update-apps"]);
        for command in FRAME_COMMANDS {
            assert!(
                !PAGE_ACTIONS.contains(command),
                "{command} is the frame's own"
            );
        }
        assert_eq!(frame_commands_json(), r#"["refresh","update-apps"]"#);
    }
}
