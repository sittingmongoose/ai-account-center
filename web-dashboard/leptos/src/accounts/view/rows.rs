use super::super::gates::{self, Gate, GateKind};
use super::super::model::Action;
use super::{Clock, Ctx, article, boolean, text};
use crate::words;
use serde_json::Value;

const LIVE: bool = true;

pub fn source_lines(provider: &str, account: &Value, registry: Option<&Value>) -> Vec<String> {
    crate::accounts::rows::source_lines(provider, account, registry)
}

pub fn host_label(account: &Value) -> String {
    crate::accounts::rows::host_label(account)
}

fn aac_own_sign_in_needed(account: &Value) -> bool {
    match account.get("aacOwnSignInNeeded") {
        Some(Value::Array(list)) => !list.is_empty(),
        Some(Value::Bool(true)) => true,
        _ => false,
    }
}

pub fn row_status(
    provider: &str,
    account: &Value,
    registry: Option<&Value>,
    clock: &Clock,
) -> (String, String, String, String) {
    let lifecycle = |row: Option<&Value>| {
        row.and_then(|row| row.get("lifecycle"))
            .map(|lifecycle| text(lifecycle, "state").to_string())
            .unwrap_or_default()
    };
    let registry_state = lifecycle(registry);
    let state = if registry_state.is_empty() {
        lifecycle(Some(account))
    } else {
        registry_state
    };
    if state == "pending_sign_in" {
        return (
            "Needs sign-in".into(),
            "waiting for the first reading".into(),
            String::new(),
            "Sign in inside the app; the row fills in after its first reading".into(),
        );
    }
    if matches!(state.as_str(), "signing_in" | "verifying") {
        return (
            "Signing in".into(),
            "sign-in running".into(),
            String::new(),
            "A sign-in for this account is running".into(),
        );
    }
    let sampled_at = account
        .get("sampledAt")
        .and_then(|value| super::valid_date(clock, value))
        .or_else(|| {
            account
                .get("fetchedAt")
                .and_then(|value| super::valid_date(clock, value))
        });
    let status = text(account, "status");
    let normal = status == "ok" || status == "cached";
    let stale = sampled_at.is_some_and(|at| clock.now - at > 30.0 * 60_000.0);
    let sign_in = if text(account, "provider") == "claude" {
        let platforms = account
            .get("signInNeeded")
            .and_then(Value::as_array)
            .map(|list| list.iter().filter_map(Value::as_str).collect::<Vec<_>>())
            .unwrap_or_default();
        words::claude_sign_in_needed(&platforms)
    } else {
        String::new()
    };
    let own_needed = text(account, "provider") == "claude" && aac_own_sign_in_needed(account);
    let expired_with_cache = status == "needs_sign_in"
        && text(account, "source").starts_with("Pasted ")
        && account
            .get("sampledAt")
            .and_then(|value| super::valid_date(clock, value))
            .is_some()
        && account
            .get("windows")
            .and_then(Value::as_array)
            .is_some_and(|windows| !windows.is_empty());
    let word = if !sign_in.is_empty() && own_needed {
        format!("Sign-in needed on {sign_in} \u{b7} AI Account Center sign-in needed")
    } else if !sign_in.is_empty() {
        format!("Sign-in needed on {sign_in}")
    } else if own_needed {
        "AI Account Center sign-in needed".into()
    } else if expired_with_cache {
        "Needs sign-in \u{b7} cached".into()
    } else if !normal {
        words::status_word(status).into()
    } else if stale {
        "Stale".into()
    } else {
        String::new()
    };
    let (sampled, why, tip) = match sampled_at {
        Some(at) => (
            format!("sampled {}", words::relative_ms((clock.now - at) as i64)),
            String::new(),
            format!(
                "Last reading {}{}",
                super::format_ms(clock, at, super::DATE_TIME),
                if status == "cached" || expired_with_cache {
                    ", from the cache"
                } else {
                    ""
                }
            ),
        ),
        None => match text(account, "message") {
            message if provider == "codex" && status == "unavailable" && !message.is_empty() => {
                (String::new(), message.into(), message.into())
            }
            _ => (
                "no reading yet".into(),
                String::new(),
                "No reading has arrived yet".into(),
            ),
        },
    };
    (word, sampled, why, tip)
}

pub fn claude_default_profile(profile: Option<&Value>) -> bool {
    let Some(profile) = profile else {
        return false;
    };
    ["mac", "windows"].iter().any(|target| {
        let Some(launcher) = profile.get(target).filter(|launcher| launcher.is_object()) else {
            return false;
        };
        if boolean(launcher, "isDefault") {
            return true;
        }
        text(launcher, "profilePath")
            .trim_end_matches(['\\', '/'])
            .split(['\\', '/'])
            .next_back()
            .is_some_and(|base| base.eq_ignore_ascii_case("claude"))
    })
}

fn provider_name(provider: &str) -> String {
    gates::provider_name(provider)
}

fn remaining_tip(kind: &str) -> &'static str {
    match kind {
        "desktop" => {
            "Remove moves this profile's Claude data to a 30-day trash on Mac and Windows."
        }
        "device" => "Remove deletes this saved Codex login.",
        "cli" => "Remove deletes this saved Antigravity login on Ubuntu.",
        "apikey" => "Remove deletes the stored key from the dashboard computer.",
        "browser" => "Remove stops reading this account; the browser extension keeps its session.",
        "app" => "Remove stops reading this account; the app keeps its session.",
        _ => "Remove",
    }
}

fn refusal_tip(code: &str) -> &'static str {
    match code {
        "account_active" => "This is the live login on its computer, so it cannot be removed.",
        "account_default" => "This is the default account. Make another account the default first.",
        "account_protected" => {
            "This is this computer's default Claude profile. It can't be removed here."
        }
        "last_account" => "This is the last account of this provider.",
        "activation_running" => "Another change to these saved logins is running.",
        "signin_running" => "A sign-in for this account is running.",
        _ => "It cannot be removed now.",
    }
}

fn launcher<'a>(ctx: &'a Ctx, profile: &str) -> Option<&'a Value> {
    ctx.profiles_row(profile)
}

fn can_open(ctx: &Ctx, profile: &str, target: &str) -> bool {
    let Some(row) = launcher(ctx, profile) else {
        return false;
    };
    match target {
        "mac" => row.get("mac").is_some_and(|mac| boolean(mac, "canOpen")),
        "windows" => {
            row.get("windows")
                .is_some_and(|windows| boolean(windows, "canOpen"))
                || (ctx.platform == "windows"
                    && row
                        .get("windows")
                        .map(|windows| !text(windows, "launchUri").is_empty())
                        .unwrap_or(false))
        }
        _ => false,
    }
}

pub fn antigravity_selected(account: &Value, ctx: &Ctx) -> bool {
    let id = text(account, "id");
    let last = id.rsplit(':').next().unwrap_or_default();
    let profile = account
        .get("capabilities")
        .map(|capabilities| text(capabilities, "antigravityProfileId"))
        .unwrap_or_default();
    ctx.antigravity_inventory
        .get("profiles")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter().any(|row| {
                let row_id = text(row, "id");
                (row_id == id || row_id == last || (!profile.is_empty() && row_id == profile))
                    && boolean(row, "selected")
            })
        })
        .unwrap_or(false)
}

fn remove_control(
    provider: &str,
    account: &Value,
    registry: Option<&Value>,
    entry: Option<&Value>,
    protected_profile: bool,
) -> Action {
    let fields = Action {
        kind: "icon".into(),
        act: "remove".into(),
        value: text(account, "id").into(),
        icon: "trash".into(),
        label: "Remove".into(),
        style: "ghost".into(),
        probe: format!("remove:{}", text(account, "id")),
        ..gates::action()
    };
    let refuse = |code: &str| Action {
        act: "refuse".into(),
        value: format!("{}\n{code}", text(account, "id")),
        enabled: true,
        refused: true,
        tip: refusal_tip(code).into(),
        ..fields.clone()
    };
    if protected_profile {
        return refuse("account_protected");
    }
    let gate = gates::gate(entry, GateKind::Remove, provider);
    if !gate.live {
        return Action {
            enabled: false,
            coming: gate.coming,
            tip: gate.reason,
            ..fields
        };
    }
    let Some(reg) = registry else {
        return Action {
            enabled: false,
            tip: "Checking whether it can be removed".into(),
            ..fields
        };
    };
    let remove_refusal = reg
        .get("removeRefusal")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if remove_refusal == "unavailable" {
        return Action {
            enabled: false,
            tip: "Could not check whether this account can be removed. Try again after the next refresh."
                .into(),
            ..fields
        };
    }
    let actions = reg.get("actions");
    if actions
        .and_then(|actions| actions.get("remove"))
        .and_then(Value::as_bool)
        != Some(true)
    {
        return gates::gated(
            fields,
            &Gate {
                live: false,
                coming: true,
                reason: format!(
                    "Removing this {} account from the dashboard is not on this server yet.",
                    provider_name(provider)
                ),
            },
            "",
        );
    }
    if !remove_refusal.is_empty() {
        return refuse(remove_refusal);
    }
    let credential = reg
        .get("credential")
        .map(|credential| text(credential, "kind"));
    if provider == "opencode-go" && credential == Some("discover") {
        return Action {
            enabled: true,
            tip:
                "Remove stops reading every stored key no account names. No stored key is deleted."
                    .into(),
            ..fields
        };
    }
    if provider == "opencode-go" && credential == Some("stored-key") {
        return Action {
            enabled: true,
            tip: "Remove hides this discovered key in AI Account Center. The other app keeps its key."
                .into(),
            ..fields
        };
    }
    let kind = crate::accounts::kinds::account_kind(provider)
        .map(|kind| kind.kind)
        .unwrap_or_default();
    Action {
        enabled: true,
        tip: remaining_tip(kind).into(),
        ..fields
    }
}

fn has_open_code_wallet(account: &Value) -> bool {
    account
        .get("windows")
        .and_then(Value::as_array)
        .is_some_and(|windows| {
            windows.iter().any(|window| {
                window
                    .get("key")
                    .and_then(Value::as_str)
                    .is_some_and(|key| key == "zen-balance")
            })
        })
}

fn has_wallet_session(account: &Value) -> bool {
    has_open_code_wallet(account)
        || account
            .get("capabilities")
            .and_then(|capabilities| capabilities.get("openCodeWalletSession"))
            .and_then(Value::as_bool)
            == Some(true)
}

fn open_code_wallet_actions(provider: &str, account: &Value, entry: Option<&Value>) -> Vec<Action> {
    if provider != "opencode-go" {
        return Vec::new();
    }
    let Some(ws) = gates::web_session_gate(entry, provider) else {
        return Vec::new();
    };
    let pasted = has_wallet_session(account);
    let fields = Action {
        act: "paste-session".into(),
        value: text(account, "id").into(),
        label: if pasted {
            "Reconnect wallet".into()
        } else {
            "Paste wallet session".into()
        },
        icon: "key".into(),
        style: if pasted { "accent-line" } else { "ghost" }.into(),
        probe: format!("paste-session:{}", text(account, "id")),
        ..gates::action()
    };
    let mut list = vec![gates::gated(
        fields,
        &ws,
        "Paste an opencode.ai/console Cookie header once on a trusted connection for Zen prepaid wallet balance; never shown again.",
    )];
    if pasted {
        list.push(Action {
            act: "remove-wallet".into(),
            value: text(account, "id").into(),
            label: "Remove wallet".into(),
            icon: "close".into(),
            style: "ghost".into(),
            probe: format!("remove-wallet:{}", text(account, "id")),
            enabled: true,
            tip: "Remove this account\u{2019}s pasted console session. The API key is not changed."
                .into(),
            ..gates::action()
        });
    }
    list
}

pub fn row_actions(
    provider: &str,
    account: &Value,
    data: &Value,
    ctx: &Ctx,
    clock: &Clock,
) -> Vec<Action> {
    let _ = clock;
    let Some(def) = crate::accounts::kinds::account_kind(provider) else {
        return Vec::new();
    };
    let entry = gates::provider_entry(data, provider);
    let id = text(account, "id");
    let registry = ctx.registry_row(id);
    let remove_refusal = registry
        .and_then(|reg| reg.get("removeRefusal"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    match def.kind {
        "desktop" => {
            let profile_id = account
                .get("capabilities")
                .map(|capabilities| text(capabilities, "claudeProfileId"))
                .unwrap_or_default();
            let meta = launcher(ctx, profile_id);
            let needs: Vec<&str> = account
                .get("signInNeeded")
                .and_then(Value::as_array)
                .map(|list| list.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let open = |target: &str, label: &str, platform: &str| {
                let can = can_open(ctx, profile_id, target);
                let sign_in = can && needs.contains(&target);
                let who = {
                    let email = text(account, "email");
                    if email.is_empty() {
                        "this profile".to_string()
                    } else {
                        email.to_string()
                    }
                };
                Action {
                    act: "launch".into(),
                    value: format!("{profile_id}:{target}"),
                    label: label.into(),
                    platform: platform.into(),
                    enabled: LIVE && can && !profile_id.is_empty(),
                    probe: format!("open-{target}:{id}"),
                    style: if sign_in { "accent-line" } else { "default" }.into(),
                    tip: if !can {
                        format!("Open on {label} is not set up for this profile")
                    } else if sign_in {
                        format!(
                            "Claude Desktop needs a sign-in on {label}. Open shows the Claude Desktop sign-in window for {who}; sign in once on that computer. Claude Code sign-ins are checked separately."
                        )
                    } else {
                        format!(
                            "Open {who} in its own Claude profile on {label}, to use it or sign in again"
                        )
                    },
                    ..gates::action()
                }
            };
            let protected = claude_default_profile(meta)
                || remove_refusal == "account_protected"
                || remove_refusal == "account_default";
            let mut actions = vec![
                open("mac", "Mac", "apple"),
                open("windows", "Windows", "windows"),
            ];
            let own_needed = aac_own_sign_in_needed(account);
            let gate = gates::gate(entry, GateKind::SignInAgain, provider);
            let row_sign_in = registry
                .and_then(|reg| reg.get("actions"))
                .and_then(|actions| actions.get("signInAgain"))
                .and_then(Value::as_bool);
            let row_can_sign_in = !id.is_empty()
                && row_sign_in != Some(false)
                && (!text(account, "email").is_empty() || row_sign_in == Some(true) || own_needed);
            if own_needed || (gate.live && row_can_sign_in) {
                let fields = Action {
                    act: "signin-again".into(),
                    value: id.into(),
                    label: "Sign in again".into(),
                    icon: "login".into(),
                    probe: format!("signin-again:{id}"),
                    ..gates::action()
                };
                let again = if !gate.live {
                    gates::gated(fields, &gate, "")
                } else {
                    Action {
                        enabled: registry.is_some() && row_can_sign_in,
                        style: if own_needed { "accent-line" } else { "default" }.into(),
                        tip: if own_needed {
                            "AI Account Center\u{2019}s own Claude sign-in needs you again. Signing in reconnects it; your Claude Code and desktop logins are not touched."
                        } else {
                            "Set up or reconnect AI Account Center\u{2019}s own Claude sign-in on Ubuntu. Your Claude Code and desktop logins are not touched."
                        }
                        .into(),
                        ..fields
                    }
                };
                actions.push(again);
            }
            actions.push(remove_control(
                provider, account, registry, entry, protected,
            ));
            actions
        }
        "device" => {
            let gate = gates::gate(entry, GateKind::SignInAgain, provider);
            let fields = Action {
                act: "signin-again".into(),
                value: id.into(),
                label: "Sign in again".into(),
                icon: "login".into(),
                probe: format!("signin-again:{id}"),
                ..gates::action()
            };
            let again = if !gate.live {
                gates::gated(fields, &gate, "")
            } else if registry
                .and_then(|reg| reg.get("actions"))
                .and_then(|actions| actions.get("signInAgain"))
                .and_then(Value::as_bool)
                == Some(false)
            {
                Action {
                    enabled: false,
                    tip: "A sign-in is not possible for this account now.".into(),
                    ..fields
                }
            } else {
                Action {
                    enabled: true,
                    tip: if boolean(account, "isActive") {
                        "Run the device-code login for this profile again; the live login on Ubuntu is renewed too, and its history stays.".into()
                    } else {
                        "Run the device-code login for this profile again; its history stays."
                            .into()
                    },
                    ..fields
                }
            };
            vec![
                again,
                remove_control(provider, account, registry, entry, false),
            ]
        }
        "cli" => {
            let fields = Action {
                act: "signin-again".into(),
                value: id.into(),
                label: "Sign in again".into(),
                icon: "login".into(),
                probe: format!("signin-again:{id}"),
                ..gates::action()
            };
            let is_live = remove_refusal == "account_active" || antigravity_selected(account, ctx);
            let signin = match registry {
                None => Action {
                    enabled: false,
                    tip: "Checking what this account can do".into(),
                    ..fields
                },
                Some(reg)
                    if reg
                        .get("actions")
                        .and_then(|actions| actions.get("signInAgain"))
                        .and_then(Value::as_bool)
                        != Some(true) =>
                {
                    Action {
                        enabled: false,
                        tip: "Signing in is not possible for this account now.".into(),
                        ..fields
                    }
                }
                Some(_) => Action {
                    enabled: true,
                    tip: if is_live {
                        "Sign in again on Ubuntu; the live Antigravity login there is renewed too, and its history stays.".into()
                    } else {
                        "Sign in from a terminal on Ubuntu; the dashboard shows the command in a panel below.".into()
                    },
                    ..fields
                },
            };
            vec![
                signin,
                remove_control(provider, account, registry, entry, false),
            ]
        }
        "apikey" => {
            let wallet = open_code_wallet_actions(provider, account, entry);
            let key_entry = if registry.is_none() {
                super::stored_key_entry(account, ctx)
            } else {
                None
            };
            let credential_kind = registry
                .and_then(|reg| reg.get("credential"))
                .map(|credential| text(credential, "kind"));
            let stored_key_credential = credential_kind == Some("stored-key");
            let stored_key = stored_key_credential
                .then_some(registry)
                .flatten()
                .map(|reg| (reg, false))
                .or_else(|| {
                    key_entry
                        .as_deref()
                        .and_then(|parent| ctx.registry_row(parent))
                        .map(|parent| (parent, true))
                });
            if let Some((stored, from_entry)) = stored_key {
                let host = host_label(account);
                let unnamed = if from_entry {
                    super::stored_key_count(key_entry.as_deref().unwrap_or_default(), data, ctx)
                } else {
                    1
                };
                let server_row = stored_key_credential;
                if !server_row {
                    let check = Action {
                        act: "recheck".into(),
                        value: id.into(),
                        label: "Re-check".into(),
                        icon: "refresh".into(),
                        probe: format!("recheck:{id}"),
                        ..gates::action()
                    };
                    let live = LIVE
                        && stored
                            .get("actions")
                            .and_then(|actions| actions.get("recheck"))
                            .and_then(Value::as_bool)
                            != Some(false);
                    let recheck = if live {
                        Action {
                            enabled: true,
                            tip: "Read this stored key again now.".into(),
                            ..check
                        }
                    } else {
                        Action {
                            enabled: false,
                            tip: "Re-check is not available for this account.".into(),
                            ..check
                        }
                    };
                    let mut list = vec![recheck];
                    list.extend(wallet);
                    list.push(Action {
                        kind: "icon".into(),
                        act: "remove".into(),
                        value: id.into(),
                        icon: "trash".into(),
                        label: "Remove".into(),
                        style: "ghost".into(),
                        probe: format!("remove:{id}"),
                        enabled: false,
                        tip: format!(
                            "Stored on {host} outside the dashboard (OMP, OpenCode or the environment). Remove it there to stop reading it.{}",
                            if unnamed > 1 {
                                " Removing it here would stop reading every stored key no account names."
                            } else {
                                ""
                            }
                        ),
                        ..gates::action()
                    });
                    return list;
                }
                let gate = gates::gate(entry, GateKind::ReplaceKey, provider);
                let fields = Action {
                    act: "replace-key".into(),
                    value: id.into(),
                    label: "Replace key".into(),
                    icon: "key".into(),
                    style: "accent-line".into(),
                    probe: format!("replace-key:{id}"),
                    ..gates::action()
                };
                let replace = if !gate.live {
                    gates::gated(fields, &gate, "")
                } else if stored
                    .get("actions")
                    .and_then(|actions| actions.get("replaceKey"))
                    .and_then(Value::as_bool)
                    != Some(true)
                {
                    Action {
                        enabled: false,
                        tip: "Replacing this key is not possible now.".into(),
                        ..fields
                    }
                } else {
                    Action {
                        enabled: true,
                        tip: "Store a new key in AI Account Center for this account; it is checked first, and the key in the other app is never changed.".into(),
                        ..fields
                    }
                };
                let mut list = vec![replace];
                list.extend(wallet);
                list.push(remove_control(provider, account, registry, entry, false));
                return list;
            }
            if credential_kind.is_some_and(|kind| kind != "aac-key") {
                let check = Action {
                    act: "recheck".into(),
                    value: id.into(),
                    label: "Re-check".into(),
                    icon: "refresh".into(),
                    probe: format!("recheck:{id}"),
                    ..gates::action()
                };
                let live = LIVE
                    && registry
                        .and_then(|reg| reg.get("actions"))
                        .and_then(|actions| actions.get("recheck"))
                        .and_then(Value::as_bool)
                        != Some(false);
                let recheck = if live {
                    Action {
                        enabled: true,
                        tip: "Read the session again now.".into(),
                        ..check
                    }
                } else {
                    Action {
                        enabled: false,
                        tip: "Re-check is not available for this account.".into(),
                        ..check
                    }
                };
                let mut list = vec![recheck];
                list.extend(wallet);
                list.push(remove_control(provider, account, registry, entry, false));
                return list;
            }
            let gate = gates::gate(entry, GateKind::ReplaceKey, provider);
            let fields = Action {
                act: "replace-key".into(),
                value: id.into(),
                label: "Replace key".into(),
                icon: "key".into(),
                style: "accent-line".into(),
                probe: format!("replace-key:{id}"),
                ..gates::action()
            };
            let replace = if !gate.live {
                gates::gated(fields, &gate, "")
            } else {
                match registry {
                    None => Action {
                        enabled: false,
                        tip: "Checking what this account can do".into(),
                        ..fields
                    },
                    Some(reg)
                        if reg
                            .get("actions")
                            .and_then(|actions| actions.get("replaceKey"))
                            .and_then(Value::as_bool)
                            != Some(true) =>
                    {
                        Action {
                            enabled: false,
                            tip: "Replacing this key is not possible now.".into(),
                            ..fields
                        }
                    }
                    Some(_) => Action {
                        enabled: true,
                        tip: "Store a new key; it is checked first and the old one stays if it is refused."
                            .into(),
                        ..fields
                    },
                }
            };
            let mut list = vec![replace];
            list.extend(wallet);
            list.push(remove_control(provider, account, registry, entry, false));
            list
        }
        "browser" => {
            if let Some(ws) = gates::web_session_gate(entry, provider) {
                let reconnect = text(account, "status") == "needs_sign_in";
                let fields = Action {
                    act: "paste-session".into(),
                    value: provider.into(),
                    label: if reconnect {
                        "Reconnect session".into()
                    } else {
                        "Paste session".into()
                    },
                    icon: "key".into(),
                    style: if reconnect { "accent-line" } else { "default" }.into(),
                    probe: format!("paste-session:{provider}"),
                    ..gates::action()
                };
                return vec![
                    gates::gated(
                        fields,
                        &ws,
                        "Paste a fresh Qwen console Cookie header; stored privately and never shown again.",
                    ),
                    remove_control(provider, account, registry, entry, false),
                ];
            }
            let fields = Action {
                act: "signin".into(),
                value: id.into(),
                label: "Sign in again".into(),
                icon: "login".into(),
                probe: format!("signin:{id}"),
                ..gates::action()
            };
            let gate = gates::gate(entry, GateKind::SignInAgain, provider);
            let can_sign_in = registry
                .and_then(|reg| reg.get("actions"))
                .and_then(|actions| actions.get("signInAgain"))
                .and_then(Value::as_bool)
                != Some(false);
            let signin = if gate.live && can_sign_in {
                Action {
                    enabled: registry.is_some(),
                    tip: "Open the console in the browser with the extension and sign in there; then re-check.".into(),
                    ..fields
                }
            } else {
                let gate = if gate.live {
                    Gate {
                        live: false,
                        coming: false,
                        reason: "Signing in is not possible for this account now.".into(),
                    }
                } else {
                    gate
                };
                gates::gated(fields, &gate, "")
            };
            vec![
                signin,
                remove_control(provider, account, registry, entry, false),
            ]
        }
        "app" => {
            if provider == "muse"
                && let Some(ws) = gates::web_session_gate(entry, provider)
            {
                let reconnect = text(account, "status") == "needs_sign_in";
                let fields = Action {
                    act: "paste-session".into(),
                    value: provider.into(),
                    label: if reconnect {
                        "Reconnect session".into()
                    } else {
                        "Paste session".into()
                    },
                    icon: "key".into(),
                    style: if reconnect { "accent-line" } else { "default" }.into(),
                    probe: format!("paste-session:{provider}"),
                    ..gates::action()
                };
                return vec![
                    gates::gated(
                        fields,
                        &ws,
                        "Paste a dev.meta.ai portal Cookie header; stored privately and never shown again.",
                    ),
                    remove_control(provider, account, registry, entry, false),
                ];
            }
            vec![
                Action {
                    kind: "quiet".into(),
                    label: "Session from the app".into(),
                    ..gates::action()
                },
                remove_control(provider, account, registry, entry, false),
            ]
        }
        _ => Vec::new(),
    }
}

pub fn foot_actions(
    provider: &str,
    accounts: &[Value],
    data: &Value,
    ctx: &Ctx,
    clock: &Clock,
) -> Vec<Action> {
    let _ = clock;
    let Some(def) = crate::accounts::kinds::account_kind(provider) else {
        return Vec::new();
    };
    let entry = gates::provider_entry(data, provider);
    let label = provider_name(provider);
    let flow_open = ctx.flow(provider).is_some();
    let add = gates::gate(entry, GateKind::Add, provider);
    match def.kind {
        "desktop" | "device" | "cli" => {
            let fields = Action {
                act: "add".into(),
                value: provider.into(),
                label: "Add account".into(),
                icon: "plus".into(),
                style: "primary".into(),
                probe: format!("add:{provider}"),
                enabled: !flow_open,
                ..gates::action()
            };
            let tip = if provider == "claude" {
                "Create a new Claude desktop profile on Mac and Windows, then sign in inside the app."
            } else if provider == "codex" {
                "Start a device-code sign-in for a new Codex profile; you approve a short code in any browser."
            } else {
                "Run the Antigravity CLI login on Ubuntu under supervision."
            };
            vec![gates::gated(fields, &add, tip)]
        }
        "app" | "browser" => {
            let first = accounts.first();
            let registry = first.and_then(|account| ctx.registry_row(text(account, "id")));
            let ws = if provider == "qwen" || provider == "muse" {
                gates::web_session_gate(entry, provider)
            } else {
                None
            };
            let sign_in_gate = match first {
                Some(_) => gates::gate(entry, GateKind::SignInAgain, provider),
                None => add.clone(),
            };
            let signin = match ws {
                Some(ws) => {
                    let needs = first
                        .map(|account| text(account, "status") == "needs_sign_in")
                        .unwrap_or(false);
                    gates::gated(
                        Action {
                            act: "paste-session".into(),
                            value: provider.into(),
                            label: if needs {
                                "Reconnect session"
                            } else {
                                "Paste session"
                            }
                            .into(),
                            icon: "key".into(),
                            style: "primary".into(),
                            probe: format!("paste-session:{provider}"),
                            ..gates::action()
                        },
                        &ws,
                        if provider == "qwen" {
                            "Paste a Qwen console Cookie header once on a trusted connection; never shown again."
                        } else {
                            "Paste a dev.meta.ai Cookie header once on a trusted connection for Muse Code portal quota; never shown again."
                        },
                    )
                }
                None => {
                    let tip = if provider == "muse" {
                        "Start a device-code sign-in on the Mac; approve a code in any browser, then Sync in the Brave extension.".to_string()
                    } else if provider == "cursor" {
                        "Sign in inside Cursor on any computer the dashboard reads, then re-check. The dashboard uses whichever of those computers is signed in.".to_string()
                    } else if def.kind == "browser" {
                        "Open the console in the browser with the extension and sign in there; then re-check.".to_string()
                    } else {
                        format!("Open {label} on its computer and sign in there; then re-check.")
                    };
                    gates::gated(
                        Action {
                            act: "session-signin".into(),
                            value: provider.into(),
                            label: "Sign in".into(),
                            icon: if def.kind == "browser" {
                                "globe"
                            } else {
                                "login"
                            }
                            .into(),
                            probe: format!("session-signin:{provider}"),
                            ..gates::action()
                        },
                        &sign_in_gate,
                        &tip,
                    )
                }
            };
            let recheck_gate = match first {
                Some(_) => match registry {
                    Some(reg)
                        if reg
                            .get("actions")
                            .and_then(|actions| actions.get("recheck"))
                            .and_then(Value::as_bool)
                            == Some(true) =>
                    {
                        Gate {
                            live: true,
                            coming: false,
                            reason: String::new(),
                        }
                    }
                    Some(_) => Gate {
                        live: false,
                        coming: false,
                        reason: "Re-check is not available for this account.".into(),
                    },
                    None => gates::gate(entry, GateKind::Recheck, provider),
                },
                None => Gate {
                    live: false,
                    coming: false,
                    reason: format!("Sign in first; there is no {label} account to check yet."),
                },
            };
            let value = first
                .map(|account| text(account, "id").to_string())
                .unwrap_or_else(|| provider.to_string());
            let recheck = gates::gated(
                Action {
                    act: "recheck".into(),
                    value: value.clone(),
                    label: "Re-check".into(),
                    icon: "refresh".into(),
                    probe: format!("recheck:{provider}"),
                    busy: ctx.busy_act == format!("recheck:{value}"),
                    ..gates::action()
                },
                &recheck_gate,
                "Read the session again now.",
            );
            vec![signin, recheck]
        }
        "apikey" => {
            let name = provider_label(provider);
            let fields = if accounts.is_empty() {
                Action {
                    act: "add-key".into(),
                    value: provider.into(),
                    label: format!("Add {} {name} key", article(&name)),
                    icon: "key".into(),
                    style: "primary".into(),
                    probe: format!("add-key:{provider}"),
                    ..gates::action()
                }
            } else {
                Action {
                    act: "add-key".into(),
                    value: provider.into(),
                    label: format!("Add another {name} key"),
                    icon: "plus".into(),
                    style: "ghost".into(),
                    probe: format!("add-key:{provider}"),
                    ..gates::action()
                }
            };
            vec![gates::gated(
                fields,
                &add,
                "Each key becomes its own account; the key is stored on the dashboard computer and never shown again.",
            )]
        }
        _ => Vec::new(),
    }
}

fn provider_label(provider: &str) -> String {
    super::provider_label(provider)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn stub_parse(value: &str) -> Option<f64> {
        match value {
            "2026-11-14T11:55:00Z" => Some(1_763_121_540_000.0),
            "2026-11-14T11:30:00Z" => Some(1_763_118_700_000.0),
            _ => None,
        }
    }

    fn stub_format(ms: f64, _options: &[(&'static str, &'static str)], _zone: &str) -> String {
        format!("{ms:.0}")
    }

    fn clock(now: f64) -> Clock {
        Clock {
            now,
            zone: "America/New_York".into(),
            format: stub_format,
            parse: stub_parse,
        }
    }

    fn ctx() -> Ctx {
        Ctx {
            now: 1_763_121_600_000.0,
            zone: "America/New_York".into(),
            ..Ctx::default()
        }
    }

    #[test]
    fn a_normal_reading_has_no_status_word_but_says_when_it_was_sampled() {
        let account = json!({
            "id": "codex:work", "provider": "codex", "status": "ok",
            "sampledAt": "2026-11-14T11:55:00Z"
        });
        let (word, sampled, why, tip) =
            row_status("codex", &account, None, &clock(1_763_121_600_000.0));
        assert_eq!(word, "");
        assert_eq!(sampled, "sampled 1m ago");
        assert_eq!(why, "");
        assert!(tip.starts_with("Last reading 1763121540000"));
        let (word, _, _, _) = row_status(
            "codex",
            &json!({
                "status": "ok", "sampledAt": "2026-11-14T11:30:00Z"
            }),
            None,
            &clock(1_763_121_600_000.0),
        );
        assert_eq!(word, "Stale");
    }

    #[test]
    fn the_three_lifecycle_states_and_the_cached_pasted_session_say_their_own_words() {
        let pending =
            json!({ "status": "needs_sign_in", "lifecycle": { "state": "pending_sign_in" } });
        let (word, sampled, _, _) =
            row_status("codex", &pending, None, &clock(1_763_121_600_000.0));
        assert_eq!(word, "Needs sign-in");
        assert_eq!(sampled, "waiting for the first reading");
        let running = json!({ "status": "needs_sign_in" });
        let registry = json!({ "lifecycle": { "state": "signing_in" } });
        let (word, sampled, _, _) = row_status(
            "codex",
            &running,
            Some(&registry),
            &clock(1_763_121_600_000.0),
        );
        assert_eq!(
            (word.as_str(), sampled.as_str()),
            ("Signing in", "sign-in running")
        );
        let pasted = json!({
            "status": "needs_sign_in", "source": "Pasted console session",
            "sampledAt": "2026-11-14T11:55:00Z", "windows": [{}]
        });
        let (word, _, _, tip) = row_status("qwen", &pasted, None, &clock(1_763_121_600_000.0));
        assert_eq!(word, "Needs sign-in \u{b7} cached");
        assert!(tip.ends_with(", from the cache"));
        let claude = json!({ "status": "ok", "provider": "claude", "signInNeeded": ["windows"] });
        let (word, _, _, _) = row_status("claude", &claude, None, &clock(1_763_121_600_000.0));
        assert_eq!(word, "Sign-in needed on Windows");
        let own_only = json!({
            "status": "ok", "provider": "claude",
            "aacOwnSignInNeeded": ["aac-own-login:Z2lhbWw"]
        });
        let (word, _, _, _) = row_status("claude", &own_only, None, &clock(1_763_121_600_000.0));
        assert_eq!(word, "AI Account Center sign-in needed");
        let both = json!({
            "status": "ok", "provider": "claude", "signInNeeded": ["mac"],
            "aacOwnSignInNeeded": ["aac-own-login:Z2lhbWw"]
        });
        let (word, _, _, _) = row_status("claude", &both, None, &clock(1_763_121_600_000.0));
        assert_eq!(
            word,
            "Sign-in needed on Mac \u{b7} AI Account Center sign-in needed"
        );
    }

    #[test]
    fn an_unavailable_codex_row_shows_why_its_fallback_check_failed() {
        for message in [
            "The list of fallback computers for Codex could not be read.",
            "Codex logins could not be checked on these fallback computers: Nas1, Lab (lab-b).",
        ] {
            let account = json!({
                "id": "codex:work", "provider": "codex", "platform": "ubuntu",
                "source": "Codex T3 login on Ubuntu", "status": "unavailable",
                "message": message, "windows": [], "fetchedAt": null, "sampledAt": null
            });
            let (word, sampled, why, tip) =
                row_status("codex", &account, None, &clock(1_763_121_600_000.0));
            assert_eq!(
                (word.as_str(), sampled.as_str(), why.as_str(), tip.as_str()),
                ("Unavailable", "", message, message)
            );
        }
    }

    #[test]
    fn codex_rows_offer_sign_in_again_and_remove_from_the_servers_answers() {
        let data = json!({ "providers": [{
            "id": "codex",
            "capabilities": { "signInAgain": true, "remove": true }
        }] });
        let account =
            json!({ "id": "codex:other", "provider": "codex", "email": "two@example.com" });
        let mut context = ctx();
        context.registry = json!({ "accounts": [
            { "id": "codex:other", "actions": { "signInAgain": true, "remove": true } }
        ] });
        let actions = row_actions(
            "codex",
            &account,
            &data,
            &context,
            &clock(1_763_121_600_000.0),
        );
        assert_eq!(actions.len(), 2);
        assert_eq!(actions[0].act, "signin-again");
        assert!(actions[0].enabled);
        assert!(actions[0].tip.contains("history stays"));
        assert_eq!(actions[1].act, "remove");
        assert!(actions[1].enabled);
        let live = json!({ "id": "codex:live", "provider": "codex", "isActive": true });
        let mut context = ctx();
        context.registry = json!({ "accounts": [
            { "id": "codex:live", "removeRefusal": "account_active", "actions": { "remove": true, "signInAgain": true } }
        ] });
        let actions = row_actions("codex", &live, &data, &context, &clock(1_763_121_600_000.0));
        assert!(
            actions[0]
                .tip
                .contains("live login on Ubuntu is renewed too")
        );
        assert_eq!(actions[1].act, "refuse");
        assert_eq!(actions[1].value, "codex:live\naccount_active");
        assert!(actions[1].refused && actions[1].enabled);
        assert!(actions[1].tip.contains("live login"));
    }

    #[test]
    fn a_missing_capability_is_coming_and_never_clickable() {
        let data = json!({ "providers": [{ "id": "codex", "capabilities": {} }] });
        let account = json!({ "id": "codex:a", "provider": "codex" });
        let actions = row_actions(
            "codex",
            &account,
            &data,
            &ctx(),
            &clock(1_763_121_600_000.0),
        );
        assert!(!actions[0].enabled);
        assert!(actions[0].coming);
        assert_eq!(actions[0].tip, "Not on this server yet.");
        assert!(!actions[1].enabled);
        assert!(actions[1].coming);
        assert!(actions[1].tip.contains("Removing Codex accounts"));
    }

    #[test]
    fn claude_rows_open_on_each_computer_and_the_default_profile_is_refused() {
        let data = json!({ "providers": [{ "id": "claude", "capabilities": { "remove": true } }] });
        let account = json!({
            "id": "claude:work", "provider": "claude", "email": "me@example.com",
            "capabilities": { "claudeProfileId": "work" }, "signInNeeded": ["mac"]
        });
        let mut context = ctx();
        context.profiles = vec![json!({
            "id": "work",
            "mac": { "canOpen": true, "isDefault": true, "profilePath": "/x/Claude" },
            "windows": { "canOpen": false, "launchUri": "ccs-claude://launch/work" }
        })];
        context.registry = json!({ "accounts": [
            { "id": "claude:work", "actions": { "remove": true } }
        ] });
        let actions = row_actions(
            "claude",
            &account,
            &data,
            &context,
            &clock(1_763_121_600_000.0),
        );
        assert_eq!(actions.len(), 3);
        assert!(actions[0].enabled && actions[0].style == "accent-line");
        assert!(actions[0].tip.contains("needs a sign-in on Mac"));
        assert!(!actions[1].enabled);
        assert!(actions[1].tip.contains("not set up"));
        assert_eq!(actions[2].act, "refuse");
        assert_eq!(actions[2].value, "claude:work\naccount_protected");
        assert!(claude_default_profile(context.profiles_row("work")));
    }

    #[test]
    fn apikey_rows_offer_replace_the_wallet_and_remove() {
        let data = json!({ "providers": [{ "id": "opencode-go", "capabilities": {
            "replaceKey": true, "remove": true, "webSession": true
        } }] });
        let account = json!({
            "id": "opencode-go:acct:0123abcd", "provider": "opencode-go",
            "windows": [{ "key": "zen-balance" }]
        });
        let mut context = ctx();
        context.registry = json!({ "accounts": [{
            "id": "opencode-go:acct:0123abcd",
            "credential": { "kind": "aac-key", "last4": "9f2c" },
            "actions": { "replaceKey": true, "remove": true }
        }] });
        let actions = row_actions(
            "opencode-go",
            &account,
            &data,
            &context,
            &clock(1_763_121_600_000.0),
        );
        assert_eq!(actions.len(), 4);
        assert_eq!(actions[0].act, "replace-key");
        assert!(actions[0].enabled);
        assert_eq!(actions[1].act, "paste-session");
        assert_eq!(actions[1].label, "Reconnect wallet");
        assert_eq!(actions[2].act, "remove-wallet");
        assert!(actions[2].enabled);
        assert_eq!(actions[3].act, "remove");
    }

    #[test]
    fn the_footer_add_control_is_gated_and_the_api_key_label_counts() {
        let data = json!({ "providers": [{ "id": "claude", "capabilities": { "add": true } }] });
        let foot = foot_actions("claude", &[], &data, &ctx(), &clock(1_763_121_600_000.0));
        assert_eq!(foot.len(), 1);
        assert!(foot[0].enabled);
        assert_eq!(foot[0].probe, "add:claude");
        assert!(
            foot[0]
                .tip
                .starts_with("Create a new Claude desktop profile")
        );

        let data = json!({ "providers": [{ "id": "zai", "capabilities": { "add": true } }] });
        let none = foot_actions("zai", &[], &data, &ctx(), &clock(1_763_121_600_000.0));
        assert_eq!(none[0].label, "Add a Z.ai Coding Plan key");
        let some = foot_actions(
            "zai",
            &[json!({ "id": "zai:a" })],
            &data,
            &ctx(),
            &clock(1_763_121_600_000.0),
        );
        assert_eq!(some[0].label, "Add another Z.ai Coding Plan key");
    }

    #[test]
    fn claude_rows_offer_own_sign_in_again_for_setup_and_highlight_when_needed() {
        let data = json!({ "providers": [{ "id": "claude", "capabilities": { "remove": true, "signInAgain": true } }] });
        let mut context = ctx();
        context.profiles = vec![json!({
            "id": "work",
            "mac": { "canOpen": true, "isDefault": true, "profilePath": "/x/Claude" },
            "windows": { "canOpen": true, "launchUri": "ccs-claude://launch/work" }
        })];
        context.registry = json!({ "accounts": [
            { "id": "claude:work", "actions": { "remove": true, "signInAgain": true } },
            { "id": "claude:unbound", "actions": { "remove": true, "signInAgain": false } }
        ] });
        let own_dead = json!({
            "id": "claude:work", "provider": "claude", "email": "me@example.com",
            "capabilities": { "claudeProfileId": "work" },
            "aacOwnSignInNeeded": ["aac-own-login:Z2lhbWw"]
        });
        let actions = row_actions(
            "claude",
            &own_dead,
            &data,
            &context,
            &clock(1_763_121_600_000.0),
        );
        let again = actions
            .iter()
            .find(|action| action.act == "signin-again")
            .expect("own sign-in again action");
        assert!(again.enabled, "{actions:?}");
        assert_eq!(again.style, "accent-line", "{actions:?}");
        assert!(again.tip.contains("own Claude sign-in needs you again"));

        let healthy = json!({
            "id": "claude:work", "provider": "claude", "email": "me@example.com",
            "capabilities": { "claudeProfileId": "work" }
        });
        let actions = row_actions(
            "claude",
            &healthy,
            &data,
            &context,
            &clock(1_763_121_600_000.0),
        );
        let setup = actions
            .iter()
            .find(|action| action.act == "signin-again")
            .expect("initial setup sign-in again action");
        assert!(setup.enabled, "{actions:?}");
        assert_eq!(setup.style, "default", "{actions:?}");
        assert!(setup.tip.contains("Set up or reconnect"));

        let cannot_sign_in = json!({
            "id": "claude:unbound", "provider": "claude",
            "capabilities": { "claudeProfileId": "unbound" }
        });
        let actions = row_actions(
            "claude",
            &cannot_sign_in,
            &data,
            &context,
            &clock(1_763_121_600_000.0),
        );
        assert!(
            actions.iter().all(|action| action.act != "signin-again"),
            "rows whose registry disallows signInAgain must not offer Sign in again: {actions:?}"
        );

        let no_email_row = json!({
            "id": "claude:anonymous", "provider": "claude",
            "capabilities": { "claudeProfileId": "anonymous" }
        });
        let actions = row_actions(
            "claude",
            &no_email_row,
            &data,
            &context,
            &clock(1_763_121_600_000.0),
        );
        assert!(
            actions.iter().all(|action| action.act != "signin-again"),
            "unbound rows without email must not offer Sign in again: {actions:?}"
        );
    }

    #[test]
    fn r3neon_h2_ui_fault_claude_row_without_own_needed_offers_signin_again_button() {
        let data = json!({ "providers": [{ "id": "claude", "capabilities": { "remove": true, "signInAgain": true } }] });
        let healthy = json!({
            "id": "claude:work", "provider": "claude", "email": "me@example.com",
            "capabilities": { "claudeProfileId": "work" }
        });
        let mut context = ctx();
        context.registry = json!({ "accounts": [
            { "id": "claude:work", "actions": { "remove": true, "signInAgain": true } }
        ] });
        let actions = row_actions(
            "claude",
            &healthy,
            &data,
            &context,
            &clock(1_763_121_600_000.0),
        );
        assert!(
            actions.iter().any(|a| a.act == "signin-again" && a.enabled),
            "R3-H2 UI: Claude row without aacOwnSignInNeeded offers no Sign in again button for initial setup! actions={actions:?}"
        );
    }

    #[test]
    fn r3neon_h2_ui_neighbor_claude_row_with_own_needed_shows_status_and_button() {
        let data = json!({ "providers": [{ "id": "claude", "capabilities": { "remove": true, "signInAgain": true } }] });
        let account = json!({
            "id": "claude:work", "provider": "claude", "email": "me@example.com",
            "capabilities": { "claudeProfileId": "work" },
            "aacOwnSignInNeeded": ["aac-own-login:Y2xhdWRlOndvcms"]
        });
        let mut context = ctx();
        context.registry = json!({ "accounts": [
            { "id": "claude:work", "actions": { "remove": true, "signInAgain": true } }
        ] });
        let actions = row_actions(
            "claude",
            &account,
            &data,
            &context,
            &clock(1_763_121_600_000.0),
        );
        assert!(
            actions.iter().any(|a| a.act == "signin-again" && a.enabled),
            "{actions:?}"
        );
        let (word, _, _, _) = row_status("claude", &account, None, &clock(1_763_121_600_000.0));
        assert!(word.contains("AI Account Center sign-in needed"), "{word}");
    }
}
