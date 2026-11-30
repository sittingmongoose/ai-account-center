//! The refusal words for the server's codes (`public/account-actions.mjs` `errorText`).
//!
//! Every failed request says three things: a short title, one sentence about what happened and whether anything
//! changed, and the server's code. The words are the page's own — never the server's sentence — and each arm below
//! is the sentence `account-actions.mjs` says for that code, filled with the context the caller has: which provider,
//! which operation, which account name, which computer.
//!
//! `error_text` answers for **every** code the page knows: the test module reads `account-actions.mjs` at compile
//! time, takes the codes out of its `errorText` switch, and asserts none of them falls through to the generic
//! fallback. That is what keeps a code added on the server from turning into "Try again." here.

use serde_json::Value;
use std::sync::OnceLock;

/// The provider names the page uses (`account-actions.mjs` `PROVIDER_LABELS`: the registry's labels).
const PROVIDERS: &str = include_str!("../../../../config/tables/providers.json");

/// What a refusal says: the title, the sentence, and the code it came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub title: String,
    pub body: String,
    pub code: String,
}

/// The caller's context, one field per hole in the sentences (`account-actions.mjs` `ctx`).
#[derive(Clone, Copy, Debug, Default)]
pub struct Ctx<'a> {
    /// The provider the request was about (`ctx.provider`).
    pub provider: &'a str,
    /// The operation (`ctx.what`: `replace`, `signin-again`).
    pub what: &'a str,
    /// The name the request typed (`ctx.name`).
    pub name: &'a str,
    /// The computer the request named (`ctx.host`), when the payload does not name one.
    pub host: &'a str,
}

/// What went wrong, as the page receives it (`account-actions.mjs` `error`).
#[derive(Clone, Copy, Debug)]
pub struct Failure<'a> {
    /// The HTTP status, when there was an answer.
    pub status: Option<f64>,
    /// The answer's own object, or a bare error object.
    pub payload: &'a Value,
    /// The request never reached the dashboard.
    pub network: bool,
}

impl<'a> Failure<'a> {
    /// A refusal answer: a status and its object.
    pub fn answered(status: f64, payload: &'a Value) -> Self {
        Failure {
            status: Some(status),
            payload,
            network: false,
        }
    }

    /// No answer at all.
    pub fn unreachable() -> Self {
        Failure {
            status: None,
            payload: &Value::Null,
            network: true,
        }
    }
}

/// `account-actions.mjs` `errorText`: the words for one failure, in the page's own voice.
pub fn error_text(failure: Failure<'_>, ctx: Ctx<'_>) -> Refusal {
    let payload = failure.payload;
    let code = field(payload, "code");
    let provider = ctx.provider;
    let label = provider_label(provider);
    let name = ctx.name;
    let host = host_label(field(payload, "host"), ctx.host);
    let what = ctx.what;
    let t = |title: String, body: String| Refusal {
        title,
        body,
        code: code.to_string(),
    };
    let plain = |title: &str, body: &str| t(title.to_string(), body.to_string());
    let tries = |key: &str| match payload.get(key) {
        Some(Value::Number(n)) => n.as_f64().filter(|n| n.is_finite()),
        _ => None,
    };

    match code {
        // ------------------------------------------------ the session and request guards
        "auth_required" => plain(
            "Signed out",
            "This browser is no longer signed in. Sign in again to continue.",
        ),
        "session_revoked" => plain("Signed out from another browser", "Sign in again to continue."),
        "device_scope" => plain(
            "Not allowed from a tray",
            "This needs a browser session on the dashboard.",
        ),
        "origin_required" => plain(
            "Refused for safety",
            "The request did not come from this dashboard page. Reload the page and try again.",
        ),
        "json_required" | "invalid_json" | "unexpected_query" | "body_too_large" => plain(
            "The request was not understood",
            "Reload the page and try again.",
        ),
        "invalid_body" => plain(
            "That was not accepted",
            "Something in the request was not in the expected form. Check what you typed and try again.",
        ),
        "not_found" => plain(
            "Not on this server",
            "This dashboard does not have that route. It may need an update.",
        ),
        "token_in_query" => plain(
            "Refused for safety",
            "A device token must never be sent in an address.",
        ),
        "internal_error" => plain(
            "Something failed on the dashboard",
            "Nothing was changed. Try again.",
        ),
        // ------------------------------------------------ dashboard sign-in
        "auth_not_configured" => plain(
            "Sign-in is not set up",
            "Set up sign-in on the dashboard computer first.",
        ),
        "managed_by_env" => plain(
            "Managed on the server",
            "The sign-in comes from environment variables on the dashboard computer, so it is changed there.",
        ),
        "weak_password" => {
            if field(payload, "reason") == "too_long" {
                plain(
                    "Password too long",
                    "Keep it within 72 bytes; bcrypt ignores the rest.",
                )
            } else {
                plain("Password too short", "Use at least 8 characters.")
            }
        }
        "same_password" => plain(
            "Same password",
            "Choose a password different from the current one.",
        ),
        "wrong_password" => {
            let left = tries("triesLeft");
            plain(
                "That isn't the current password",
                &match left {
                    None => String::new(),
                    Some(0.0) => "That was the last try before a 15-minute pause.".into(),
                    Some(n) => format!(
                        "{} left before a 15-minute pause.",
                        plural(n as i64, "try", "tries")
                    ),
                },
            )
        }
        "invalid_credentials" => {
            let left = tries("triesLeft");
            plain(
                "Username or password isn't right.",
                &match left {
                    None => String::new(),
                    Some(0.0) => {
                        "That was the last try; the next one pauses sign-in for 15 minutes.".into()
                    }
                    Some(n) => format!(
                        "{} left before sign-in pauses for 15 minutes.",
                        plural(n as i64, "try", "tries")
                    ),
                },
            )
        }
        "rate_limited" => {
            let wait = wait_text(tries("retryAfterSeconds"));
            if provider.is_empty() {
                t(
                    "Paused after too many tries".into(),
                    format!("Try again in {wait}."),
                )
            } else {
                t(
                    format!("{label} was checked a moment ago"),
                    format!("Try again in {wait}."),
                )
            }
        }
        "invalid_hash" => plain(
            "The saved password cannot be checked",
            "Run ai-account-center dashboard auth setup on the dashboard computer to set it again.",
        ),
        "secure_transport_required" => {
            if provider.is_empty() {
                plain(
                    "Needs a trusted connection",
                    "Turn on local network trust on the dashboard computer (Settings, Sign-in & connection), or do this on the dashboard computer itself.",
                )
            } else {
                let command = terminal_command(payload);
                let tail = if command.is_empty() {
                    String::new()
                } else {
                    format!(" Or run on Ubuntu: {command}")
                };
                t(
                    "Needs a trusted connection".into(),
                    format!("Keys and sign-in codes are only sent on a trusted connection. Turn on local network trust on the dashboard computer (Settings, Sign-in & connection), or use the dashboard there.{tail}"),
                )
            }
        }
        "loopback_required" => plain(
            "Turn it on at the dashboard computer",
            "Local network trust can only be turned on from the dashboard computer itself, or in config.yaml.",
        ),
        "write_failed" => plain(
            "Not saved",
            "The change could not be saved safely. Nothing was changed. Try again.",
        ),
        "unknown_device" => plain("Already signed out", "That tray was already signed out."),
        "auth_store_unavailable" => plain(
            "Device list unavailable",
            "The paired-device file could not be read safely. Nothing was changed.",
        ),
        "too_many_devices" => plain(
            "Too many paired trays",
            "Sign out a tray you no longer use first.",
        ),
        "already_configured" => plain(
            "Sign-in is already set up",
            "Sign in with the existing username and password.",
        ),
        "setup_code_required" => plain(
            "Enter the setup code",
            "It has 8 letters and digits, printed in the server's terminal and saved in ~/.ccs/auth/setup-code.",
        ),
        "setup_code_invalid" => plain(
            "That setup code isn't right",
            "It has 8 letters and digits, printed in the server's terminal and saved in ~/.ccs/auth/setup-code.",
        ),
        "invalid_username" => plain(
            "Username not accepted",
            "Start with a letter; use 3 or more letters, numbers, - or _.",
        ),
        // ------------------------------------------------ visibility
        "visibility_unavailable" => plain(
            "Visibility unavailable",
            "The saved choices could not be read safely, so nothing was changed; the last saved choices stay in force. Fix or remove ~/.ccs/account-visibility.json to change them again.",
        ),
        "visibility_write_failed" => plain(
            "Not saved",
            "The visibility choice could not be saved safely. Try again.",
        ),
        // ------------------------------------------------ account lifecycle
        "registry_unavailable" => plain(
            "Account list unavailable",
            "The account list could not be read safely. Nothing was changed.",
        ),
        "invalid_account" => plain(
            "Account not recognised",
            "That account id is not one the dashboard knows. The list is refreshed.",
        ),
        "unknown_account" => plain(
            "Account not found",
            "It may have been removed in another browser. The list is refreshed.",
        ),
        "not_implemented" => t(
            "Not on this server yet".into(),
            format!("{label} cannot do this from the dashboard yet."),
        ),
        "not_configured" => t(
            "Not set up there".into(),
            format!("{label} has no launcher on that computer."),
        ),
        "not_removable" => plain(
            "Cannot be removed here",
            "This account is missing details the dashboard needs to remove it safely.",
        ),
        "single_account_provider" => t(
            "One account only".into(),
            format!("{label} reads one account in this version."),
        ),
        "too_many_accounts" => t(
            "Account limit reached".into(),
            format!("{label} already has the most accounts allowed. Remove one first."),
        ),
        "id_in_use" => t(
            "Name already used".into(),
            format!(
                "{} is already used by another account, or by one in the trash.",
                if name.is_empty() { "That name" } else { name }
            ),
        ),
        "duplicate_key" => plain(
            "Key already saved",
            "That key is already saved for another account. Nothing was stored.",
        ),
        "key_rejected" => t(
            "The provider refused the key".into(),
            if what == "replace" {
                "The old key is still in use.".to_string()
            } else {
                "Nothing was stored.".to_string()
            },
        ),
        "key_store_unavailable" => plain(
            "Key not stored",
            "The key could not be stored safely. Nothing was saved.",
        ),
        "invalid_session" => plain(
            "Session cookie not accepted",
            "Copy the Cookie header from a signed-in browser tab and paste it on one line. Nothing was saved.",
        ),
        "session_rejected" => t(
            format!("{label} rejected that session"),
            "Sign in to the web console in your browser, copy a fresh Cookie header, and try again. Nothing was saved.".into(),
        ),
        "choose_workspace" => plain(
            "Choose an OpenCode workspace",
            "This session belongs to multiple workspaces. Pick one below to save.",
        ),
        "workspace_mismatch" => plain(
            "Workspace not found in that session",
            "Pick a workspace that belongs to the signed-in account. Nothing was saved.",
        ),
        "wallet_not_prepaid" => plain(
            "Not a prepaid Zen wallet",
            "That OpenCode workspace does not have a pay-as-you-go prepaid balance. Nothing was saved.",
        ),
        "choose_team" => plain(
            "Choose a Muse Code team",
            "This session belongs to multiple teams. Pick one below to save.",
        ),
        "team_mismatch" => plain(
            "Team not found in that session",
            "Pick a team that belongs to the signed-in account. Nothing was saved.",
        ),
        "account_mismatch" => plain(
            "Different Muse Code account",
            "That dev.meta.ai session is signed in as a different account. Sign in with the matching account and try again. Nothing was saved.",
        ),
        "plan_mismatch" => plain(
            "Different Muse Code plan",
            "The portal team plan does not match the expected tier. Nothing was saved.",
        ),
        "identity_unavailable" => plain(
            "Account identity missing",
            "dev.meta.ai did not return an account email for that session. Nothing was saved.",
        ),
        "session_store_unavailable" => plain(
            "Session not saved",
            "The session could not be stored safely on the dashboard computer. Nothing was saved.",
        ),
        "provider_unreachable" => t(
            format!("{label} could not be reached"),
            "The session could not be verified right now. Nothing was saved. Try again shortly."
                .into(),
        ),
        "not_aac_owned" => plain(
            "Key belongs to another app",
            "This account reads a key another app saved. Add a key here to manage it from the dashboard.",
        ),
        "use_replace_key" => plain(
            "Use Replace key",
            "This account signs in with a key; replace the key instead.",
        ),
        "account_active" => t(
            "This is the live login".into(),
            if what == "signin-again" {
                "This server still refuses to sign in the live login again. Nothing was changed."
                    .to_string()
            } else {
                "It is the live login on that computer, so it cannot be removed.".to_string()
            },
        ),
        "account_default" => t(
            "This is the default account".into(),
            if provider == "claude" {
                "This is this computer's default Claude profile. It can't be removed here."
                    .to_string()
            } else {
                "Make another account the default first.".to_string()
            },
        ),
        "account_protected" => plain(
            "Protected profile",
            "This is this computer's default Claude profile. It can't be removed here.",
        ),
        "last_account" => t(
            "Last account".into(),
            format!("This is the last {label} account, so it stays."),
        ),
        "activation_running" => plain(
            "Another change is running",
            "Another change to these saved logins is running. Wait for it to finish, then try again.",
        ),
        "signin_running" => plain(
            "A sign-in is running",
            "Wait for the sign-in to finish or cancel it, then try again.",
        ),
        "job_running" => t(
            "A sign-in is already running".into(),
            format!("Finish or cancel the open {label} sign-in first."),
        ),
        "too_many_jobs" => plain(
            "Too many sign-ins running",
            "Finish or cancel one of them first.",
        ),
        "app_running" => plain(
            "The app is open",
            "Quit Claude for this profile on that computer, then try again.",
        ),
        "app_state_unknown" => plain(
            "Could not check the app",
            "Whether Claude is open could not be checked. Nothing was changed. Try again later.",
        ),
        "trash_cross_volume" => t(
            "Trash is on another disk".into(),
            format!("{host} keeps the trash on another disk, so nothing was moved."),
        ),
        "remove_failed" => plain(
            "Not removed",
            "The account could not be removed safely. Nothing was changed.",
        ),
        "restore_pending" => plain(
            "Profile restored",
            "The profile is back. Retry Restore to clear its trash entry.",
        ),
        "restore_failed" => plain(
            "Not restored",
            "The profile could not be put back safely. It stays in the trash.",
        ),
        "purge_incomplete" => {
            let mut parts: Vec<String> = Vec::new();
            for key in ["mac", "windows"] {
                let state = payload
                    .get("hosts")
                    .and_then(|hosts| hosts.get(key))
                    .and_then(Value::as_str);
                match state {
                    Some("deleted") => parts.push(format!("Deleted on {}.", capitalised(key))),
                    Some("unresolved") => {
                        parts.push(format!("Deletion on {} could not be confirmed.", capitalised(key)));
                    }
                    _ => {}
                }
            }
            parts.push("The trash entry is kept for retry.".into());
            t("Permanent deletion incomplete".into(), parts.join(" "))
        }
        "purge_failed" => plain(
            "Not deleted",
            "The profile could not be deleted safely. It stays in the trash.",
        ),
        "unknown_trash" => plain(
            "No longer in the trash",
            "It was restored or deleted already. The list is refreshed.",
        ),
        "confirmation_stale" => plain(
            "It changed",
            "The account changed since you reviewed it. Review it again.",
        ),
        "host_unreachable" => {
            let target = if host == "A computer" {
                "A computer".to_string()
            } else {
                capitalised(&host)
            };
            t(
                format!("{target} could not be reached"),
                "Nothing was changed. Check that it is on and try again.".into(),
            )
        }
        "tool_missing" => t(
            "Sign-in tool missing".into(),
            format!(
                "The {label} command-line tool is not installed on the dashboard computer."
            ),
        ),
        "unknown_job" => plain(
            "That sign-in has ended",
            "Start it again if you still need it.",
        ),
        "code_not_expected" => plain(
            "Not waiting for a code",
            "This sign-in is not asking for a code now.",
        ),
        "preflight_failed" => {
            let command = terminal_command(payload);
            if !command.is_empty() {
                t(
                    "Sign in from a terminal".into(),
                    format!(
                        "Run this on Ubuntu: {command}. The dashboard picks the account up when it is done."
                    ),
                )
            } else {
                t(
                    "Needs setup".into(),
                    unavailable_text(code, provider),
                )
            }
        }
        "isolation_unproven" | "extension_update_required" => {
            t("Needs setup".into(), unavailable_text(code, provider))
        }
        "session_rotation_failed" => plain(
            "Password changed",
            "This browser may need to sign in again.",
        ),
        // ------------------------------------------------ no code: the shape of the failure
        _ => no_answer(failure, t("That did not work".into(), String::new())),
    }
}

/// The three fallbacks a failure without a known code gets: a 5xx, a 404, no answer, and the rest.
fn no_answer(failure: Failure<'_>, carried: Refusal) -> Refusal {
    let t = |title: &str, body: &str| Refusal {
        title: title.to_string(),
        body: body.to_string(),
        code: carried.code.clone(),
    };
    let status = failure.status.unwrap_or(f64::NAN);
    if status == 500.0 || status == 502.0 || status == 503.0 {
        return t(
            "That did not work",
            "Something failed on the dashboard. Nothing was changed. Try again.",
        );
    }
    if status == 404.0 {
        return t(
            "Not found",
            "It may have been removed already. The list is refreshed.",
        );
    }
    if failure.network {
        return t(
            "Dashboard unreachable",
            "The dashboard did not answer. Check the connection and try again.",
        );
    }
    t("That did not work", "Try again.")
}

/// `account-actions.mjs` `unavailableText`: why an action is not available, in plain words.
/// Whether that answer is "coming" (the page draws the control dimmed with the caption) rather than final.
/// `unavailableText` says it in its own record: only `not_implemented` answers `coming: true`.
pub fn unavailable_coming(reason: &str) -> bool {
    reason == "not_implemented"
}

pub fn unavailable_text(reason: &str, provider: &str) -> String {
    let label = provider_label(provider);
    match reason {
        "not_implemented" => {
            format!("{label} sign-in from the dashboard is not on this server yet.")
        }
        "secure_transport_required" => "Needs a trusted connection. Turn on local network trust on the dashboard computer (Settings, Sign-in & connection), or use the dashboard there.".into(),
        "tool_missing" => format!(
            "The {label} command-line tool is not installed on the dashboard computer."
        ),
        "preflight_failed" => {
            if provider == "antigravity" {
                format!("Run {ANTIGRAVITY_SIGNIN} <profile-name> in a terminal on Ubuntu.")
            } else {
                "Needs setup: the isolated sign-in check did not pass on the dashboard computer.".into()
            }
        }
        "isolation_unproven" => {
            format!("Needs setup: a second {label} account cannot be kept apart yet.")
        }
        "extension_update_required" => "Needs an update of the browser extension first.".into(),
        _ => String::new(),
    }
}

/// `ANTIGRAVITY_SIGNIN` of `account-actions.mjs`: the one command the page shows as a terminal step.
const ANTIGRAVITY_SIGNIN: &str = "ai-account-center antigravity signin";

/// `account-actions.mjs` `terminalCommand`: a fallback the page may show as a terminal command, when the answer
/// says it is a terminal step on Ubuntu and the command is one this repository ships.
fn terminal_command(payload: &Value) -> String {
    let Some(fallback) = payload.get("fallback") else {
        return String::new();
    };
    if field(fallback, "kind") != "terminal" || field(fallback, "host") != "ubuntu" {
        return String::new();
    }
    let command = field(fallback, "command");
    // `TERMINAL_COMMAND`: only this repository's own Antigravity sign-in, with the Antigravity profile rule.
    let Some(profile) = command.strip_prefix(ANTIGRAVITY_SIGNIN) else {
        return String::new();
    };
    let Some(profile) = profile.strip_prefix(' ') else {
        return String::new();
    };
    let mut chars = profile.chars();
    let shaped = chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && profile.chars().count() <= 48
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if shaped {
        command.to_string()
    } else {
        String::new()
    }
}

/// The provider's own name (`account-actions.mjs` `label`): the registry's label, else "This provider".
fn provider_label(provider: &str) -> String {
    static TABLE: OnceLock<Option<Value>> = OnceLock::new();
    let table = TABLE.get_or_init(|| serde_json::from_str(PROVIDERS).ok());
    let label = table
        .as_ref()
        .and_then(|table| table.get("providers"))
        .and_then(|providers| providers.get(provider))
        .and_then(|row| row.get("label"))
        .and_then(Value::as_str);
    label.unwrap_or("This provider").to_string()
}

/// `HOSTS` of `account-actions.mjs`: the registry's labels, with `the Mac` for the Mac.
fn host_label(named: &str, fallback: &str) -> String {
    let id = if !named.is_empty() { named } else { fallback };
    if id == "mac" {
        return "the Mac".into();
    }
    crate::host_labels::host_labels()
        .into_iter()
        .find(|(host, _)| host == id)
        .map(|(_, label)| label)
        .unwrap_or_else(|| "A computer".into())
}

/// `account-actions.mjs` `plural`: `1 try`, `2 tries`.
fn plural(n: i64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// `account-actions.mjs` `waitText`: seconds, minutes, or "a moment".
fn wait_text(seconds: Option<f64>) -> String {
    match seconds {
        Some(s) if s > 0.0 => {
            if s < 60.0 {
                plural(s.ceil() as i64, "second", "seconds")
            } else {
                plural((s / 60.0).ceil() as i64, "minute", "minutes")
            }
        }
        _ => "a moment".into(),
    }
}

/// `value[0].toUpperCase() + value.slice(1)` for the two computer names it is used on.
fn capitalised(value: &str) -> String {
    let mut chars = value.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
    }
}

/// `text(value)` of a field: a string, else empty.
fn field<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The `errorText` switch, read from the page's own module at compile time.
    fn page_codes() -> Vec<&'static str> {
        const PAGE: &str = include_str!("../../../public/account-actions.mjs");
        let start = PAGE.find("export function errorText(").expect("errorText");
        let end = PAGE[start..]
            .find("\nexport function ")
            .map(|at| start + at)
            .unwrap_or(PAGE.len());
        let switch = &PAGE[start..end];
        let mut codes = Vec::new();
        let mut rest = switch;
        while let Some(at) = rest.find("case '") {
            rest = &rest[at + 6..];
            if let Some(end) = rest.find('\'') {
                let code = &rest[..end];
                if code.chars().all(|c| c.is_ascii_lowercase() || c == '_')
                    && !codes.contains(&code)
                {
                    codes.push(code);
                }
            }
        }
        codes
    }

    #[test]
    fn coming_is_the_js_record_and_nothing_else() {
        // account-actions.mjs unavailableText: read every `case 'x': return { coming: c, text: ... }` line.
        const PAGE: &str = include_str!("../../../public/account-actions.mjs");
        let start = PAGE
            .find("export function unavailableText")
            .expect("unavailableText");
        let block = &PAGE[start..];
        let mut seen = 0;
        for line in block.lines() {
            let line = line.trim();
            // The last arm closes the switch; before it, every `case 'x'` is a reason the page answers.
            if line.starts_with("default:") {
                break;
            }
            let Some(rest) = line.strip_prefix("case '") else {
                continue;
            };
            let Some((reason, _)) = rest.split_once('\'') else {
                continue;
            };
            let coming = line.contains("coming: true");
            assert_eq!(unavailable_coming(reason), coming, "{reason}");
            seen += 1;
        }
        assert_eq!(seen, 6, "the switch's six reasons");
        assert!(
            !unavailable_coming("something_new"),
            "an unknown reason is final, and has no words"
        );
    }

    #[test]
    fn every_code_the_page_knows_gets_its_own_words() {
        let codes = page_codes();
        assert!(codes.len() >= 80, "the switch read: {} codes", codes.len());
        for code in codes {
            let refusal = error_text(
                Failure::answered(400.0, &json!({ "code": code })),
                Ctx::default(),
            );
            assert_eq!(refusal.code, code);
            assert_ne!(
                (refusal.title.as_str(), refusal.body.as_str()),
                ("That did not work", "Try again."),
                "{code} falls through to the generic answer"
            );
            assert!(!refusal.title.is_empty(), "{code}");
            // The two code-aware arms say nothing about tries when the answer carries none.
            if !matches!(code, "wrong_password" | "invalid_credentials") {
                assert!(!refusal.body.is_empty(), "{code}");
            }
        }
    }

    #[test]
    fn the_titles_and_bodies_are_the_pages_own_sentences() {
        const PAGE: &str = include_str!("../../../public/account-actions.mjs");
        // The literal ones. A retyped word fails here, naming the code.
        for (code, title, body) in [
            (
                "auth_required",
                "Signed out",
                "This browser is no longer signed in. Sign in again to continue.",
            ),
            (
                "session_revoked",
                "Signed out from another browser",
                "Sign in again to continue.",
            ),
            (
                "device_scope",
                "Not allowed from a tray",
                "This needs a browser session on the dashboard.",
            ),
            (
                "invalid_body",
                "That was not accepted",
                "Something in the request was not in the expected form. Check what you typed and try again.",
            ),
            (
                "not_found",
                "Not on this server",
                "This dashboard does not have that route. It may need an update.",
            ),
            (
                "token_in_query",
                "Refused for safety",
                "A device token must never be sent in an address.",
            ),
            (
                "internal_error",
                "Something failed on the dashboard",
                "Nothing was changed. Try again.",
            ),
            (
                "auth_not_configured",
                "Sign-in is not set up",
                "Set up sign-in on the dashboard computer first.",
            ),
            (
                "weak_password",
                "Password too short",
                "Use at least 8 characters.",
            ),
            (
                "invalid_hash",
                "The saved password cannot be checked",
                "Run ai-account-center dashboard auth setup on the dashboard computer to set it again.",
            ),
            (
                "loopback_required",
                "Turn it on at the dashboard computer",
                "Local network trust can only be turned on from the dashboard computer itself, or in config.yaml.",
            ),
            (
                "write_failed",
                "Not saved",
                "The change could not be saved safely. Nothing was changed. Try again.",
            ),
            (
                "unknown_device",
                "Already signed out",
                "That tray was already signed out.",
            ),
            (
                "too_many_devices",
                "Too many paired trays",
                "Sign out a tray you no longer use first.",
            ),
            (
                "invalid_username",
                "Username not accepted",
                "Start with a letter; use 3 or more letters, numbers, - or _.",
            ),
            (
                "registry_unavailable",
                "Account list unavailable",
                "The account list could not be read safely. Nothing was changed.",
            ),
            (
                "invalid_account",
                "Account not recognised",
                "That account id is not one the dashboard knows. The list is refreshed.",
            ),
            (
                "not_removable",
                "Cannot be removed here",
                "This account is missing details the dashboard needs to remove it safely.",
            ),
            (
                "duplicate_key",
                "Key already saved",
                "That key is already saved for another account. Nothing was stored.",
            ),
            (
                "key_store_unavailable",
                "Key not stored",
                "The key could not be stored safely. Nothing was saved.",
            ),
            (
                "choose_workspace",
                "Choose an OpenCode workspace",
                "This session belongs to multiple workspaces. Pick one below to save.",
            ),
            (
                "wallet_not_prepaid",
                "Not a prepaid Zen wallet",
                "That OpenCode workspace does not have a pay-as-you-go prepaid balance. Nothing was saved.",
            ),
            (
                "account_mismatch",
                "Different Muse Code account",
                "That dev.meta.ai session is signed in as a different account. Sign in with the matching account and try again. Nothing was saved.",
            ),
            (
                "provider_unreachable_tail",
                "",
                "The session could not be verified right now. Nothing was saved. Try again shortly.",
            ),
            (
                "not_aac_owned",
                "Key belongs to another app",
                "This account reads a key another app saved. Add a key here to manage it from the dashboard.",
            ),
            (
                "use_replace_key",
                "Use Replace key",
                "This account signs in with a key; replace the key instead.",
            ),
            (
                "account_protected",
                "Protected profile",
                "This is this computer's default Claude profile. It can't be removed here.",
            ),
            (
                "activation_running",
                "Another change is running",
                "Another change to these saved logins is running. Wait for it to finish, then try again.",
            ),
            (
                "signin_running",
                "A sign-in is running",
                "Wait for the sign-in to finish or cancel it, then try again.",
            ),
            (
                "too_many_jobs",
                "Too many sign-ins running",
                "Finish or cancel one of them first.",
            ),
            (
                "app_running",
                "The app is open",
                "Quit Claude for this profile on that computer, then try again.",
            ),
            (
                "trash_cross_volume_tail",
                "",
                "keeps the trash on another disk, so nothing was moved.",
            ),
            (
                "remove_failed",
                "Not removed",
                "The account could not be removed safely. Nothing was changed.",
            ),
            (
                "restore_pending",
                "Profile restored",
                "The profile is back. Retry Restore to clear its trash entry.",
            ),
            (
                "restore_failed",
                "Not restored",
                "The profile could not be put back safely. It stays in the trash.",
            ),
            (
                "purge_incomplete",
                "Permanent deletion incomplete",
                "The trash entry is kept for retry.",
            ),
            (
                "purge_failed",
                "Not deleted",
                "The profile could not be deleted safely. It stays in the trash.",
            ),
            (
                "unknown_trash",
                "No longer in the trash",
                "It was restored or deleted already. The list is refreshed.",
            ),
            (
                "confirmation_stale",
                "It changed",
                "The account changed since you reviewed it. Review it again.",
            ),
            (
                "unknown_job",
                "That sign-in has ended",
                "Start it again if you still need it.",
            ),
            (
                "code_not_expected",
                "Not waiting for a code",
                "This sign-in is not asking for a code now.",
            ),
            (
                "session_rotation_failed",
                "Password changed",
                "This browser may need to sign in again.",
            ),
        ] {
            if !title.is_empty() {
                assert!(
                    PAGE.contains(title),
                    "title not in account-actions.mjs: {code} {title}"
                );
            }
            if !body.is_empty() {
                assert!(
                    PAGE.contains(body),
                    "body not in account-actions.mjs: {code} {body}"
                );
            }
        }
    }

    #[test]
    fn the_bodies_fill_in_the_context_the_caller_has() {
        let claude = Ctx {
            provider: "claude",
            what: "",
            name: "",
            host: "",
        };
        let refusal = error_text(
            Failure::answered(409.0, &json!({ "code": "tool_missing", "host": "mac" })),
            claude,
        );
        assert_eq!(refusal.title, "Sign-in tool missing");
        assert_eq!(
            refusal.body,
            "The Claude command-line tool is not installed on the dashboard computer."
        );
        assert_eq!(
            error_text(
                Failure::answered(409.0, &json!({ "code": "tool_missing" })),
                Ctx::default()
            )
            .body,
            "The This provider command-line tool is not installed on the dashboard computer.",
            "an unknown provider says so rather than inventing a name"
        );
        assert_eq!(
            error_text(
                Failure::answered(409.0, &json!({ "code": "last_account" })),
                Ctx {
                    provider: "codex",
                    ..Ctx::default()
                }
            )
            .body,
            "This is the last Codex account, so it stays."
        );
        assert_eq!(
            error_text(
                Failure::answered(409.0, &json!({ "code": "id_in_use", "name": "" })),
                Ctx::default()
            )
            .body,
            "That name is already used by another account, or by one in the trash."
        );
        assert_eq!(
            error_text(
                Failure::answered(409.0, &json!({ "code": "id_in_use" })),
                Ctx {
                    name: "Work",
                    ..Ctx::default()
                }
            )
            .body,
            "Work is already used by another account, or by one in the trash."
        );
        assert_eq!(
            error_text(
                Failure::answered(409.0, &json!({ "code": "key_rejected" })),
                Ctx {
                    what: "replace",
                    ..Ctx::default()
                }
            )
            .body,
            "The old key is still in use."
        );
        assert_eq!(
            error_text(
                Failure::answered(409.0, &json!({ "code": "account_active" })),
                Ctx {
                    what: "signin-again",
                    ..Ctx::default()
                }
            )
            .body,
            "This server still refuses to sign in the live login again. Nothing was changed."
        );
        assert_eq!(
            error_text(
                Failure::answered(409.0, &json!({ "code": "host_unreachable" })),
                Ctx::default()
            )
            .title,
            "A computer could not be reached"
        );
        assert_eq!(
            error_text(
                Failure::answered(
                    409.0,
                    &json!({ "code": "host_unreachable", "host": "nas1" })
                ),
                Ctx::default()
            )
            .title,
            "Nas1 could not be reached"
        );
        assert_eq!(
            error_text(
                Failure::answered(409.0, &json!({ "code": "trash_cross_volume" })),
                Ctx {
                    host: "mac",
                    ..Ctx::default()
                }
            )
            .body,
            "the Mac keeps the trash on another disk, so nothing was moved."
        );
    }

    #[test]
    fn a_wrong_password_says_how_many_tries_are_left() {
        for (tries, body) in [
            (Some(2.0), "2 tries left before a 15-minute pause."),
            (Some(1.0), "1 try left before a 15-minute pause."),
            (Some(0.0), "That was the last try before a 15-minute pause."),
            (None, ""),
        ] {
            let mut payload = json!({ "code": "wrong_password" });
            if let Some(tries) = tries {
                payload["triesLeft"] = json!(tries);
            }
            assert_eq!(
                error_text(Failure::answered(401.0, &payload), Ctx::default()).body,
                body
            );
        }
        // The sign-in form's own code says "the next one pauses sign-in", not "a 15-minute pause".
        assert_eq!(
            error_text(
                Failure::answered(
                    401.0,
                    &json!({ "code": "invalid_credentials", "triesLeft": 1 })
                ),
                Ctx::default()
            )
            .body,
            "1 try left before sign-in pauses for 15 minutes."
        );
        assert_eq!(
            error_text(
                Failure::answered(401.0, &json!({ "code": "isolation_unproven" })),
                Ctx {
                    provider: "claude",
                    ..Ctx::default()
                }
            )
            .body,
            "Needs setup: a second Claude account cannot be kept apart yet."
        );
    }

    #[test]
    fn a_paused_check_and_a_rate_limit_say_how_long_to_wait() {
        let limited = |seconds: f64| {
            error_text(
                Failure::answered(
                    429.0,
                    &json!({ "code": "rate_limited", "retryAfterSeconds": seconds }),
                ),
                Ctx::default(),
            )
        };
        assert_eq!(limited(30.0).title, "Paused after too many tries");
        assert_eq!(limited(30.0).body, "Try again in 30 seconds.");
        assert_eq!(limited(90.0).body, "Try again in 2 minutes.");
        assert_eq!(limited(0.0).body, "Try again in a moment.");
        assert_eq!(
            error_text(
                Failure::answered(
                    429.0,
                    &json!({ "code": "rate_limited", "retryAfterSeconds": 5.0 })
                ),
                Ctx {
                    provider: "muse",
                    ..Ctx::default()
                }
            )
            .title,
            "Muse Code was checked a moment ago"
        );
    }

    #[test]
    fn a_permanent_deletion_lists_what_each_computer_answered() {
        let both = error_text(
            Failure::answered(
                409.0,
                &json!({
                    "code": "purge_incomplete",
                    "hosts": { "mac": "deleted", "windows": "unresolved" }
                }),
            ),
            Ctx::default(),
        );
        assert_eq!(
            both.body,
            "Deleted on Mac. Deletion on Windows could not be confirmed. The trash entry is kept for retry."
        );
        assert_eq!(
            error_text(
                Failure::answered(
                    409.0,
                    &json!({ "code": "purge_incomplete", "hosts": { "mac": "deleted" } })
                ),
                Ctx::default()
            )
            .body,
            "Deleted on Mac. The trash entry is kept for retry."
        );
    }

    #[test]
    fn a_terminal_fallback_shows_its_command_and_nothing_else_does() {
        let command = "ai-account-center antigravity signin work";
        let refusal = error_text(
            Failure::answered(
                409.0,
                &json!({
                    "code": "preflight_failed",
                    "fallback": { "kind": "terminal", "host": "ubuntu", "command": command }
                }),
            ),
            Ctx {
                provider: "antigravity",
                ..Ctx::default()
            },
        );
        assert_eq!(refusal.title, "Sign in from a terminal");
        assert_eq!(
            refusal.body,
            format!(
                "Run this on Ubuntu: {command}. The dashboard picks the account up when it is done."
            )
        );
        // A fallback for another host is not a terminal step the page can show.
        assert_eq!(
            error_text(
                Failure::answered(
                    409.0,
                    &json!({
                        "code": "preflight_failed",
                        "fallback": { "kind": "terminal", "host": "mac", "command": command }
                    }),
                ),
                Ctx {
                    provider: "antigravity",
                    ..Ctx::default()
                }
            )
            .title,
            "Needs setup"
        );
    }

    #[test]
    fn an_answer_without_a_known_code_falls_back_by_its_shape() {
        let generic = |failure: Failure<'_>| error_text(failure, Ctx::default());
        assert_eq!(
            generic(Failure::answered(500.0, &json!({ "code": "nonesuch" }))).title,
            "That did not work"
        );
        assert_eq!(
            generic(Failure::answered(503.0, &json!({}))).body,
            "Something failed on the dashboard. Nothing was changed. Try again."
        );
        assert_eq!(
            generic(Failure::answered(404.0, &json!({ "code": "gone" }))).title,
            "Not found"
        );
        assert_eq!(
            generic(Failure::unreachable()).title,
            "Dashboard unreachable"
        );
        assert_eq!(
            generic(Failure::answered(400.0, &json!({}))).body,
            "Try again."
        );
    }

    #[test]
    fn a_missing_action_says_why_in_the_pages_words() {
        assert_eq!(
            unavailable_text("not_implemented", "cursor"),
            "Cursor sign-in from the dashboard is not on this server yet."
        );
        assert_eq!(
            unavailable_text("tool_missing", "codex"),
            "The Codex command-line tool is not installed on the dashboard computer."
        );
        assert!(unavailable_text("preflight_failed", "antigravity").starts_with("Run "));
        assert_eq!(
            unavailable_text("preflight_failed", "claude"),
            "Needs setup: the isolated sign-in check did not pass on the dashboard computer."
        );
        assert_eq!(
            unavailable_text("isolation_unproven", "claude"),
            "Needs setup: a second Claude account cannot be kept apart yet."
        );
        assert_eq!(
            unavailable_text("extension_update_required", "muse"),
            "Needs an update of the browser extension first."
        );
        assert_eq!(unavailable_text("", "muse"), "");
    }
}
