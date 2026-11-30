//! Whether a provider-level control is live, coming, or off with its reason (`public/accounts-view.mjs`
//! `gate`, `webSessionGate`, `hasWebSessionCap`, `gated`, `providerLabel`).
//!
//! The server's own answer is read first and wins: a capability it sets to `true` is live. What it does not
//! advertise is *coming* — the control is drawn dimmed with a caption — unless the server states a rule that ends
//! it: one account per provider in this version, the most accounts the page allows, or a sign-in it reports as
//! unavailable (those words, and whether they are coming, come from `account_refusals`).
//!
//! A gate is the decision alone: `live`, `coming`, `reason`. Turning it into a control (`gated`) belongs with the
//! rows that draw it, because that is where a slot's label, icon and probe are chosen.

use super::model::Action;
use serde_json::Value;
use std::sync::OnceLock;

/// The provider-level actions the page gates. The key is the server's own word in `capabilities`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateKind {
    Add,
    SignInAgain,
    ReplaceKey,
    Remove,
    Recheck,
}

impl GateKind {
    pub fn key(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::SignInAgain => "signInAgain",
            Self::ReplaceKey => "replaceKey",
            Self::Remove => "remove",
            Self::Recheck => "recheck",
        }
    }
}

/// One decision: live (enabled), coming (dimmed with its caption) or off (its reason says why for good).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gate {
    pub live: bool,
    pub coming: bool,
    pub reason: String,
}

impl Gate {
    fn live() -> Self {
        Self {
            live: true,
            coming: false,
            reason: String::new(),
        }
    }

    fn coming(reason: String) -> Self {
        Self {
            live: false,
            coming: true,
            reason,
        }
    }

    fn off(reason: String) -> Self {
        Self {
            live: false,
            coming: false,
            reason,
        }
    }
}

/// The provider's own name (`accounts-view.mjs` `providerLabel`): the registry's label, else the id itself.
pub fn provider_name(id: &str) -> String {
    const PROVIDERS: &str = include_str!("../../../../config/tables/providers.json");
    static TABLE: OnceLock<Option<Value>> = OnceLock::new();
    let table = TABLE.get_or_init(|| serde_json::from_str(PROVIDERS).ok());
    let label = table
        .as_ref()
        .and_then(|table| table.get("providers"))
        .and_then(|providers| providers.get(id))
        .and_then(|row| row.get("label"))
        .and_then(Value::as_str);
    label.unwrap_or(id).to_string()
}

/// The server's facts for one provider (`providers[]` in the dashboard answer), or nothing on an older server.
pub fn provider_entry<'a>(data: &'a Value, id: &str) -> Option<&'a Value> {
    data.get("providers")?
        .as_array()?
        .iter()
        .find(|entry| entry.get("id").and_then(Value::as_str) == Some(id))
}

fn capabilities(entry: &Value) -> Option<&Value> {
    entry.get("capabilities")
}

fn number(entry: &Value, key: &str) -> Option<f64> {
    entry.get(key).and_then(Value::as_f64)
}

/// Whether a provider-level action can run now, and if not, why.
pub fn gate(entry: Option<&Value>, kind: GateKind, provider: &str) -> Gate {
    let Some(entry) = entry else {
        return Gate::coming("This server does not list what this provider can do yet.".into());
    };
    let caps = capabilities(entry);
    if caps
        .and_then(|caps| caps.get(kind.key()))
        .and_then(Value::as_bool)
        == Some(true)
    {
        return Gate::live();
    }
    let name = provider_name(provider);
    match kind {
        GateKind::Remove => {
            return Gate::coming(format!(
                "Removing {name} accounts from the dashboard is not on this server yet."
            ));
        }
        GateKind::Recheck => {
            return Gate::coming(
                "Re-check is not on this server yet; readings follow the refresh interval.".into(),
            );
        }
        _ => {}
    }
    if let Some(sign_in) = entry.get("signIn") {
        let unavailable = sign_in.get("available").and_then(Value::as_bool) == Some(false);
        if let Some(reason) = sign_in.get("unavailableReason").and_then(Value::as_str)
            && unavailable
        {
            let words = crate::account_refusals::unavailable_text(reason, provider);
            if !words.is_empty() {
                return Gate {
                    live: false,
                    coming: crate::account_refusals::unavailable_coming(reason),
                    reason: words,
                };
            }
        }
    }
    if kind == GateKind::Add {
        let count = number(entry, "accountCount");
        let single = caps
            .and_then(|caps| caps.get("multiAccount"))
            .and_then(Value::as_bool)
            == Some(false);
        if single && count.is_some_and(|count| count > 0.0) {
            return Gate::off(format!("{name} reads one account in this version."));
        }
        if count.is_some_and(|count| count >= 16.0) {
            return Gate::off(format!("{name} already has the most accounts allowed."));
        }
    }
    Gate::coming("Not on this server yet.".into())
}

/// Whether the server advertises pasted web-session support for this provider (Qwen, OpenCode Zen, Muse).
pub fn has_web_session_cap(entry: Option<&Value>) -> bool {
    entry
        .and_then(capabilities)
        .and_then(|caps| caps.get("webSession"))
        .and_then(Value::as_bool)
        .is_some()
}

/// One pasted session's gate: `None` when the provider has no such support to gate.
pub fn web_session_gate(entry: Option<&Value>, provider: &str) -> Option<Gate> {
    if !has_web_session_cap(entry) {
        return None;
    }
    let caps = entry.and_then(capabilities)?;
    if caps.get("webSession").and_then(Value::as_bool) == Some(true) {
        return Some(Gate::live());
    }
    let reason = caps
        .get("webSessionReason")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let words = crate::account_refusals::unavailable_text(reason, provider);
    Some(Gate {
        live: false,
        coming: crate::account_refusals::unavailable_coming(reason),
        reason: if words.is_empty() {
            "Paste a session over a trusted connection.".into()
        } else {
            words
        },
    })
}

/// One action slot with the page's defaults (`accounts-view.mjs` `action()`): a plain button, off, with no words.
/// The page's `span: 1` is not here: how wide a slot spans is the drawing layer's business, and the seam's `Action`
/// does not carry it.
pub fn action() -> Action {
    Action {
        kind: "button".into(),
        style: "default".into(),
        ..Action::default()
    }
}

/// A control drawn from a gate (`accounts-view.mjs` `gated`): live and enabled with its live tip, or off with the
/// gate's coming flag and its reason. The live branch leaves `coming` as the caller set it, exactly as the page does.
pub fn gated(mut fields: Action, gate: &Gate, live_tip: &str) -> Action {
    if gate.live {
        fields.enabled = true;
        fields.tip = live_tip.to_string();
    } else {
        fields.enabled = false;
        fields.coming = gate.coming;
        fields.tip = gate.reason.clone();
    }
    fields
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const PAGE: &str = include_str!("../../../public/accounts-view.mjs");

    #[test]
    fn the_capability_words_are_the_pages_own() {
        // The five provider-level capabilities are object keys; `webSession` is read as a field, not as a key.
        for key in ["add", "signInAgain", "replaceKey", "remove", "recheck"] {
            assert!(
                PAGE.contains(&format!("{key}:")),
                "{key} is a capability the page names"
            );
        }
        assert!(PAGE.contains("webSession"), "a webSession capability");
        for sentence in [
            "This server does not list what this provider can do yet.",
            "accounts from the dashboard is not on this server yet.",
            "Re-check is not on this server yet; readings follow the refresh interval.",
            "reads one account in this version.",
            "already has the most accounts allowed.",
            "Not on this server yet.",
            "Paste a session over a trusted connection.",
        ] {
            assert!(PAGE.contains(sentence), "{sentence}");
        }
    }

    #[test]
    fn a_provider_the_server_does_not_describe_is_coming_never_off() {
        let decision = gate(None, GateKind::Add, "claude");
        assert!(!decision.live && decision.coming, "{decision:?}");
        assert_eq!(
            decision.reason,
            "This server does not list what this provider can do yet."
        );
        let empty = json!({});
        let rows = json!({ "providers": [] });
        let codex_only = json!({ "providers": [{ "id": "codex" }] });
        assert_eq!(provider_entry(&empty, "claude"), None);
        assert_eq!(provider_entry(&rows, "claude"), None);
        assert_eq!(provider_entry(&codex_only, "claude"), None);
    }

    #[test]
    fn a_capability_the_server_sets_true_is_live_and_nothing_else_is() {
        let entry =
            json!({ "id": "claude", "capabilities": { "add": true, "signInAgain": false } });
        assert_eq!(gate(Some(&entry), GateKind::Add, "claude"), Gate::live());
        // false is not live, and a string "true" is not either (the page compares with `=== true`).
        assert!(!gate(Some(&entry), GateKind::SignInAgain, "claude").live);
        let coerced = json!({ "capabilities": { "add": "true" } });
        assert!(!gate(Some(&coerced), GateKind::Add, "claude").live);
        let data = json!({ "providers": [{ "id": "codex" }, { "id": "claude" }] });
        let found = provider_entry(&data, "claude");
        assert_eq!(
            found
                .and_then(|entry| entry.get("id"))
                .and_then(Value::as_str),
            Some("claude")
        );
    }

    #[test]
    fn remove_and_recheck_say_their_own_sentence_before_the_fallback() {
        let entry = json!({ "capabilities": {} });
        let remove = gate(Some(&entry), GateKind::Remove, "claude");
        assert!(remove.coming && !remove.live);
        assert_eq!(
            remove.reason,
            "Removing Claude accounts from the dashboard is not on this server yet."
        );
        let recheck = gate(Some(&entry), GateKind::Recheck, "cursor");
        assert_eq!(
            recheck.reason,
            "Re-check is not on this server yet; readings follow the refresh interval."
        );
        // A provider the registry does not know is named by its id, not by an invented label.
        let unknown = gate(Some(&entry), GateKind::Remove, "mystery");
        assert_eq!(
            unknown.reason,
            "Removing mystery accounts from the dashboard is not on this server yet."
        );
    }

    #[test]
    fn an_unavailable_sign_in_borrows_the_refusal_words_and_its_coming_flag() {
        let coming = json!({
            "signIn": { "available": false, "unavailableReason": "not_implemented" },
            "capabilities": {},
        });
        let decision = gate(Some(&coming), GateKind::SignInAgain, "claude");
        assert!(
            !decision.live && decision.coming,
            "not_implemented is coming: {decision:?}"
        );
        assert_eq!(
            decision.reason,
            "Claude sign-in from the dashboard is not on this server yet."
        );
        let final_reason = json!({
            "signIn": { "available": false, "unavailableReason": "tool_missing" },
            "capabilities": {},
        });
        let decision = gate(Some(&final_reason), GateKind::SignInAgain, "codex");
        assert!(
            !decision.live && !decision.coming,
            "a missing tool is final: {decision:?}"
        );
        assert_eq!(
            decision.reason,
            "The Codex command-line tool is not installed on the dashboard computer."
        );
        // Available says nothing; an unknown reason has no words, so the fallback answers both.
        let available = json!({
            "signIn": { "available": true, "unavailableReason": "not_implemented" },
            "capabilities": {},
        });
        assert_eq!(
            gate(Some(&available), GateKind::SignInAgain, "claude").reason,
            "Not on this server yet."
        );
        let unknown = json!({
            "signIn": { "available": false, "unavailableReason": "who_knows" },
            "capabilities": {},
        });
        assert_eq!(
            gate(Some(&unknown), GateKind::Add, "claude").reason,
            "Not on this server yet."
        );
    }

    #[test]
    fn adding_stops_at_the_servers_two_rules_and_both_are_final() {
        let one = json!({ "capabilities": { "multiAccount": false }, "accountCount": 1 });
        let decision = gate(Some(&one), GateKind::Add, "claude");
        assert!(
            !decision.live && !decision.coming,
            "one account is final: {decision:?}"
        );
        assert_eq!(decision.reason, "Claude reads one account in this version.");
        // An empty provider may still add its first, and a server that allows many accounts ignores the rule.
        let empty = json!({ "capabilities": { "multiAccount": false }, "accountCount": 0 });
        assert_eq!(
            gate(Some(&empty), GateKind::Add, "claude").reason,
            "Not on this server yet."
        );
        let many = json!({ "capabilities": { "multiAccount": true }, "accountCount": 3 });
        assert_eq!(
            gate(Some(&many), GateKind::Add, "claude").reason,
            "Not on this server yet."
        );
        for count in [16, 40] {
            let full = json!({ "capabilities": { "multiAccount": true }, "accountCount": count });
            let decision = gate(Some(&full), GateKind::Add, "codex");
            assert!(!decision.coming, "{count}: {decision:?}");
            assert_eq!(
                decision.reason,
                "Codex already has the most accounts allowed."
            );
        }
        let almost = json!({ "capabilities": { "multiAccount": true }, "accountCount": 15 });
        assert_eq!(
            gate(Some(&almost), GateKind::Add, "codex").reason,
            "Not on this server yet."
        );
        // A count that is not a number is not a full provider (finite() in the page).
        let text_count = json!({ "capabilities": { "multiAccount": false }, "accountCount": "9" });
        assert_eq!(
            gate(Some(&text_count), GateKind::Add, "codex").reason,
            "Not on this server yet."
        );
    }

    #[test]
    fn a_pasted_session_is_gated_only_where_the_server_advertises_it() {
        let none = json!({ "capabilities": {} });
        assert!(!has_web_session_cap(Some(&none)));
        assert_eq!(web_session_gate(Some(&none), "qwen"), None);
        assert_eq!(web_session_gate(None, "qwen"), None);
        let live = json!({ "capabilities": { "webSession": true } });
        assert_eq!(web_session_gate(Some(&live), "qwen"), Some(Gate::live()));
        let coming = json!({
            "capabilities": { "webSession": false, "webSessionReason": "not_implemented" },
        });
        let decision = web_session_gate(Some(&coming), "qwen").expect("a gate");
        assert!(!decision.live && decision.coming, "{decision:?}");
        assert_eq!(
            decision.reason,
            "Qwen Token Plan sign-in from the dashboard is not on this server yet."
        );
        let final_reason = json!({
            "capabilities": { "webSession": false, "webSessionReason": "tool_missing" },
        });
        let decision = web_session_gate(Some(&final_reason), "muse").expect("a gate");
        assert!(!decision.coming, "{decision:?}");
        let silent = json!({ "capabilities": { "webSession": false } });
        let decision = web_session_gate(Some(&silent), "qwen").expect("a gate");
        assert_eq!(
            decision.reason,
            "Paste a session over a trusted connection."
        );
        assert!(!decision.coming);
    }

    #[test]
    fn a_control_is_live_with_its_tip_or_off_with_the_gates_reason() {
        let defaults = action();
        assert_eq!(defaults.kind, "button");
        assert_eq!(defaults.style, "default");
        assert!(!defaults.enabled && !defaults.coming && defaults.tip.is_empty());
        // Everything else keeps the seam's own defaults.
        let mut rest = defaults.clone();
        rest.kind = String::new();
        rest.style = String::new();
        assert_eq!(rest, Action::default());

        let mut fields = action();
        fields.act = "add".into();
        fields.label = "Add account".into();
        let live = gated(fields.clone(), &Gate::live(), "Add another account.");
        assert!(live.enabled && !live.coming);
        assert_eq!(live.tip, "Add another account.");
        assert_eq!(
            (live.act.as_str(), live.label.as_str()),
            ("add", "Add account")
        );

        let coming = gated(
            fields.clone(),
            &Gate::coming("Not on this server yet.".into()),
            "",
        );
        assert!(!coming.enabled && coming.coming);
        assert_eq!(coming.tip, "Not on this server yet.");

        let off = gated(
            fields,
            &Gate::off("Claude reads one account in this version.".into()),
            "",
        );
        assert!(!off.enabled && !off.coming, "a final reason is not coming");
        assert_eq!(off.tip, "Claude reads one account in this version.");

        // The live branch keeps `coming` as the caller set it: `gated` does not clear a flag it was handed.
        let mut preset = action();
        preset.coming = true;
        assert!(gated(preset, &Gate::live(), "").coming);
    }

    #[test]
    fn names_are_the_registrys_and_an_unknown_id_is_its_own_name() {
        assert_eq!(provider_name("claude"), "Claude");
        assert_eq!(provider_name("qwen"), "Qwen Token Plan");
        assert_eq!(provider_name("opencode-go"), "OpenCode Go");
        assert_eq!(provider_name("mystery"), "mystery");
    }
}
