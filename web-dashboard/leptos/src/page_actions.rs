use wasm_bindgen::prelude::*;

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
    "codex-pin-pick",
    "codex-pin-refresh",
    "signin-again",
    "signin-there",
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

pub const FRAME_COMMANDS: &[&str] = &["refresh", "update-apps"];

#[wasm_bindgen(js_name = frameCommandsJson)]
pub fn frame_commands_json() -> String {
    quoted(FRAME_COMMANDS)
}

#[wasm_bindgen(js_name = pageActionsJson)]
pub fn page_actions_json() -> String {
    quoted(PAGE_ACTIONS)
}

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
        assert_eq!(PAGE_ACTIONS.len(), 70);
        for kind in [
            "details",
            "remove-wallet",
            "install-app",
            "pw-typing",
            "analytics-layout",
        ] {
            assert!(PAGE_ACTIONS.contains(&kind), "{kind} is a page action");
        }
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
