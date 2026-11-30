//! A row's source column (`public/accounts-view.mjs` `sourceLines`).
//!
//! Two short lines under an account's name: what the credential is, and where it lives. They are read from the
//! server's own words before the provider's default: a pasted console session says so, an account's key says where
//! it is stored and its last four characters, and only a provider with nothing to say falls back to its card's
//! source line (`kinds::account_kind(provider).src`) and the computer the account was read on.
//!
//! Everything here is plain values: the tests below run on the host, and the page passes the same JSON it draws.

use super::kinds::account_kind;
use crate::words;
use serde_json::Value;

/// The text of a JSON field, or `""` where the page's `text()` would say the same.
fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// `hostLabel(account)` in the page: the computer the account was read on, by its own label.
fn host_label(account: &Value) -> String {
    // The page spreads `account?.host ?? account?.platform`: a host that is there wins even when it is empty.
    match account.get("host").and_then(Value::as_str) {
        Some(host) => words::platform_label(host),
        None => words::platform_label(text(account, "platform")),
    }
}

/// The row's source column: two lines, or nothing for a provider the page has no card for.
pub fn source_lines(provider: &str, account: &Value, registry: Option<&Value>) -> Vec<String> {
    let Some(def) = account_kind(provider) else {
        // The page would throw on an unknown provider (`ACCOUNT_KINDS[provider].src`); a row with no source is
        // the quieter answer to the same missing fact.
        return Vec::new();
    };
    if provider == "claude" {
        let platforms: Vec<&str> = account
            .get("capabilities")
            .and_then(|capabilities| capabilities.get("claudePlatforms"))
            .and_then(Value::as_array)
            .map(|platforms| platforms.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let where_it_lives = if platforms.is_empty() {
            host_label(account)
        } else {
            platforms
                .iter()
                .map(|platform| words::platform_label(platform))
                .collect::<Vec<_>>()
                .join(" and ")
        };
        return vec![def.src.to_string(), where_it_lives];
    }
    let pasted = text(account, "source").starts_with("Pasted ");
    if provider == "qwen" {
        return if pasted {
            vec!["Pasted console session".into(), host_label(account)]
        } else {
            vec![def.src.to_string(), "by browser extension".into()]
        };
    }
    if provider == "muse" && pasted {
        return vec!["Pasted portal session".into(), host_label(account)];
    }
    let credential = registry.and_then(|registry| registry.get("credential"));
    let credential_kind = credential.map(|credential| text(credential, "kind"));
    match credential_kind {
        Some("aac-key") => {
            let credential = credential.expect("a credential");
            let last4 = text(credential, "last4");
            let first = if last4.is_empty() {
                "API key".to_string()
            } else {
                format!("API key ending {last4}")
            };
            let stored_on = match credential.get("storedOn").and_then(Value::as_str) {
                Some(stored_on) => stored_on,
                None => match account.get("host").and_then(Value::as_str) {
                    Some(host) => host,
                    None => text(account, "platform"),
                },
            };
            vec![
                first,
                format!("stored on {}", words::platform_label(stored_on)),
            ]
        }
        Some("stored-key") => vec!["Key stored on this computer".into(), host_label(account)],
        Some(kind) if def.kind == "apikey" => {
            // An API-key card whose credential is not the dashboard's own key: the app signed in, or — for
            // OpenCode Go — the discovery entry that stands for stored keys no account names.
            if provider == "opencode-go" && kind == "discover" {
                vec!["Stored keys no account names".into(), host_label(account)]
            } else {
                vec!["Signed in through the app".into(), host_label(account)]
            }
        }
        _ => vec![def.src.to_string(), host_label(account)],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const PAGE: &str = include_str!("../../../public/accounts-view.mjs");

    /// Two lines compared as text: the first is the page's own sentence, the second is the computer's label, which
    /// comes from the registry (`words::platform_label`) — written out here rather than typed again.
    fn pair(first: &str, host: &str) -> Vec<String> {
        vec![first.to_string(), words::platform_label(host)]
    }

    #[test]
    fn the_words_are_the_pages_own() {
        for sentence in [
            "Pasted console session",
            "by browser extension",
            "Pasted portal session",
            "API key ending ",
            "Key stored on this computer",
            "Stored keys no account names",
            "Signed in through the app",
            "stored on ",
        ] {
            assert!(PAGE.contains(sentence), "{sentence}");
        }
    }

    #[test]
    fn a_claude_profile_names_the_computers_it_signs_in_on() {
        let two = json!({ "capabilities": { "claudePlatforms": ["windows", "mac"] } });
        let signed = format!(
            "{} and {}",
            words::platform_label("windows"),
            words::platform_label("mac")
        );
        assert_eq!(
            source_lines("claude", &two, None),
            vec!["Claude desktop profile".to_string(), signed]
        );
        // No platform list: the computer the account was read on.
        assert_eq!(
            source_lines("claude", &json!({ "host": "windows" }), None),
            pair("Claude desktop profile", "windows")
        );
    }

    #[test]
    fn a_pasted_session_says_so_and_the_providers_own_card_says_the_rest() {
        assert_eq!(
            source_lines("qwen", &json!({ "source": "Pasted console session" }), None),
            vec!["Pasted console session".to_string(), "Unknown".to_string()],
            "no host at all is the page's Unknown, not an empty label"
        );
        assert_eq!(
            source_lines("qwen", &json!({}), None),
            vec![
                "Console session".to_string(),
                "by browser extension".to_string()
            ]
        );
        assert_eq!(
            source_lines(
                "muse",
                &json!({ "source": "Pasted portal session", "host": "mac" }),
                None
            ),
            pair("Pasted portal session", "mac")
        );
        // A cursor account with nothing to say: the card's own source line and the computer.
        assert_eq!(
            source_lines("cursor", &json!({ "host": "linux" }), None),
            pair("Cursor desktop app", "linux")
        );
    }

    #[test]
    fn a_dashboards_key_says_its_last_four_and_where_it_is_stored() {
        let registry =
            json!({ "credential": { "kind": "aac-key", "last4": "9f2c", "storedOn": "windows" } });
        assert_eq!(
            source_lines("zai", &json!({}), Some(&registry)),
            vec![
                "API key ending 9f2c".to_string(),
                format!("stored on {}", words::platform_label("windows")),
            ]
        );
        let bare = json!({ "credential": { "kind": "aac-key" } });
        let account = json!({ "host": "mac" });
        assert_eq!(
            source_lines("zai", &account, Some(&bare)),
            vec![
                "API key".to_string(),
                format!("stored on {}", words::platform_label("mac")),
            ]
        );
        let stored = json!({ "credential": { "kind": "stored-key" } });
        assert_eq!(
            source_lines("kimi-code", &account, Some(&stored)),
            pair("Key stored on this computer", "mac")
        );
    }

    #[test]
    fn an_api_key_card_signed_in_elsewhere_says_that_instead() {
        let discover = json!({ "credential": { "kind": "discover" } });
        assert_eq!(
            source_lines("opencode-go", &json!({ "host": "linux" }), Some(&discover)),
            pair("Stored keys no account names", "linux")
        );
        let app = json!({ "credential": { "kind": "app" } });
        assert_eq!(
            source_lines("mistral", &json!({ "host": "mac" }), Some(&app)),
            pair("Signed in through the app", "mac")
        );
        // A card that is not an API key still reads its own source line, whatever the credential says.
        assert_eq!(
            source_lines("cursor", &json!({ "host": "mac" }), Some(&app)),
            pair("Cursor desktop app", "mac")
        );
    }

    #[test]
    fn a_provider_the_page_has_no_card_for_has_no_source() {
        assert!(source_lines("mystery", &json!({}), None).is_empty());
        assert_eq!(
            source_lines("codex", &json!({ "host": "mac" }), None),
            pair("Codex CLI device login", "mac")
        );
    }
}
