//! Sign-in & connection, the Settings cards and the small word helpers (`public/accounts-view.mjs` `networkView`,
//! `devicesView`, `lifetimeWord`, `signinFacts`, `connectionFacts`, `timezoneView`, `logSourcesView`, `cleanupView`,
//! `installView`).

use super::super::model::{
    Cleanup, Device, Fact, Lifetime, LogSource, LogSources, Network, Signin, Strength, TimeZone,
    Tool,
};
use super::{Clock, Ctx, boolean, date_time, day_word, number, object, text};
use crate::words;
use serde_json::Value;
use std::collections::BTreeMap;

/// The connection line's address label, in `config/words/transport.json`'s words (`crate::transport::label`); any
/// transport other than https or loopback is plain HTTP.
fn transport_text(transport: &str, host: &str) -> String {
    match transport {
        "https" | "loopback" => crate::transport::label(transport, host),
        _ => crate::transport::label("http", host),
    }
}

/// `networkKnown`: a GET /api/auth/network answer that says whether the trust is on.
fn network_known(net: Option<&Value>) -> bool {
    net.and_then(|net| net.get("trustLocalNetwork"))
        .and_then(Value::as_bool)
        .is_some()
}

/// The trusted local network's line, note and switch (`networkView`).
pub fn network_view(
    net: Option<&Value>,
    check: Option<&Value>,
    transport: &str,
    busy_act: &str,
) -> Network {
    let source = match net {
        Some(net) if net.is_object() => net,
        _ => {
            let Some(check) = check.filter(|check| check.is_object()) else {
                return Network {
                    known: false,
                    on: false,
                    line: "Not reported".into(),
                    note: String::new(),
                    act: String::new(),
                    act_label: String::new(),
                    act_enabled: false,
                    tip: String::new(),
                    busy: false,
                };
            };
            // A borrowed shape: the page builds `{ trustLocalNetwork, connection, canTurnOn }` from the check.
            // Building the same object here is cheaper than a second view of the two reads.
            let built = serde_json::json!({
                "trustLocalNetwork": check.get("trustedLocalNetwork").and_then(Value::as_bool) == Some(true),
                "connection": check.get("connection").cloned().unwrap_or(Value::Null),
                "canTurnOn": transport == "loopback",
            });
            return network_from(Some(&built), transport, busy_act);
        }
    };
    network_from(Some(source), transport, busy_act)
}

fn network_from(source: Option<&Value>, transport: &str, busy_act: &str) -> Network {
    let Some(source) = source else {
        return Network::default();
    };
    let on = boolean(source, "trustLocalNetwork");
    let connection = source.get("connection").cloned().unwrap_or(Value::Null);
    let peer = match connection.get("peer").and_then(Value::as_str) {
        Some(peer) if !peer.is_empty() => peer.to_string(),
        _ => "unknown".into(),
    };
    let here = boolean(source, "canTurnOn") || transport == "loopback";
    let proxied = connection.get("proxied").and_then(Value::as_bool) == Some(true);
    let line = if connection.get("trusted").and_then(Value::as_bool) == Some(true) {
        format!("This connection: {peer}, trusted local network")
    } else if here {
        "This connection: this computer".into()
    } else if proxied && transport == "https" {
        format!("This connection: {peer}, encrypted through the HTTPS proxy")
    } else if transport == "https" {
        format!("This connection: {peer}, encrypted")
    } else {
        format!("This connection: {peer}, not trusted")
    };
    let note = if on {
        crate::transport::trusted().to_string()
    } else {
        "Local network trust is off. Password changes, keys, sign-in codes and tray pairing work only on the dashboard computer itself.".into()
    };
    if on {
        return Network {
            known: true,
            on,
            line,
            note,
            act: "network-off".into(),
            act_label: "Turn off".into(),
            act_enabled: true,
            tip: "Stop trusting the local network; it can be turned on again only from the dashboard computer.".into(),
            busy: busy_act == "network",
        };
    }
    if boolean(source, "canTurnOn") {
        return Network {
            known: true,
            on,
            line,
            note,
            act: "network-on".into(),
            act_label: "Turn on".into(),
            act_enabled: true,
            tip: "Trust plain HTTP from your home network and WireGuard addresses for passwords, keys and tray pairing.".into(),
            busy: busy_act == "network",
        };
    }
    Network {
        known: true,
        on,
        line,
        note: format!("{note} Turn it on there, in this section."),
        act: String::new(),
        act_label: String::new(),
        act_enabled: false,
        tip: String::new(),
        busy: false,
    }
}

/// `devicesView`: one paired tray per row.
pub fn devices_view(devices: Option<&Value>, clock: &Clock) -> Vec<Device> {
    let rows = devices
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    rows.iter()
        .filter(|device| device.get("id").is_some_and(Value::is_string))
        .map(|device| {
            let (glyph, where_word) = match text(device, "platform") {
                "mac" => ("apple", "Mac"),
                "windows" => ("windows", "Windows"),
                _ => ("", "Unknown computer"),
            };
            let seen = if super::valid_date(clock, device.get("lastSeenAt").unwrap_or(&Value::Null))
                .is_some()
            {
                let address = text(device, "lastSeenAddress");
                format!(
                    "last seen {}{}",
                    super::relative(clock, text(device, "lastSeenAt")),
                    if address.is_empty() {
                        String::new()
                    } else {
                        format!(" from {address}")
                    }
                )
            } else if super::valid_date(clock, device.get("pairedAt").unwrap_or(&Value::Null))
                .is_some()
            {
                format!(
                    "paired {}, not seen since",
                    super::relative(clock, text(device, "pairedAt"))
                )
            } else {
                "not seen since pairing".into()
            };
            let version = text(device, "appVersion");
            let name = text(device, "name");
            Device {
                id: text(device, "id").into(),
                name: if name.is_empty() {
                    format!("{where_word} tray")
                } else {
                    name.into()
                },
                platform: glyph.into(),
                sub: format!(
                    "{where_word}{} \u{b7} {seen}",
                    if version.is_empty() {
                        String::new()
                    } else {
                        format!(" \u{b7} version {version}")
                    }
                ),
                tip: if super::valid_date(clock, device.get("pairedAt").unwrap_or(&Value::Null))
                    .is_some()
                {
                    format!(
                        "Paired {}{}",
                        date_time(clock, text(device, "pairedAt")),
                        if super::valid_date(
                            clock,
                            device.get("idleExpiresAt").unwrap_or(&Value::Null)
                        )
                        .is_some()
                        {
                            format!(
                                "; signed out if unused until {}",
                                day_word(clock, text(device, "idleExpiresAt"))
                            )
                        } else {
                            String::new()
                        }
                    )
                } else {
                    String::new()
                },
                probe: format!("device:{}", text(device, "id")),
            }
        })
        .collect()
}

/// "30 days", "1 year": the session lifetime in the words Settings offers.
pub fn lifetime_word(days: i64, hours: i64) -> String {
    match days {
        1 => "1 day".into(),
        7 => "7 days".into(),
        30 => "30 days".into(),
        90 => "90 days".into(),
        365 => "1 year".into(),
        _ if hours > 0 && hours % 24 == 0 => lifetime_word(hours / 24, 0),
        _ if hours > 0 => format!("{hours} hours"),
        _ => "7 days".into(),
    }
}

const LIFETIME_OPTIONS: [i64; 5] = [1, 7, 30, 90, 365];

fn integer(value: Option<&Value>) -> Option<i64> {
    value
        .and_then(Value::as_f64)
        .filter(|value| value.fract() == 0.0)
        .map(|value| value as i64)
}

fn default_strength() -> Strength {
    Strength {
        lv: 0,
        pct: 0.0,
        word: String::new(),
        hint: "At least 8 characters. Longer is stronger.".into(),
        matches: false,
    }
}

/// The Dashboard sign-in block (`signinFacts`).
pub fn signin_facts(ctx: &Ctx, clock: &Clock) -> Signin {
    let s = &ctx.signin;
    let session = object(s, "session");
    let hours = integer(session.and_then(|session| session.get("sessionTimeoutHours")))
        .filter(|hours| *hours > 0)
        .or_else(|| Some(ctx.session_hours as i64).filter(|hours| *hours > 0))
        .unwrap_or(168);
    let days = integer(session.and_then(|session| session.get("sessionLifetimeDays")))
        .filter(|days| LIFETIME_OPTIONS.contains(days))
        .or_else(|| {
            (hours % 24 == 0 && LIFETIME_OPTIONS.contains(&(hours / 24))).then_some(hours / 24)
        })
        .unwrap_or(7);
    let lasts = lifetime_word(days, hours);
    let host: &str = if ctx.host.is_empty() {
        "this dashboard"
    } else {
        &ctx.host
    };
    let transport: &str = if ctx.transport.is_empty() {
        "http"
    } else {
        &ctx.transport
    };
    let ends = session
        .and_then(|session| session.get("expiresAt"))
        .filter(|value| super::valid_date(clock, value).is_some())
        .map(|value| super::valid_date(clock, value).unwrap())
        .or_else(|| ctx.signed_in_at.map(|at| at + hours as f64 * 3_600_000.0));
    let others = integer(session.and_then(|session| session.get("otherBrowsers")));
    let env = session
        .map(|session| text(session, "managedBy") == "env")
        .unwrap_or(false);
    let secure = match session {
        Some(session) => boolean(session, "secureTransport"),
        None => boolean(&ctx.check, "secureTransport"),
    };
    let pw = s.get("pw").cloned().unwrap_or(Value::Null);
    let network = network_view(
        s.get("network").filter(|net| net.is_object()),
        Some(&ctx.check),
        transport,
        text(s, "busy"),
    );
    let devices = devices_view(s.get("devices"), clock);
    let paired = s
        .get("devices")
        .is_some_and(Value::is_array)
        .then_some(devices.len());
    let blocked = if env {
        "The password comes from environment variables on the dashboard computer, so it is changed there.".to_string()
    } else if !secure {
        if network.on {
            "This connection is not on your trusted local network, so the password cannot be changed from here.".into()
        } else {
            "Password changes need a trusted connection. Turn on local network trust above from the dashboard computer, or change it there.".into()
        }
    } else {
        String::new()
    };
    let busy = text(s, "busy");
    let others_text = match others {
        None => "Not reported".into(),
        Some(0) => "None signed in".into(),
        Some(n) => format!("{n} signed in"),
    };
    let mut strength = default_strength();
    if let Some(given) = pw.get("strength").filter(|strength| strength.is_object()) {
        if let Some(lv) = integer(given.get("lv")) {
            strength.lv = lv as i32;
        }
        if let Some(pct) = number(given, "pct") {
            strength.pct = pct;
        }
        if given.get("word").is_some() {
            strength.word = text(given, "word").into();
        }
        if given.get("hint").is_some() {
            strength.hint = text(given, "hint").into();
        }
        if given.get("matches").is_some() {
            strength.matches = boolean(given, "matches");
        }
    }
    let password_changed = session
        .and_then(|session| session.get("passwordChangedAt"))
        .filter(|value| super::valid_date(clock, value).is_some());
    Signin {
        username: {
            let name = session
                .map(|session| text(session, "username"))
                .unwrap_or_default();
            if name.is_empty() {
                if ctx.username.is_empty() {
                    "Not reported".into()
                } else {
                    ctx.username.clone()
                }
            } else {
                name.into()
            }
        },
        connection: transport_text(transport, host),
        session: match ends {
            Some(end) if end > clock.now => {
                format!("ends in {}", words::duration((end - clock.now) as i64))
            }
            _ => format!("lasts {lasts}"),
        },
        session_sub: match ends {
            Some(end) if end > clock.now => format!("sessions last {lasts}"),
            _ => String::new(),
        },
        session_tip: match ends {
            Some(end) if end > clock.now => {
                format!(
                    "This session ends {}",
                    super::format_ms(clock, end, super::DATE_TIME)
                )
            }
            _ => format!("Sessions on this dashboard end after {lasts} without use"),
        },
        lifetime: Lifetime {
            value: days.to_string(),
            enabled: session.is_some() && busy != "lifetime",
            busy: busy == "lifetime",
            tip: if session.is_some() {
                "How long a signed-in browser stays signed in without use. Browsers already signed in keep their own session.".into()
            } else {
                "The server did not report the session".into()
            },
        },
        others_text,
        others_enabled: others.is_some_and(|n| n > 0) && busy != "others",
        others_busy: busy == "others",
        others_tip: if others.is_none() {
            "The server did not report other browsers".into()
        } else {
            "Sign out every other browser signed in to this dashboard; this one stays signed in."
                .into()
        },
        password_when: match password_changed {
            Some(_) => format!(
                "changed {}",
                day_word(
                    clock,
                    text(session.unwrap_or(&Value::Null), "passwordChangedAt")
                )
            ),
            None if session.is_some() => "not changed here yet".into(),
            None => String::new(),
        },
        password_can: session.is_some() && blocked.is_empty(),
        password_note: blocked.clone(),
        password_open: boolean(&pw, "open") && blocked.is_empty(),
        password_busy: boolean(&pw, "busy"),
        password_done: boolean(&pw, "done"),
        password_field: text(&pw, "field").into(),
        password_error: text(&pw, "error").into(),
        password_nonce: integer(pw.get("nonce")).unwrap_or(0) as u64,
        password_others: match others {
            Some(n) if n > 0 => format!("({n} signed in)"),
            _ => "(none signed in)".into(),
        },
        strength,
        devices,
        devices_note: if s.get("devices").is_some_and(Value::is_array) {
            "No tray apps are paired. A tray pairs itself the first time you sign in on it.".into()
        } else {
            "The paired-device list could not be read safely.".into()
        },
        devices_known: s.get("devices").is_some_and(Value::is_array),
        revoke_busy: busy.strip_prefix("revoke:").unwrap_or_default().to_string(),
        revoke_all_enabled: (paired.is_none()
            || paired.unwrap_or(0) > 0
            || others.unwrap_or(0) > 0)
            && busy != "all",
        revoke_all_busy: busy == "all",
        sign_out_busy: busy == "logout",
        network,
        pairing_note: vec![
            super::run("How pairing works.", true, ""),
            super::run(
                " Each tray trades the password once, over a trusted connection, for its own device token, so changing the password doesn't break it. A tray keeps its current sign-in until its token works. Revoke a tray to sign it out.",
                false,
                "",
            ),
        ],
    }
}

/// The four connection facts (`connectionFacts`).
pub fn connection_facts(ctx: &Ctx) -> Vec<Fact> {
    let transport: &str = if ctx.transport.is_empty() {
        "http"
    } else {
        &ctx.transport
    };
    let session = ctx
        .signin
        .get("session")
        .filter(|session| session.is_object());
    let days = integer(session.and_then(|session| session.get("sessionLifetimeDays")));
    let hours = integer(session.and_then(|session| session.get("sessionTimeoutHours")))
        .or(Some(ctx.session_hours as i64))
        .unwrap_or(168);
    let trust = match ctx
        .signin
        .get("network")
        .filter(|net| network_known(Some(*net)))
    {
        Some(net) => boolean(net, "trustLocalNetwork"),
        None => boolean(&ctx.check, "trustedLocalNetwork"),
    };
    let value = match transport {
        "https" => "HTTPS".to_string(),
        "loopback" => "This computer only".to_string(),
        _ if trust => "Plain HTTP on your trusted local network".to_string(),
        _ => "Plain HTTP on your network".to_string(),
    };
    vec![
        Fact {
            label: "Dashboard".into(),
            value: if ctx.origin.is_empty() {
                "Unknown".into()
            } else {
                ctx.origin.clone()
            },
            mono: true,
        },
        Fact {
            label: "Transport".into(),
            value,
            mono: false,
        },
        Fact {
            label: "Tray sign-in".into(),
            value: "Device tokens; each paired tray is listed below".into(),
            mono: false,
        },
        Fact {
            label: "Sessions".into(),
            value: format!(
                "end after {} without use",
                lifetime_word(days.unwrap_or(0), hours)
            ),
            mono: false,
        },
    ]
}

/// The time zones Settings offers.
pub const TIME_ZONE_OPTIONS: &[&str] = &[
    "America/New_York",
    "America/Chicago",
    "America/Denver",
    "America/Los_Angeles",
    "America/Anchorage",
    "Pacific/Honolulu",
    "Europe/London",
    "Europe/Paris",
    "Asia/Tokyo",
    "Australia/Sydney",
    "UTC",
];

/// The display time zone control (`timezoneView`).
pub fn timezone_view(prefs: &Value) -> TimeZone {
    let data = object(prefs, "data");
    let value = data
        .and_then(|data| data.get("timeZone"))
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .unwrap_or("America/New_York")
        .to_string();
    let mut options: Vec<String> = Vec::new();
    if !TIME_ZONE_OPTIONS.contains(&value.as_str()) {
        options.push(value.clone());
    }
    options.extend(TIME_ZONE_OPTIONS.iter().map(|zone| (*zone).to_string()));
    TimeZone {
        value,
        options,
        enabled: data.is_some() && text(prefs, "busy") != "timezone",
        busy: text(prefs, "busy") == "timezone",
        tip: "Every displayed time and the analytics day buckets use this zone.".into(),
    }
}

/// The usage-log tools Settings offers (`LOG_SOURCE_TOOLS`).
pub const LOG_SOURCE_TOOLS: &[(&str, &str)] = &[
    ("omp", "OMP"),
    ("muse", "Muse Code"),
    ("zcode", "zcode"),
    ("claude-code", "Claude Code"),
    ("codex", "Codex"),
    ("jsonl", "Generic JSONL"),
];

/// The computers the registry holds, in `computers.json`'s own order.
pub const HOST_IDS: &[&str] = &[
    "ubuntu", "mac", "windows", "nas1", "alexis", "odroid", "1070ti",
];

/// The path each tool's extra location is (`LOG_SOURCE_PATH_HINT`).
pub const LOG_SOURCE_HINTS: &[(&str, &str)] = &[
    ("omp", "an OMP session-root folder"),
    ("muse", "a Muse sessions folder"),
    ("zcode", "a zcode database file"),
    ("claude-code", "a Claude projects folder"),
    ("codex", "a Codex home folder (holding sessions)"),
    ("jsonl", "a folder of .jsonl files"),
];

/// The tool's name (`LOG_SOURCE_TOOL_LABEL`).
pub fn log_source_tool_label(tool: &str) -> String {
    tool_label(tool)
}

/// The path hint the form shows for a tool (`LOG_SOURCE_PATH_HINT`).
pub fn log_source_hint(tool: &str) -> String {
    LOG_SOURCE_HINTS
        .iter()
        .find(|(id, _)| *id == tool)
        .map(|(_, hint)| (*hint).to_string())
        .unwrap_or_default()
}

/// The computers a tool's usage may be scanned on; empty for a tool the page does not offer.
pub fn hosts_for_tool(tool: &str) -> Vec<String> {
    if !LOG_SOURCE_TOOLS.iter().any(|(id, _)| *id == tool) {
        return Vec::new();
    }
    hosts_for(tool)
}

/// A host the select names by label ("Nas1") or id ("nas1") as its id; '' when it is neither (`logSourceHostId`).
pub fn log_source_host_id(tool: &str, host: &str) -> String {
    let hosts = hosts_for_tool(tool);
    if hosts.iter().any(|id| id == host) {
        return host.to_string();
    }
    hosts
        .into_iter()
        .find(|id| crate::words::platform_label(id) == host)
        .unwrap_or_default()
}

fn tool_label(tool: &str) -> String {
    LOG_SOURCE_TOOLS
        .iter()
        .find(|(id, _)| *id == tool)
        .map(|(_, label)| (*label).to_string())
        .unwrap_or_else(|| tool.to_string())
}

fn hosts_for(tool: &str) -> Vec<String> {
    if tool == "jsonl" {
        vec!["ubuntu".into()]
    } else {
        HOST_IDS.iter().map(|id| (*id).to_string()).collect()
    }
}

/// One saved generic mapping as readable text (`timestamp: ts, model: model`).
pub fn log_source_mapping_summary(mapping: &Value) -> String {
    if !mapping.is_object() {
        return String::new();
    }
    ["timestamp", "model", "inputTokens", "outputTokens", "cost"]
        .iter()
        .filter_map(|key| {
            mapping
                .get(*key)
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(|value| format!("{key}: {value}"))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The extra usage-log locations (`logSourcesView`).
pub fn log_sources_view(prefs: &Value) -> LogSources {
    let data = object(prefs, "data");
    let saved = data
        .and_then(|data| data.get("usageLogSources"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let sources = saved
        .iter()
        .map(|entry| {
            let tool = text(entry, "tool");
            let host = text(entry, "host");
            LogSource {
                id: text(entry, "id").into(),
                tool: tool.into(),
                tool_label: tool_label(tool),
                host: host.into(),
                host_label: if host.is_empty() {
                    String::new()
                } else {
                    words::platform_label(host)
                },
                path: text(entry, "path").into(),
                mapping: log_source_mapping_summary(
                    entry.get("fieldMapping").unwrap_or(&Value::Null),
                ),
            }
        })
        .collect();
    let mut hosts = BTreeMap::new();
    let mut host_labels = BTreeMap::new();
    let mut hints = BTreeMap::new();
    for (tool, _) in LOG_SOURCE_TOOLS {
        let ids = hosts_for(tool);
        host_labels.insert(
            (*tool).to_string(),
            ids.iter()
                .map(|id| words::platform_label(id))
                .collect::<Vec<_>>(),
        );
        hosts.insert((*tool).to_string(), ids);
    }
    for (tool, hint) in LOG_SOURCE_HINTS {
        hints.insert((*tool).to_string(), (*hint).to_string());
    }
    LogSources {
        nonce: integer(prefs.get("logSourcesNonce")).unwrap_or(0) as u64,
        sources,
        tools: LOG_SOURCE_TOOLS
            .iter()
            .map(|(tool, label)| Tool {
                tool: (*tool).into(),
                label: (*label).into(),
            })
            .collect(),
        hosts,
        host_labels,
        hints,
        enabled: data.is_some() && text(prefs, "busy") != "logsources",
        busy: text(prefs, "busy") == "logsources",
        error: text(prefs, "logSourcesError").into(),
        tip: "Built-in locations are always scanned. Each extra adds one more usage-log location for that tool on that host; collectors read it from the next refresh.".into(),
    }
}

/// The history snapshot cleanup (`cleanupView`).
pub fn cleanup_view(prefs: &Value) -> Cleanup {
    let data = object(prefs, "data");
    let busy = text(prefs, "busy") == "cleanup-auto" || boolean(prefs, "cleanupBusy");
    Cleanup {
        auto: data
            .and_then(|data| data.get("snapshotCleanup"))
            .map(|cleanup| cleanup.get("auto").and_then(Value::as_bool) != Some(false))
            .unwrap_or(true),
        enabled: data.is_some() && !busy,
        busy,
        note: text(prefs, "cleanupNote").into(),
        tip: "After each history copy, the newest 3 snapshot folders per profile stay and older ones the dashboard created are deleted.".into(),
    }
}

/// The Settings "Home screen app" row's state (`installView`). The page's mode comes from the frame's own row; the
/// words are kept for the row that will draw it, and the tests hold them.
#[cfg(test)]
pub fn install_view(mode: &str) -> (String, String, String) {
    match mode {
        "chromium" => (
            "chromium".into(),
            "Install app".into(),
            "Install AI Account Center as an app on this device.".into(),
        ),
        "ios" => (
            "ios".into(),
            String::new(),
            "In Safari, open the Share menu, then choose Add to Home Screen.".into(),
        ),
        _ => ("hidden".into(), String::new(), String::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn stub_parse(value: &str) -> Option<f64> {
        match value {
            "2026-11-14T11:55:00Z" => Some(1_763_121_540_000.0),
            "2026-11-14T11:30:00Z" => Some(1_763_119_800_000.0),
            "2026-11-20T00:00:00Z" => Some(1_763_596_800_000.0),
            _ => None,
        }
    }

    fn stub_format(ms: f64, _options: &[(&'static str, &'static str)], _zone: &str) -> String {
        match ms as i64 {
            1_763_121_300_000 => "Nov 14, 11:55 AM".into(),
            1_763_119_800_000 => "Nov 14, 11:30 AM".into(),
            _ => format!("{ms:.0}"),
        }
    }

    fn clock() -> Clock {
        Clock {
            now: 1_763_121_600_000.0,
            zone: "America/New_York".into(),
            format: stub_format,
            parse: stub_parse,
        }
    }

    fn ctx() -> Ctx {
        Ctx {
            now: 1_763_121_600_000.0,
            zone: "America/New_York".into(),
            session_hours: 168.0,
            ..Ctx::default()
        }
    }

    #[test]
    fn the_connection_line_reads_this_computer_trusted_and_plain_http() {
        let network = network_view(None, None, "http", "");
        assert!(!network.known);
        assert_eq!(network.line, "Not reported");
        let check = json!({
            "trustedLocalNetwork": true,
            "connection": { "trusted": true, "peer": "192.168.10.20" }
        });
        let network = network_view(None, Some(&check), "http", "");
        assert!(network.known && network.on);
        assert_eq!(
            network.line,
            "This connection: 192.168.10.20, trusted local network"
        );
        assert_eq!(network.note, crate::transport::trusted());
        assert_eq!(network.act, "network-off");
        // A loopback visitor can turn trust on; a LAN visitor cannot, and is told where.
        let check = json!({ "trustedLocalNetwork": false, "connection": { "peer": "10.0.0.5" } });
        let via_loop = network_view(None, Some(&check), "loopback", "");
        assert_eq!(via_loop.act, "network-on");
        let lan = network_view(None, Some(&check), "http", "");
        assert!(lan.act.is_empty() && !lan.act_enabled);
        assert!(lan.note.ends_with("Turn it on there, in this section."));
        // Behind the HTTPS proxy the peer is the client the proxy saw.
        let proxied = json!({
            "trustLocalNetwork": false,
            "connection": { "trusted": false, "peer": "192.168.10.20", "proxied": true }
        });
        let network = network_view(None, Some(&proxied), "https", "");
        assert_eq!(
            network.line,
            "This connection: 192.168.10.20, encrypted through the HTTPS proxy"
        );
        assert!(!network.busy);
    }

    #[test]
    fn the_sign_in_block_reports_the_session_lifetime_other_browsers_and_the_password() {
        let mut c = ctx();
        c.check = json!({ "secureTransport": true, "trustedLocalNetwork": true });
        c.signin = json!({
            "session": { "username": "owner", "sessionTimeoutHours": 168, "sessionLifetimeDays": 7,
                "otherBrowsers": 2, "secureTransport": true, "passwordChangedAt": "2026-11-14T11:30:00Z" },
            "devices": [{ "id": "d1", "name": "MacBook", "platform": "mac", "appVersion": "1.2",
                "lastSeenAt": "2026-11-14T11:55:00Z", "lastSeenAddress": "10.0.0.9" }],
            "network": { "trustLocalNetwork": true, "connection": { "trusted": true, "peer": "10.0.0.2" } },
            "pw": {},
            "busy": ""
        });
        let signin = signin_facts(&c, &clock());
        assert_eq!(signin.username, "owner");
        assert_eq!(signin.session, "lasts 7 days");
        assert_eq!(signin.lifetime.value, "7");
        assert!(signin.lifetime.enabled);
        assert_eq!(signin.others_text, "2 signed in");
        assert!(signin.others_enabled);
        assert_eq!(signin.password_when, "changed Nov 14, 11:30 AM");
        assert!(signin.password_can);
        assert!(signin.password_note.is_empty());
        assert_eq!(signin.password_others, "(2 signed in)");
        assert_eq!(signin.devices.len(), 1);
        assert_eq!(signin.devices[0].name, "MacBook");
        assert_eq!(signin.devices[0].platform, "apple");
        assert!(signin.devices[0].sub.contains("version 1.2"));
        assert!(
            signin.devices[0]
                .sub
                .contains("last seen 1m ago from 10.0.0.9")
        );
        assert!(signin.devices_known);
        assert!(signin.network.on);
        assert_eq!(
            signin.strength.hint,
            "At least 8 characters. Longer is stronger."
        );
    }

    #[test]
    fn an_untrusted_connection_blocks_the_password_and_says_why() {
        let mut c = ctx();
        c.check = json!({ "secureTransport": false, "trustedLocalNetwork": false });
        c.signin = json!({ "session": { "username": "me" }, "devices": [], "network": null, "pw": { "open": true }, "busy": "" });
        let signin = signin_facts(&c, &clock());
        assert!(!signin.password_can);
        assert!(!signin.password_open);
        assert!(signin.password_note.contains("trusted connection"));
        assert!(signin.devices_note.contains("No tray apps are paired."));
    }

    #[test]
    fn the_connection_facts_say_what_the_transport_is() {
        let mut c = ctx();
        c.origin = "https://dash.local".into();
        c.transport = "https".into();
        let facts = connection_facts(&c);
        assert_eq!(facts[0].value, "https://dash.local");
        assert!(facts[0].mono);
        assert_eq!(facts[1].value, "HTTPS");
        assert_eq!(facts[3].value, "end after 7 days without use");
        c.transport = "loopback".into();
        assert_eq!(connection_facts(&c)[1].value, "This computer only");
        c.transport = "http".into();
        c.check = json!({ "trustedLocalNetwork": true });
        assert_eq!(
            connection_facts(&c)[1].value,
            "Plain HTTP on your trusted local network"
        );
    }

    #[test]
    fn the_lifetime_words_are_the_pages_five_and_their_fallbacks() {
        assert_eq!(lifetime_word(1, 24), "1 day");
        assert_eq!(lifetime_word(7, 168), "7 days");
        assert_eq!(lifetime_word(30, 720), "30 days");
        assert_eq!(lifetime_word(90, 2160), "90 days");
        assert_eq!(lifetime_word(365, 8760), "1 year");
        assert_eq!(lifetime_word(0, 48), "7 days");
        assert_eq!(lifetime_word(0, 5), "5 hours");
        assert_eq!(lifetime_word(0, 0), "7 days");
    }

    #[test]
    fn the_time_zone_control_shows_the_saved_zone_plus_the_common_ones() {
        let none = timezone_view(&Value::Null);
        assert_eq!(none.value, "America/New_York");
        assert_eq!(none.options.len(), TIME_ZONE_OPTIONS.len());
        assert!(!none.enabled);
        let saved = json!({ "data": { "timeZone": "Europe/Paris" }, "busy": "" });
        let view = timezone_view(&saved);
        assert_eq!(view.value, "Europe/Paris");
        assert!(view.options.contains(&"Europe/Paris".to_string()));
        let unknown = timezone_view(&json!({ "data": { "timeZone": "Mars/Olympus" } }));
        assert_eq!(unknown.options[0], "Mars/Olympus");
        assert_eq!(unknown.options.len(), TIME_ZONE_OPTIONS.len() + 1);
        let busy = timezone_view(&json!({ "data": {}, "busy": "timezone" }));
        assert!(busy.busy && !busy.enabled);
    }

    #[test]
    fn the_log_sources_show_saved_extras_with_labels_and_the_tools_hosts_and_hints() {
        let prefs = json!({
            "data": { "usageLogSources": [
                { "id": "log-1", "tool": "omp", "host": "nas1", "path": "/x/omp",
                    "fieldMapping": { "timestamp": "ts", "model": "model", "extra": "no" } }
            ] },
            "logSourcesNonce": 3,
            "logSourcesError": "bad"
        });
        let view = log_sources_view(&prefs);
        assert_eq!(view.nonce, 3);
        assert_eq!(view.sources[0].tool_label, "OMP");
        assert_eq!(view.sources[0].host_label, "Nas1");
        assert_eq!(view.sources[0].mapping, "timestamp: ts, model: model");
        assert_eq!(view.tools.len(), 6);
        assert_eq!(view.hosts["jsonl"], vec!["ubuntu".to_string()]);
        assert_eq!(view.hosts["omp"].len(), HOST_IDS.len());
        assert_eq!(view.host_labels["jsonl"], vec!["Ubuntu".to_string()]);
        assert_eq!(view.hints["zcode"], "a zcode database file");
        assert_eq!(view.error, "bad");
        assert!(view.enabled);
    }

    #[test]
    fn cleanup_defaults_to_automatic_and_waits_for_the_preferences() {
        let none = cleanup_view(&Value::Null);
        assert!(none.auto);
        assert!(!none.enabled);
        let saved = json!({ "data": { "snapshotCleanup": { "auto": false } }, "cleanupBusy": true, "cleanupNote": "Deleted 2." });
        let view = cleanup_view(&saved);
        assert!(!view.auto);
        assert!(view.busy && !view.enabled);
        assert_eq!(view.note, "Deleted 2.");
    }

    #[test]
    fn the_home_screen_row_has_one_state_per_install_mode() {
        assert_eq!(install_view("chromium").1, "Install app");
        assert!(install_view("ios").2.contains("Add to Home Screen"));
        assert_eq!(
            install_view("hidden"),
            ("hidden".into(), String::new(), String::new())
        );
        assert_eq!(
            install_view("anything"),
            ("hidden".into(), String::new(), String::new())
        );
    }
}
