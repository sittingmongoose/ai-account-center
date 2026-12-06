//! The Analytics "Included usage" disclosure and the Cursor account line: `analytics-usage.mjs`'s
//! `includedView` and `cursorAccountLine`.
//!
//! The disclosure describes where the numbers come from — one sentence naming the tools and computers whose logs
//! were read, the tools that keep no local usage log, and a tool × computer grid of each source's state and last
//! scan. It never divides the numbers (models stay the only division), a failing source never reads as a zero, and
//! a tool with no local log on any host gets the note only, never a row of "No usage log" cells. The Cursor line is
//! the account's own sentence: only usage outside the scanned computers is added to the page's totals.

use crate::analytics_usage::{host_pairs, source_tools};
use crate::analytics_usage_head::{and_list, int_text_any, tokc};
use crate::js::{self, R, Zone};
use aac_num::ecma;
use aac_num::intl;
use serde_json::{Value, json};

/// The states the grid admits (`SOURCE_STATES`).
pub const SOURCE_STATES: [&str; 11] = [
    "ok",
    "stale",
    "cached",
    "unavailable",
    "not_installed",
    "scanning",
    "no_usage",
    "unreadable",
    "scan_failed",
    "installed_no_logs",
    "no_reader",
];
/// Tools Analytics has no usage reader for (`NO_READER_TOOLS`).
pub const NO_READER_TOOLS: [&str; 12] = [
    "claude-desktop",
    "codex-app",
    "cursor-ide",
    "windsurf",
    "cursor",
    "gemini-cli",
    "opencode",
    "qwen",
    "kimi",
    "kiro",
    "pi",
    "fx",
];
fn origin_word(origin: &str) -> Option<&'static str> {
    Some(match origin {
        "default" => "default folder",
        "env" => "env var",
        "tool_config" => "the tool's config",
        "t3_instance" => "T3 instance",
        "ccs_instance" => "AAC profile",
        "signature" => "other home",
        "extra" => "saved extra",
        "experiment" => "experiment folder",
        _ => return None,
    })
}

fn text(value: Option<&Value>) -> &str {
    value.and_then(Value::as_str).unwrap_or("")
}

fn finite(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64).filter(|v| v.is_finite())
}

fn integer(value: Option<&Value>) -> Option<i64> {
    value.and_then(Value::as_i64)
}

fn no_local_log(r: &Value) -> bool {
    let detail = text(r.get("detail")).to_lowercase();
    text(r.get("state")) == "unavailable"
        && (detail.contains("no local usage log")
            || detail.contains("not measured on this computer"))
}

fn not_measured(r: &Value) -> bool {
    text(r.get("detail"))
        .to_lowercase()
        .contains("not measured on this computer")
}

fn cap_first(value: &str) -> String {
    let mut chars = value.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
    }
}

fn utc(ms: i64) -> String {
    let iso = ecma::to_iso_string(ms).unwrap_or_default();
    let head: String = iso.chars().take(16).collect();
    head.replace('T', " ")
}

fn skipped_scans_note(
    activity: Option<&Value>,
    host: &str,
    tool: &str,
    zone: &Zone,
    style: intl::Style,
) -> R<Option<String>> {
    let Some(source) = activity
        .and_then(|a| a.get("history"))
        .and_then(|h| h.get("sources"))
        .and_then(Value::as_array)
        .and_then(|rows| {
            rows.iter()
                .find(|r| text(r.get("host")) == host && text(r.get("tool")) == tool)
        })
    else {
        return Ok(None);
    };
    let Some(count) = integer(source.get("skippedReads")).filter(|n| *n > 0) else {
        return Ok(None);
    };
    let instant = |key: &str| ecma::parse_instant(text(source.get(key)));
    let Some(held) = instant("skippedBeforeAt") else {
        return Ok(None);
    };
    if instant("lastReadAt").is_some_and(|read| read > held) {
        return Ok(None);
    }
    let words =
        |at: i64| crate::analytics_view::time_txt(zone, style, at).ok_or(js::Decline("locale"));
    let last = match instant("lastSkippedReadAt") {
        Some(at) => format!(" (last scan dated {})", words(at)?),
        None => String::new(),
    };
    Ok(Some(format!(
        "{count} scan{} had hours with a newer reading already saved{last}.",
        if count == 1 { "" } else { "s" },
    )))
}

/// `cursorAccountLine`: the Cursor account's one sentence.
pub fn cursor_account_line(account: Option<&Value>, now: i64) -> R<String> {
    let Some(account) = account.filter(|a| a.is_object()) else {
        return Ok(String::new());
    };
    let at = ecma::parse_instant(text(account.get("readAt")));
    let read = match at {
        Some(at) => format!(
            "read {}",
            crate::analytics_view::rel_txt(at as f64, now as f64)
        ),
        None => "never read".to_owned(),
    };
    let from = ecma::parse_instant(text(account.get("coverageFrom")));
    let until = ecma::parse_instant(text(account.get("coverageUntil")));
    let covered = from.zip(until);
    let coverage = match covered {
        Some((from, until)) => format!(" Coverage from {} to {} UTC.", utc(from), utc(until)),
        None => String::new(),
    };
    let model_notice = if finite(account.get("unrecognizedModels")).is_some_and(|v| v > 0.0) {
        " Model name not recognised."
    } else {
        ""
    };
    let saved = match at {
        Some(_) => format!(" Showing usage {read}.{coverage}{model_notice}"),
        None => String::new(),
    };
    let computer = text(account.get("computer"));
    let signin = format!(
        "Cursor sign-in needed on {}.",
        if computer.is_empty() {
            "the dashboard computer"
        } else {
            computer
        }
    );
    let nf0 = |v: f64| int_text_any(v).unwrap_or_else(|| "Unavailable".to_owned());
    let state = text(account.get("state"));
    Ok(match state {
        "read" => {
            let total = finite(account.get("accountTokens")).unwrap_or(0.0);
            let matched = finite(account.get("matchedTokens")).unwrap_or(0.0);
            let unlogged = finite(account.get("unmeasured")).unwrap_or(0.0);
            let local = match finite(account.get("localUnmatchedTokens")) {
                Some(v) if v > 0.0 => format!(
                    "; {} local Cursor tokens are not in this account's events",
                    tokc(v)
                ),
                _ => String::new(),
            };
            let not_logged = if unlogged > 0.0 {
                format!(
                    "; {} event{} not logged (token counts missing)",
                    nf0(unlogged),
                    if unlogged == 1.0 { "" } else { "s" }
                )
            } else {
                String::new()
            };
            let counts = account.get("eventCounts");
            let fetched = counts.and_then(|c| integer(c.get("fetched")));
            let kept = counts.and_then(|c| integer(c.get("kept")));
            let dropped_window = counts
                .and_then(|c| integer(c.get("droppedOutOfWindow")))
                .unwrap_or(0);
            let dropped_no_tokens = counts
                .and_then(|c| integer(c.get("droppedNoTokenUsage")))
                .unwrap_or(0);
            if total <= 0.0 && fetched == Some(0) {
                return Ok(format!("Cursor account {read}: Cursor returned no events{local}."));
            }
            if total <= 0.0 && fetched.is_some_and(|n| n > 0) && kept == Some(0) {
                let discarded = [
                    (dropped_window > 0).then(|| format!("{} outside the date range", nf0(dropped_window as f64))),
                    (dropped_no_tokens > 0)
                        .then(|| format!("{} without token usage", nf0(dropped_no_tokens as f64))),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(", ");
                return Ok(format!(
                    "Cursor account {read}: no measured events{}{not_logged}{local}.",
                    if discarded.is_empty() {
                        String::new()
                    } else {
                        format!(" ({discarded})")
                    }
                ));
            }
            if total <= 0.0 && kept.is_some_and(|n| n > 0) {
                return Ok(format!(
                    "Cursor account {read}: zero measured tokens{not_logged}{local}."
                ));
            }
            if total <= 0.0 {
                return Ok(format!(
                    "Cursor account {read}: {}{not_logged}{local}.{coverage}{model_notice}",
                    if unlogged > 0.0 {
                        "no tokens logged"
                    } else if covered.is_some() {
                        "no usage in covered hours"
                    } else {
                        "no usage in range"
                    }
                ));
            }
            if matched > 0.0 {
                format!(
                    "Cursor account {read}: {} tokens on the account, about {} of them T3's runs already counted here; the rest is not added to these totals{not_logged}{local}.{coverage}{model_notice}",
                    tokc(total),
                    tokc(matched)
                )
            } else {
                format!(
                    "Cursor account {read}: {} tokens on the account, none of it matched to the local runs; it is not added to these totals{not_logged}{local}.{coverage}{model_notice}",
                    tokc(total)
                )
            }
        }
        "no_key" => "Cursor account: no key, so Cursor used outside T3 (the app, cloud agents) is not counted.".to_owned(),
        "key_rejected" => format!(
            "Cursor account: the key{} was rejected, so Cursor used outside T3 is not counted.",
            match text(account.get("last4")) {
                "" => String::new(),
                last4 => format!(" ending {last4}"),
            }
        ),
        "no_reader" => "Cursor account: its reader is not built for this computer.".to_owned(),
        "unavailable" => {
            let cause = text(account.get("cause"));
            match cause {
                "read_in_progress" => format!("Cursor account read in progress.{saved}"),
                "signin_needed" => format!("{signin}{saved}"),
                "backfill_pending" => format!("Cursor account history is still loading.{saved}"),
                "events_not_visible" if !computer.is_empty() => {
                    format!("{signin} The key reads the plan meter only.{saved}")
                }
                "events_not_visible" => "Cursor account: the key reads the plan meter but not the usage events, so the account's per-request usage is not counted; the Cursor quota card shows the share of the plan used.".to_owned(),
                "events_unverified" if !computer.is_empty() => {
                    format!("{signin} The plan meter could not verify the empty events response.{saved}")
                }
                "events_unverified" => "Cursor account: Cursor returned no usage events, and the plan meter could not confirm that nothing was used in this range, so the account's usage is unverified and not counted.".to_owned(),
                _ => format!(
                    "Cursor account not read just now ({}); {}.",
                    if cause.is_empty() { "unavailable" } else { cause },
                    match at {
                        Some(at) => format!(
                            "showing its usage as read {}",
                            crate::analytics_view::rel_txt(at as f64, now as f64)
                        ),
                        None => "nothing of it is counted".to_owned(),
                    }
                ),
            }
        }
        _ => String::new(),
    })
}

/// `includedView`: the disclosure, its sentence and its grid.
pub fn included_view(payload: &Value, now: i64, zone: &Zone, style: intl::Style) -> R<Value> {
    let activity = payload.get("activity");
    let sources: Vec<&Value> = activity
        .and_then(|a| a.get("sources"))
        .and_then(Value::as_array)
        .map(|list| list.iter().collect())
        .unwrap_or_default();
    let hosts = host_pairs();
    let source_tools = source_tools();
    let mut seen: Vec<String> = Vec::new();
    let list: Vec<&Value> = sources
        .into_iter()
        .filter(|r| {
            source_tools
                .iter()
                .any(|(t, _)| Some(*t) == r.get("tool").and_then(Value::as_str))
                && hosts
                    .iter()
                    .any(|(h, _)| Some(h.as_str()) == r.get("host").and_then(Value::as_str))
                && SOURCE_STATES.contains(&text(r.get("state")))
                && {
                    let key = format!("{}|{}", text(r.get("tool")), text(r.get("host")));
                    if seen.contains(&key) {
                        false
                    } else {
                        seen.push(key);
                        true
                    }
                }
        })
        .collect();
    if list.is_empty() {
        return Ok(
            json!({ "shown": false, "label": "", "line": "", "hosts": [], "rows": [], "foot": "" }),
        );
    }
    let read = |r: &&Value| matches!(text(r.get("state")), "ok" | "stale" | "cached" | "no_usage");
    let tools: Vec<(&str, &str)> = source_tools
        .iter()
        .copied()
        .filter(|(t, _)| list.iter().any(|r| text(r.get("tool")) == *t))
        .collect();
    let included: Vec<&str> = tools
        .iter()
        .filter(|(t, _)| list.iter().any(|r| text(r.get("tool")) == *t && read(r)))
        .map(|(_, l)| *l)
        .collect();
    let included_hosts: Vec<&str> = hosts
        .iter()
        .filter(|(h, _)| list.iter().any(|r| text(r.get("host")) == h && read(r)))
        .map(|(_, l)| l.as_str())
        .collect();
    let nolog: Vec<(&str, &str)> = tools
        .iter()
        .copied()
        .filter(|(t, _)| {
            list.iter()
                .filter(|r| text(r.get("tool")) == *t)
                .all(|r| no_local_log(r))
        })
        .collect();
    let quiet_only = !nolog.is_empty()
        && nolog
            .iter()
            .all(|(t, _)| *t == "antigravity" || *t == "cursor");
    let nolog_names: Vec<String> = nolog.iter().map(|(_, l)| (*l).to_owned()).collect();
    let unmeasured = !nolog.is_empty()
        && nolog.iter().all(|(t, _)| {
            list.iter()
                .filter(|r| text(r.get("tool")) == *t)
                .all(|r| not_measured(r))
        });
    let nolog_line = if nolog.is_empty() {
        String::new()
    } else if unmeasured {
        format!(
            "{} {} not measured where the usage scanner did not run; {} quota readings still show on Home.",
            and_list(&nolog_names),
            if nolog.len() == 1 { "is" } else { "are" },
            if nolog.len() == 1 { "its" } else { "their" }
        )
    } else if quiet_only {
        if nolog.len() == 1 {
            format!(
                "{} doesn't keep a local usage log; its quota readings still show on Home.",
                nolog_names[0]
            )
        } else {
            format!(
                "{} don't keep local usage logs; their quota readings still show on Home.",
                and_list(&nolog_names)
            )
        }
    } else {
        format!(
            "{} keep{} no local usage log of {} own; usage another tool routes through {} still counts under {}.",
            and_list(&nolog_names),
            if nolog.len() == 1 { "s" } else { "" },
            if nolog.len() == 1 { "its" } else { "their" },
            if nolog.len() == 1 { "it" } else { "them" },
            if nolog.len() == 1 { "it" } else { "them" }
        )
    };
    let no_records: Vec<&str> = tools
        .iter()
        .filter(|(t, _)| {
            list.iter().any(|r| {
                text(r.get("tool")) == *t
                    && text(r.get("state")) == "no_reader"
                    && text(r.get("cause")) == "no_local_usage_records"
            })
        })
        .map(|(_, l)| *l)
        .collect();
    let no_reader: Vec<&str> = tools
        .iter()
        .filter(|(t, _)| {
            list.iter().any(|r| {
                text(r.get("tool")) == *t
                    && text(r.get("state")) == "no_reader"
                    && text(r.get("cause")) != "no_local_usage_records"
            })
        })
        .map(|(_, l)| *l)
        .collect();
    let reader_line = [
        if no_records.is_empty() {
            String::new()
        } else {
            format!(
                "{} keep{} no local usage records; quota readings still show on Home.",
                and_list(
                    &no_records
                        .iter()
                        .map(|s| (*s).to_owned())
                        .collect::<Vec<_>>()
                ),
                if no_records.len() == 1 { "s" } else { "" }
            )
        },
        if no_reader.is_empty() {
            String::new()
        } else {
            format!(
                "{} {} installed, with no usage reader yet: {} usage is not counted here.",
                and_list(
                    &no_reader
                        .iter()
                        .map(|s| (*s).to_owned())
                        .collect::<Vec<_>>()
                ),
                if no_reader.len() == 1 { "is" } else { "are" },
                if no_reader.len() == 1 { "its" } else { "their" }
            )
        },
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(" ");
    let line = [
        if included.is_empty() {
            "No usage log could be read yet.".to_owned()
        } else {
            format!(
                "Includes {}{}.",
                and_list(&included.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>()),
                if included_hosts.is_empty() {
                    String::new()
                } else {
                    format!(
                        " on {}",
                        and_list(
                            &included_hosts
                                .iter()
                                .map(|s| (*s).to_owned())
                                .collect::<Vec<_>>()
                        )
                    )
                }
            )
        },
        nolog_line,
        reader_line,
        cursor_account_line(activity, now)?,
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(" ");
    let when = |r: &Value| ecma::parse_instant(text(r.get("lastScanAt")));
    let found = |r: &Value| {
        let counts = r.get("counts");
        let origins: Vec<Value> = r
            .get("origins")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter(|o| {
                        origin_word(text(o.get("origin"))).is_some()
                            && integer(o.get("files")).is_some()
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let mut parts: Vec<String> = Vec::new();
        if let Some(found) = counts.and_then(|c| integer(c.get("filesFound"))) {
            let where_ = if origins.is_empty() {
                String::new()
            } else {
                format!(
                    " ({})",
                    origins
                        .iter()
                        .map(|o| format!(
                            "{} {}",
                            origin_word(text(o.get("origin"))).unwrap_or(""),
                            int_text_any(integer(o.get("files")).unwrap_or(0) as f64)
                                .unwrap_or_else(|| "Unavailable".to_owned())
                        ))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            let roots = counts.and_then(|c| integer(c.get("roots"))).unwrap_or(0);
            parts.push(format!(
                "{} files found{}{where_}.",
                int_text_any(found as f64).unwrap_or_else(|| "Unavailable".to_owned()),
                if roots > 0 {
                    format!(" in {roots} folder{}", if roots == 1 { "" } else { "s" })
                } else {
                    String::new()
                }
            ));
            let failed = counts
                .and_then(|c| integer(c.get("filesFailed")))
                .unwrap_or(0);
            if failed > 0 {
                parts.push(format!(
                    "{} could not be read.",
                    int_text_any(failed as f64).unwrap_or_else(|| "Unavailable".to_owned())
                ));
            }
        }
        if text(r.get("reader")).starts_with("python-fallback") {
            parts.push(
                "Read with the older Python reader: default folders and T3 homes only.".to_owned(),
            );
        }
        parts.join(" ")
    };
    let events = |r: &Value| match integer(r.get("rowCount")) {
        Some(n) if n >= 0 => format!(
            "{} usage events kept",
            int_text_any(n as f64).unwrap_or_else(|| "Unavailable".to_owned())
        ),
        _ => String::new(),
    };
    let cell = |r: Option<&Value>, id: &str, tool: &str| -> R<Value> {
        let Some(r) = r else {
            if NO_READER_TOOLS.contains(&tool) {
                return Ok(
                    json!({ "id": id, "text": "Not found", "tone": "quiet", "tip": "No sign of this tool on this computer, or the computer was read by the older reader." }),
                );
            }
            return Ok(
                json!({ "id": id, "text": "Not read", "tone": "quiet", "tip": "This computer is not read for this tool." }),
            );
        };
        let t = when(r);
        let partial = matches!(text(r.get("state")), "cached" | "unreadable");
        let last = match t {
            Some(t) => format!(
                "{} {}.",
                if partial {
                    "Last full read"
                } else {
                    "Last scan"
                },
                crate::analytics_view::time_txt(zone, style, t).ok_or(js::Decline("locale"))?
            ),
            None if partial => "No complete read recorded.".to_owned(),
            None => "Never scanned.".to_owned(),
        };
        let detail = match text(r.get("cause")) {
            "scanner_refused" => "",
            _ => text(r.get("detail")),
        };
        let why = if detail.is_empty() {
            String::new()
        } else {
            format!("{}. ", cap_first(detail))
        };
        let state = text(r.get("state"));
        let cause = text(r.get("cause"));
        Ok(match state {
            "scanning" => {
                json!({ "id": id, "text": "Scanning…", "tone": "scanning", "tip": format!("{why}{last}") })
            }
            "ok" => {
                let tip = [why.trim().to_owned(), events(r), found(r), last]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ");
                json!({
                    "id": id,
                    "text": match t {
                        Some(t) => format!("Read {}", crate::analytics_view::rel_txt(t as f64, now as f64)),
                        None => "Read".to_owned(),
                    },
                    "tone": if why.is_empty() { "ok" } else { "cached" },
                    "tip": tip,
                })
            }
            "stale" => {
                json!({ "id": id, "text": "Stale", "tone": "cached", "tip": format!("{why}Measured usage is included. {last}") })
            }
            "cached" => json!({
                "id": id,
                "text": if cause == "message_recovery" {
                    "Catching up".to_owned()
                } else if cause == "unreadable_folder" && integer(r.get("rowCount")).unwrap_or(0) > 0 {
                    "Read, partial".to_owned()
                } else {
                    match t {
                        Some(t) => format!("Cached, {}", crate::analytics_view::rel_txt(t as f64, now as f64)),
                        None => "Cached".to_owned(),
                    }
                },
                "tone": "cached",
                "tip": format!("{why}{}{last}", if integer(r.get("unreadableRecords")).unwrap_or(0) > 0 { "" } else { "Usage from readable logs is included. " }),
            }),
            "no_usage" => {
                let tip = [format!("{why}{last}"), found(r)]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                json!({ "id": id, "text": "No usage in range", "tone": "quiet", "tip": tip })
            }
            "installed_no_logs" => {
                let tip = [format!("{why}{last}"), found(r)]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                json!({ "id": id, "text": "Installed, no logs yet", "tone": "quiet", "tip": tip })
            }
            "no_reader" => {
                if cause == "no_local_usage_records" {
                    json!({ "id": id, "text": "No local usage records", "tone": "quiet", "tip": format!("{why}{}", found(r)) })
                } else {
                    json!({ "id": id, "text": "No usage reader yet", "tone": "quiet", "tip": format!("{why}{}", found(r)) })
                }
            }
            "scan_failed" => {
                json!({ "id": id, "text": "Scan failed", "tone": "unavailable", "tip": format!("{why}{last}") })
            }
            "unreadable" => json!({
                "id": id,
                "text": if integer(r.get("rowCount")).unwrap_or(0) > 0 { "Read, partial" } else { "Can't read" },
                "tone": if integer(r.get("rowCount")).unwrap_or(0) > 0 { "cached" } else { "unavailable" },
                "tip": if cause == "scanner_refused" {
                    match t {
                        Some(_) => last.trim_end_matches('.').to_owned(),
                        None => String::new(),
                    }
                } else {
                    format!("{why}{last}")
                },
            }),
            _ if not_measured(r) => {
                json!({ "id": id, "text": "Not measured", "tone": "quiet", "tip": format!("{}.", cap_first(detail)) })
            }
            _ if no_local_log(r) => {
                json!({ "id": id, "text": "No usage log", "tone": "quiet", "tip": "This tool keeps no local usage log to read." })
            }
            "not_installed" => {
                json!({ "id": id, "text": "Not installed", "tone": "quiet", "tip": if why.is_empty() { "No usage logs for this tool were found on this computer.".to_owned() } else { why } })
            }
            _ => {
                json!({ "id": id, "text": "Unavailable", "tone": "unavailable", "tip": format!("{why}{last}") })
            }
        })
    };
    let quiet: Vec<&str> = nolog.iter().map(|(t, _)| *t).collect();
    let mut rows: Vec<Value> = Vec::new();
    for (tool, label) in tools.iter().filter(|(t, _)| !quiet.contains(t)) {
        let mut cells: Vec<Value> = Vec::new();
        for (host, _) in &hosts {
            let found = list
                .iter()
                .find(|r| text(r.get("tool")) == *tool && text(r.get("host")) == host);
            let mut shown = cell(found.copied(), host, tool)?;
            if found.is_some()
                && let Some(note) = skipped_scans_note(activity, host, tool, zone, style)?
            {
                shown["tip"] = json!(format!("{} {note}", text(shown.get("tip"))).trim_start());
            }
            if let Some(r) = found.copied().filter(|r| {
                *tool == "grok"
                    && !matches!(
                        text(r.get("state")),
                        "ok" | "no_usage" | "installed_no_logs" | "no_reader"
                    )
            }) {
                shown["tip"] = json!(match when(r) {
                    Some(t) => format!(
                        "Last full read {}",
                        crate::analytics_view::time_txt(zone, style, t)
                            .ok_or(js::Decline("locale"))?
                    ),
                    None => String::new(),
                });
            }
            cells.push(shown);
        }
        rows.push(json!({ "tool": label, "cells": cells }));
    }
    let scanning = list
        .iter()
        .filter(|r| text(r.get("state")) == "scanning")
        .count();
    let catching_up = list
        .iter()
        .filter(|r| text(r.get("state")) == "cached" && text(r.get("cause")) == "message_recovery")
        .count();
    let cached = list
        .iter()
        .filter(|r| text(r.get("state")) == "cached" && text(r.get("cause")) != "message_recovery")
        .count();
    let down = list
        .iter()
        .filter(|r| text(r.get("state")) == "unavailable" && !no_local_log(r))
        .count();
    let failed = list
        .iter()
        .filter(|r| text(r.get("state")) == "scan_failed")
        .count();
    let unreadable = list
        .iter()
        .filter(|r| text(r.get("state")) == "unreadable")
        .count();
    let flags = [
        (scanning > 0).then(|| format!("{scanning} scanning")),
        (catching_up > 0).then(|| format!("{catching_up} catching up")),
        (cached > 0).then(|| format!("{cached} cached")),
        (failed > 0).then(|| format!("{failed} scan failed")),
        (unreadable > 0).then(|| format!("{unreadable} can't read")),
        (down > 0).then(|| format!("{down} unavailable")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(", ");
    Ok(json!({
        "shown": true,
        "label": if flags.is_empty() { "Included usage".to_owned() } else { format!("Included usage · {flags}") },
        "line": line,
        "hosts": hosts.iter().map(|(_, l)| l.to_uppercase()).collect::<Vec<_>>(),
        "rows": rows,
        "foot": "Usage from every computer is merged, grouped by the provider that served it (the route each log records; a route no provider claims is under Other) and divided by model. A tool a scan has not finished says Scanning until one does; a source that cannot be read keeps its last scan (cached), or says Scan failed, Can't read or Unavailable with the reason in its tip. A missing reading is never counted as zero.",
    }))
}
