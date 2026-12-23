use super::super::model::{UpdHost, UpdItem, Update};
use super::super::update;
use super::{Clock, boolean, run, text};
use crate::words;
use serde_json::Value;

pub const UPDATE_HOSTS: &[(&str, &str, &str)] = &[
    ("mac", "Mac", "apple"),
    ("windows", "Windows", "windows"),
    ("ubuntu", "Ubuntu", "ubuntu"),
    ("nas1", "Nas1", "ubuntu"),
    ("alexis", "Alexis PC", "windows"),
    ("odroid", "Odroid", "ubuntu"),
    ("1070ti", "1070ti", "ubuntu"),
];

fn app_name(id: &str) -> &str {
    match id {
        "antigravity-cli" => "Antigravity CLI",
        "muse-code" => "Muse Code",
        "omp" => "OMP",
        "codex-cli" => "Codex CLI",
        "codex-desktop" => "Codex Desktop",
        "claude-code" => "Claude Code",
        "claude-desktop" => "Claude Desktop",
        "zcode" => "ZCode",
        "t3-acp-adapters" => "T3 ACP adapters",
        "t3-code" => "T3 Code",
        "grok-build" => "Grok Build",
        "mistral-vibe" => "Mistral Vibe",
        _ => "",
    }
}

fn result_word(status: &str) -> (&'static str, &'static str) {
    match status {
        "updated" => ("Updated", "good"),
        "current" => ("Already current", ""),
        "not_installed" => ("Not installed", ""),
        "failed" => ("Failed", "crit"),
        "restart_failed" => ("Updated, restart failed", "crit"),
        "skipped" => ("Skipped: cancelled", ""),
        "action_required" => ("Needs action", "warn"),
        "held" => ("Update held", "warn"),
        _ => ("Unknown result", ""),
    }
}

fn version_word(word: &str) -> bool {
    let mut chars = word.chars().peekable();
    let mut digits = 0;
    while chars.peek().is_some_and(|c| c.is_ascii_digit()) {
        chars.next();
        digits += 1;
    }
    if digits == 0 {
        return false;
    }
    let mut segments = 0;
    while chars.peek() == Some(&'.') {
        chars.next();
        segments += 1;
        if segments > 5 {
            return false;
        }
        let mut named = 0;
        while chars
            .peek()
            .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '-')
        {
            chars.next();
            named += 1;
        }
        if named == 0 {
            return false;
        }
    }
    if segments == 0 {
        return false;
    }
    if matches!(chars.peek(), Some('+') | Some('-')) {
        chars.next();
        let mut suffix = 0;
        while chars
            .peek()
            .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
        {
            chars.next();
            suffix += 1;
        }
        if suffix == 0 {
            return false;
        }
    }
    chars.next().is_none()
}

fn held_tip(row: &Value) -> String {
    let held = text(row, "heldVersion");
    if held.is_empty() || held.chars().count() > 64 || !version_word(held) {
        return text(row, "message").into();
    }
    let kept = text(row, "version");
    format!(
        "Update held: Antigravity {held} is waiting for a review{}.",
        if kept.is_empty() {
            String::new()
        } else {
            format!("; {kept} stays installed")
        }
    )
}

fn held_offer(row: &Value) -> String {
    let held = text(row, "heldVersion");
    if text(row, "status") != "held"
        && !held.is_empty()
        && held.chars().count() <= 64
        && version_word(held)
    {
        format!("{held} is available")
    } else {
        String::new()
    }
}

fn part_words(part: &Value) -> String {
    let previous = text(part, "previousVersion");
    let version = text(part, "version");
    let words = if !previous.is_empty() && !version.is_empty() && previous != version {
        format!("{previous} to {version}")
    } else if !version.is_empty() {
        format!("version {version}")
    } else {
        String::new()
    };
    [text(part, "name"), &words]
        .iter()
        .filter(|word| !word.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(" ")
}

fn unknown_word(row: &Value, label: &str) -> String {
    let message = text(row, "message");
    if message.contains("not reachable") {
        format!("Unknown: {label} not reachable")
    } else if message.starts_with("Check timed out") {
        "Check timed out".into()
    } else if message.starts_with("Timed out") {
        "Timed out".into()
    } else {
        "Unknown".into()
    }
}

fn action_word(row: &Value) -> &'static str {
    let message = text(row, "message");
    if message.starts_with("Quit ") {
        "Quit to finish update"
    } else if message.starts_with("Codex is busy") {
        "Codex busy, try later"
    } else if message.contains(" is in use (") {
        "In use, try later"
    } else if message.starts_with("The download was blocked") {
        "Update it in the app"
    } else {
        "Needs action"
    }
}

fn cause_of(row: &Value) -> &str {
    let cause = row
        .get("diagnostics")
        .map(|diagnostics| text(diagnostics, "cause"))
        .unwrap_or_default();
    match cause {
        "auth_required" | "signin_needed" | "policy_blocked" | "shadowed" | "wrong_prefix"
        | "not_writable" | "lost_session_reply" | "t3_absent" | "t3_not_ready"
        | "t3_restart_pending" | "installer_failed" | "in_use" | "timeout" | "unknown" | "none" => {
            cause
        }
        _ => "",
    }
}

fn cause_word(cause: &str) -> &'static str {
    match cause {
        "auth_required" | "signin_needed" => "Sign-in needed",
        "policy_blocked" => "Blocked by policy",
        "shadowed" => "Another copy runs",
        "wrong_prefix" => "Updated the wrong copy",
        "not_writable" => "Folder not writable",
        "lost_session_reply" => "T3 reply lost",
        "t3_absent" => "T3 not installed",
        "t3_not_ready" => "T3 not ready",
        "t3_restart_pending" => "After T3 restarts",
        "installer_failed" => "Installer failed",
        _ => "",
    }
}

fn cause_line(cause: &str) -> &'static str {
    match cause {
        "auth_required" => "the app refused its sign-in",
        "signin_needed" => "a new sign-in is needed",
        "policy_blocked" => "an execution policy refused its launcher",
        "shadowed" => "another copy comes first on PATH and runs instead",
        "wrong_prefix" => "the installer changed a copy that is not the one in use",
        "not_writable" => "the copy in use is in a folder this account cannot change",
        "lost_session_reply" => "T3's session reply never arrived",
        "t3_absent" => "T3 is not installed here",
        "t3_not_ready" => "T3's server did not answer in time",
        "t3_restart_pending" => "T3's new server starts after this run",
        "installer_failed" => "its installer failed",
        "in_use" => "it is in use",
        "timeout" => "a step ran out of time",
        "unknown" => "not recognised",
        _ => "",
    }
}

fn seconds(ms: i64) -> String {
    if ms >= 60_000 {
        format!("{}m {:02}s", ms / 60_000, (ms % 60_000 + 500) / 1000)
    } else if ms >= 1_000 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else {
        format!("{ms}ms")
    }
}

fn diagnostics_words(row: &Value) -> String {
    let Some(diagnostics) = row.get("diagnostics").filter(|d| d.is_object()) else {
        return String::new();
    };
    let cause = cause_of(row);
    let mut words: Vec<String> = Vec::new();
    if !cause.is_empty() && cause != "none" {
        words.push(format!(
            "Cause: {}{}",
            cause_line(cause),
            if text(diagnostics, "reason").is_empty() {
                String::new()
            } else {
                format!(" ({})", text(diagnostics, "reason"))
            }
        ));
    }
    let tool = text(diagnostics, "tool");
    if !tool.is_empty() && tool != "unlisted" {
        words.push(format!("ran {tool}"));
    }
    let owner = diagnostics.get("owner").filter(|owner| owner.is_object());
    if let Some(owner) = owner {
        for item in super::array(owner, "packages") {
            let source = text(item, "source");
            let source = match source {
                "t3-config" => "what T3 runs",
                "path" => "first on PATH",
                other => other,
            };
            words.push(format!(
                "{} in {} ({source})",
                text(item, "package"),
                text(item, "prefix")
            ));
        }
        for item in super::array(owner, "elsewhere") {
            let version = text(item, "version");
            words.push(format!(
                "another {} in {}{}",
                text(item, "package"),
                text(item, "prefix"),
                if version.is_empty() {
                    String::new()
                } else {
                    format!(" is {version}")
                }
            ));
        }
        if !text(owner, "executable").is_empty() {
            let mut word = format!("uses {}", text(owner, "executable"));
            if owner.get("onPath").and_then(Value::as_bool) == Some(false) {
                word.push_str(" (not on PATH)");
            }
            if !text(owner, "firstOnPath").is_empty() {
                word.push_str(&format!("; {}", text(owner, "firstOnPath")));
                if !text(owner, "firstOnPathVersion").is_empty() {
                    word.push_str(&format!(" ({})", text(owner, "firstOnPathVersion")));
                }
                word.push_str(" comes first on PATH");
            }
            words.push(word);
        }
        if !text(owner, "t3Executable").is_empty() {
            words.push(format!("T3 runs {} instead", text(owner, "t3Executable")));
        }
        if !text(owner, "target").is_empty() {
            words.push(if text(owner, "target") == "t3-offer" {
                "target from T3's offer".into()
            } else {
                "target from Google's release channel".into()
            });
        }
    }
    let notes = super::array(diagnostics, "notes");
    if !notes.is_empty() {
        words.push(format!(
            "notes: {}",
            notes
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if let Some(phases) = diagnostics.get("phases").and_then(Value::as_object) {
        let mut names: Vec<String> = Vec::new();
        for (name, ms) in phases {
            if let Some(ms) = ms
                .as_f64()
                .filter(|ms| ms.is_finite() && *ms >= 0.0 && ms.fract() == 0.0)
            {
                names.push(format!("{} {}", name.replace('_', " "), seconds(ms as i64)));
            }
        }
        if !names.is_empty() {
            words.push(names.join(", "));
        }
    }
    if !cause.is_empty() && cause != "none" {
        words.push(format!(
            "Installer output isn't saved; cause: {}{}",
            cause_line(cause),
            match diagnostics.get("exitCode").and_then(Value::as_f64) {
                Some(code) if code.fract() == 0.0 => format!(", exit code {}", code as i64),
                _ => String::new(),
            }
        ));
    }
    words.join(" \u{b7} ")
}

fn row_word(row: &Value, label: &str) -> (String, &'static str) {
    let cause = cause_of(row);
    let status = text(row, "status");
    if status == "action_required"
        && boolean(row, "legacy")
        && text(row, "message") == "Update deferred."
    {
        return ("Update deferred".into(), "");
    }
    if !cause_word(cause).is_empty() && matches!(status, "action_required" | "failed" | "unknown") {
        return (
            cause_word(cause).to_string(),
            if status == "failed" { "crit" } else { "warn" },
        );
    }
    if status == "unknown" {
        return (
            unknown_word(row, label),
            if text(row, "message").to_lowercase().contains("timed out") {
                "warn"
            } else {
                ""
            },
        );
    }
    if status == "action_required" {
        return (action_word(row).into(), "warn");
    }
    if words::is_catalog_pending(status, text(row, "message")) {
        return (
            if status == "restart_failed" {
                "Updated, model refresh failed"
            } else {
                "Model refresh failed"
            }
            .into(),
            "crit",
        );
    }
    let (word, tone) = result_word(status);
    (word.into(), tone)
}

fn phase_elapsed(host: &Value, now: f64, threshold: i64, clock: &Clock) -> String {
    let Some(since) = host
        .get("phaseSince")
        .filter(|value| super::valid_date(clock, value).is_some())
        .and_then(|value| super::valid_date(clock, value))
    else {
        return String::new();
    };
    let seconds = ((now - since) / 1000.0).floor() as i64;
    if seconds < threshold.max(1) {
        return String::new();
    }
    if seconds < 60 {
        format!("{seconds}s")
    } else {
        format!("{}m {:02}s", seconds / 60, seconds % 60)
    }
}

pub fn elapsed_tick(now: f64) -> f64 {
    (now / 15_000.0).floor() * 15_000.0
}

pub fn update_results(job: &Value, clock: &Clock) -> Update {
    let now = elapsed_tick(clock.now);
    let job = job.is_object().then_some(job);
    let results: Vec<&Value> = job
        .and_then(|job| job.get("results"))
        .and_then(Value::as_array)
        .map(|rows| rows.iter().filter(|row| row.is_object()).collect())
        .unwrap_or_default();
    let running = job.map(|job| text(job, "state")) == Some("running");
    let cancelling = running
        && job
            .map(|job| boolean(job, "cancelRequested"))
            .unwrap_or(false);
    let active_rows = update::active_results(job);
    let active_count = active_rows.clone().count();
    let count = |status: &str| {
        active_rows
            .clone()
            .filter(|row| text(row, "status") == status)
            .count()
    };
    let failed = count("failed") + count("restart_failed");
    let unknown = count("unknown");
    let total = update::update_total(job);
    let head_runs = match job {
        None => vec![
            run("No run yet. ", false, ""),
            run("Update apps", false, ""),
            run(" in the header runs one.", false, ""),
        ],
        Some(_) if running => {
            if cancelling {
                vec![
                    run("Cancelling\u{2026}", true, ""),
                    run(format!(" \u{b7} {active_count} of {total} done"), false, ""),
                ]
            } else {
                vec![
                    run("Running now", true, ""),
                    run(format!(" \u{b7} {active_count} of {total} done"), false, ""),
                ]
            }
        }
        Some(job) => {
            let when = job
                .get("finishedAt")
                .filter(|value| super::valid_date(clock, value).is_some())
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| {
                    job.get("startedAt")
                        .filter(|value| super::valid_date(clock, value).is_some())
                        .and_then(Value::as_str)
                        .map(str::to_string)
                });
            let mut parts = vec![format!(
                "{active_count} {}",
                if active_count == 1 {
                    "result"
                } else {
                    "results"
                }
            )];
            let updated = count("updated");
            if updated > 0 {
                parts.push(format!("{updated} updated"));
            }
            if count("current") > 0 {
                parts.push(format!("{} current", count("current")));
            }
            if failed > 0 {
                parts.push(format!("{failed} failed"));
            }
            if count("action_required") > 0 {
                parts.push(format!("{} need action", count("action_required")));
            }
            let catalog = results
                .iter()
                .filter(|row| words::is_catalog_pending(text(row, "status"), text(row, "message")))
                .count();
            if catalog > 0 {
                parts.push(format!(
                    "{catalog} {} not yet registered",
                    if catalog == 1 { "model" } else { "models" }
                ));
            }
            if count("held") > 0 {
                parts.push(format!("{} held", count("held")));
            }
            if count("skipped") > 0 {
                parts.push(format!("{} skipped", count("skipped")));
            }
            if unknown > 0 {
                parts.push(format!("{unknown} unknown"));
            }
            if job.get("cancelRequested").and_then(Value::as_bool) == Some(true) {
                parts.push("cancelled".into());
            }
            vec![
                run("Last run ", false, ""),
                run(
                    match when.as_deref() {
                        Some(when) => super::relative(clock, when),
                        None => "time unknown".into(),
                    },
                    true,
                    "",
                ),
                run(format!(" \u{b7} {}", parts.join(", ")), false, ""),
            ]
        }
    };
    let progress = job
        .and_then(|job| job.get("hosts"))
        .filter(|hosts| hosts.is_object());
    let order = ["ubuntu", "mac", "windows"];
    let active_index = if running {
        job.and_then(|job| job.get("activePlatform"))
            .and_then(Value::as_str)
            .and_then(|active| order.iter().position(|id| *id == active))
            .map(|index| index as i64)
            .unwrap_or(-1)
    } else {
        -1
    };
    let scope = job
        .and_then(|job| job.get("scope"))
        .filter(|scope| scope.is_object());
    let hosts = match job {
        None => Vec::new(),
        Some(_) => UPDATE_HOSTS
            .iter()
            .filter(|(id, _, _)| {
                scope.is_none_or(|scope| scope.get(*id).is_some_and(Value::is_array))
                    || results.iter().any(|row| text(row, "platform") == *id)
            })
            .map(|(id, label, platform)| {
                let rows: Vec<&Value> = results
                    .iter()
                    .copied()
                    .filter(|row| text(row, "platform") == *id)
                    .collect();
                let mut items: Vec<UpdItem> = rows
                    .iter()
                    .enumerate()
                    .map(|(index, row)| {
                        let (word, tone) = row_word(row, label);
                        let previous = text(row, "previousVersion");
                        let version = text(row, "version");
                        let versions =
                            if !previous.is_empty() && !version.is_empty() && previous != version {
                                format!("{previous} to {version}")
                            } else if !version.is_empty() {
                                format!("version {version}")
                            } else {
                                String::new()
                            };
                        let parts: Vec<&Value> = super::array(row, "parts")
                            .iter()
                            .filter(|part| part.is_object())
                            .collect();
                        let mut lines = text(row, "message").lines();
                        let message = lines.next().unwrap_or_default();
                        let commands = lines.map(str::to_string).collect();
                        let tip = if text(row, "status") == "held" {
                            held_tip(row)
                        } else {
                            [
                                message.to_string(),
                                held_offer(row),
                                if !parts.is_empty() {
                                    parts
                                        .iter()
                                        .map(|part| part_words(part))
                                        .collect::<Vec<_>>()
                                        .join(" \u{b7} ")
                                } else {
                                    versions
                                },
                                diagnostics_words(row),
                            ]
                            .into_iter()
                            .filter(|word| !word.is_empty())
                            .collect::<Vec<_>>()
                            .join(" \u{b7} ")
                        };
                        UpdItem {
                            key: format!(
                                "{id}|{}",
                                if text(row, "appId").is_empty() {
                                    index.to_string()
                                } else {
                                    text(row, "appId").to_string()
                                }
                            ),
                            app: {
                                let label = text(row, "appLabel");
                                let app_id = text(row, "appId");
                                if !label.is_empty() {
                                    label.into()
                                } else if !app_id.is_empty() {
                                    app_id.into()
                                } else {
                                    "App".into()
                                }
                            },
                            result: if text(row, "status") == "updated"
                                && !version.is_empty()
                                && parts.is_empty()
                            {
                                format!("Updated to {version}")
                            } else {
                                word
                            },
                            tone: tone.into(),
                            running: false,
                            tip,
                            commands,
                        }
                    })
                    .collect();
                if let Some(progress) = progress {
                    let host = progress.get(*id).cloned().unwrap_or(Value::Null);
                    let live = running && text(&host, "state") == "running";
                    let current = if live {
                        app_name(text(&host, "currentApp"))
                    } else {
                        ""
                    };
                    if !current.is_empty() {
                        let (word, verb) = match text(&host, "phase") {
                            "downloading" => ("Downloading", "downloading the new"),
                            "updating" => ("Updating", "updating"),
                            _ => ("Checking", "checking"),
                        };
                        let took = phase_elapsed(
                            &host,
                            now,
                            if text(&host, "phase") == "downloading" {
                                0
                            } else {
                                10
                            },
                            clock,
                        );
                        items.push(UpdItem {
                            key: format!("{id}|current"),
                            app: current.into(),
                            result: if took.is_empty() {
                                word.into()
                            } else {
                                format!("{word} \u{b7} {took}")
                            },
                            tone: "run".into(),
                            running: true,
                            tip: format!(
                                "{label} is {verb} {current} now{}",
                                if took.is_empty() {
                                    String::new()
                                } else {
                                    format!(" ({took} so far)")
                                }
                            ),
                            ..Default::default()
                        });
                    } else if live {
                        items.push(UpdItem {
                            key: format!("{id}|state"),
                            app: if rows.is_empty() {
                                "Checking the apps".into()
                            } else {
                                "More apps".into()
                            },
                            result: "Running".into(),
                            tone: "run".into(),
                            running: true,
                            tip: String::new(),
                            ..Default::default()
                        });
                    } else if rows.is_empty() {
                        let waiting = running && text(&host, "state") == "waiting";
                        items.push(UpdItem {
                            key: format!("{id}|state"),
                            app: if waiting {
                                "Starting".into()
                            } else {
                                "No results from this computer".into()
                            },
                            result: String::new(),
                            tone: String::new(),
                            running: false,
                            tip: String::new(),
                            ..Default::default()
                        });
                    }
                } else if rows.is_empty() {
                    let index = order
                        .iter()
                        .position(|candidate| candidate == id)
                        .map(|index| index as i64);
                    let state = if running {
                        match index {
                            Some(index) if index == active_index => "run",
                            Some(index) if index > active_index => "wait",
                            _ => "none",
                        }
                    } else {
                        "none"
                    };
                    items.push(UpdItem {
                        key: format!("{id}|state"),
                        app: match state {
                            "run" => "Checking the apps".into(),
                            "wait" => "Waiting for its turn".into(),
                            _ => "No results from this computer".into(),
                        },
                        result: if state == "run" {
                            "Running".into()
                        } else {
                            String::new()
                        },
                        tone: if state == "run" {
                            "run".into()
                        } else {
                            String::new()
                        },
                        running: state == "run",
                        tip: String::new(),
                        ..Default::default()
                    });
                } else if running
                    && order
                        .iter()
                        .position(|candidate| candidate == id)
                        .map(|index| index as i64)
                        == Some(active_index)
                {
                    items.push(UpdItem {
                        key: format!("{id}|more"),
                        app: "More apps".into(),
                        result: "Running".into(),
                        tone: "run".into(),
                        running: true,
                        tip: String::new(),
                        ..Default::default()
                    });
                }
                UpdHost {
                    id: (*id).into(),
                    label: (*label).into(),
                    platform: (*platform).into(),
                    items,
                }
            })
            .collect(),
    };
    Update {
        shown: job.is_some(),
        running,
        cancelling,
        retry: !running && (failed > 0 || unknown > 0),
        head_runs,
        hosts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn stub_parse(value: &str) -> Option<f64> {
        match value {
            "2026-11-14T11:55:00Z" => Some(1_763_121_300_000.0),
            "2026-11-14T11:45:00Z" => Some(1_763_120_700_000.0),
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

    #[test]
    fn no_job_says_how_to_start_one_and_shows_no_rows() {
        let view = update_results(&Value::Null, &clock(1_763_121_600_000.0));
        assert!(!view.shown);
        assert!(!view.running);
        assert!(!view.retry);
        assert_eq!(view.head_runs.len(), 3);
        assert_eq!(view.head_runs[0].text, "No run yet. ");
        assert_eq!(view.head_runs[1].text, "Update apps");
        assert!(view.hosts.is_empty());
    }

    #[test]
    fn a_running_job_counts_its_rows_and_says_which_app_each_computer_is_on() {
        let job = json!({
            "state": "running", "expectedResults": 84, "startedAt": "2026-11-14T11:55:00Z",
            "results": [
                { "platform": "mac", "appId": "claude-code", "appLabel": "Claude Code", "status": "updated", "version": "2.0.1" },
                { "platform": "windows", "appId": "omp", "appLabel": "OMP", "status": "current" }
            ],
            "hosts": {
                "mac": { "state": "running", "currentApp": "muse-code", "phase": "updating", "phaseSince": "2026-11-14T11:45:00Z" },
                "windows": { "state": "waiting" }
            }
        });
        let view = update_results(&job, &clock(1_763_121_600_000.0));
        assert!(view.shown && view.running);
        assert!(!view.retry);
        assert_eq!(view.head_runs[0].text, "Running now");
        assert!(view.head_runs[1].text.contains("2 of 84 done"));
        let mac = view.hosts.iter().find(|host| host.id == "mac").unwrap();
        assert_eq!(mac.items[0].key, "mac|claude-code");
        assert_eq!(mac.items[0].result, "Updated to 2.0.1");
        assert_eq!(mac.items[1].key, "mac|current");
        assert_eq!(mac.items[1].app, "Muse Code");
        assert!(
            mac.items[1].result.starts_with("Updating \u{b7} "),
            "{}",
            mac.items[1].result
        );
        assert!(mac.items[1].running);
        let windows = view.hosts.iter().find(|host| host.id == "windows").unwrap();
        assert_eq!(
            windows.items.len(),
            1,
            "its one result; a waiting computer adds no state line"
        );
        assert_eq!(windows.items[0].app, "OMP");
    }

    #[test]
    fn grok_build_rows_show_their_plain_name_and_a_count_less_job_assumes_twelve_apps() {
        let job = json!({
            "state": "running", "startedAt": "2026-12-04T12:00:00Z",
            "results": [
                { "platform": "ubuntu", "appId": "grok-build", "appLabel": "Grok Build", "status": "updated",
                  "previousVersion": "2.0.8", "version": "2.0.9",
                  "message": "Updated Grok Build. Running agents keep their version until they are started again." },
                { "platform": "ubuntu", "appId": "omp", "appLabel": "OMP", "status": "not_installed",
                  "message": "This app is not installed on this computer." }
            ],
            "hosts": {
                "ubuntu": { "state": "running", "currentApp": "grok-build", "phase": "updating",
                            "phaseSince": "2026-12-04T11:45:00Z" }
            }
        });
        let view = update_results(&job, &clock(1_763_121_600_000.0));
        assert!(
            view.head_runs[1].text.contains("2 of 84 done"),
            "{}",
            view.head_runs[1].text
        );
        let ubuntu = view.hosts.iter().find(|host| host.id == "ubuntu").unwrap();
        assert_eq!(ubuntu.items[0].key, "ubuntu|grok-build");
        assert_eq!(ubuntu.items[0].app, "Grok Build");
        assert_eq!(ubuntu.items[0].result, "Updated to 2.0.9");
        assert_eq!(ubuntu.items[1].key, "ubuntu|omp");
        assert_eq!(ubuntu.items[1].app, "OMP");
        assert_eq!(ubuntu.items[1].result, "Not installed");
        assert_eq!(ubuntu.items[2].key, "ubuntu|current");
        assert_eq!(ubuntu.items[2].app, "Grok Build");
    }

    #[test]
    fn mistral_vibe_rows_show_their_plain_name_like_grok_build() {
        let job = json!({
            "state": "running", "startedAt": "2026-12-15T12:00:00Z",
            "results": [
                { "platform": "ubuntu", "appId": "mistral-vibe", "appLabel": "Mistral Vibe", "status": "updated",
                  "previousVersion": "3.2.3", "version": "3.2.4",
                  "message": "Updated Mistral Vibe. Running sessions keep their version until they are started again." }
            ],
            "hosts": {
                "ubuntu": { "state": "running", "currentApp": "mistral-vibe", "phase": "updating",
                            "phaseSince": "2026-12-15T11:45:00Z" }
            }
        });
        let view = update_results(&job, &clock(1_763_121_600_000.0));
        let ubuntu = view.hosts.iter().find(|host| host.id == "ubuntu").unwrap();
        assert_eq!(ubuntu.items[0].key, "ubuntu|mistral-vibe");
        assert_eq!(ubuntu.items[0].app, "Mistral Vibe");
        assert_eq!(ubuntu.items[0].result, "Updated to 3.2.4");
        assert_eq!(ubuntu.items[1].key, "ubuntu|current");
        assert_eq!(ubuntu.items[1].app, "Mistral Vibe");
    }

    #[test]
    fn a_broken_vibe_row_keeps_its_commands_apart_from_its_words() {
        let job = json!({"state": "completed", "results": [
            { "platform": "ubuntu", "appId": "mistral-vibe", "appLabel": "Mistral Vibe",
              "status": "failed", "previousVersion": "3.2.4",
              "message": "Broken. Run these.\nuv python install a\nuv tool install b",
              "diagnostics": { "cause": "unknown", "exitCode": 2 } },
            { "platform": "ubuntu", "appId": "omp", "appLabel": "OMP",
              "status": "current", "message": "Already current." }
        ]});
        let view = update_results(&job, &clock(1_763_121_600_000.0));
        let ubuntu = view.hosts.iter().find(|host| host.id == "ubuntu").unwrap();
        let broken = &ubuntu.items[0];
        assert_eq!(
            broken.commands,
            ["uv python install a", "uv tool install b"]
        );
        assert!(
            broken.tip.starts_with("Broken. Run these."),
            "{}",
            broken.tip
        );
        assert!(!broken.tip.contains("uv "), "{}", broken.tip);
        assert_eq!(ubuntu.items[1].tip, "Already current.");
        assert!(ubuntu.items[1].commands.is_empty());
    }

    #[test]
    fn a_vibe_row_says_which_other_copy_t3_runs() {
        let tip = |owner: Value| {
            let job = json!({"state": "completed", "results": [
                { "platform": "ubuntu", "appId": "mistral-vibe", "appLabel": "Mistral Vibe",
                  "status": "current", "version": "3.2.8",
                  "diagnostics": { "cause": "none", "owner": owner } }
            ]});
            let view = update_results(&job, &clock(1_763_121_600_000.0));
            view.hosts
                .iter()
                .find(|host| host.id == "ubuntu")
                .unwrap()
                .items[0]
                .tip
                .clone()
        };
        let uv = "~/.local/bin/vibe-acp";
        let other = tip(json!({"executable": uv, "t3Executable": "~/.t3/tools/mistral-vibe"}));
        assert!(
            other.contains("T3 runs ~/.t3/tools/mistral-vibe instead"),
            "{other}"
        );
        let same = tip(json!({ "executable": uv }));
        assert!(same.contains("uses ~/.local/bin/vibe-acp"), "{same}");
        assert!(!same.contains("T3 runs"), "{same}");
    }

    #[test]
    fn old_agent_rows_are_displayed_but_not_counted_or_retried() {
        let job = json!({
            "state": "completed", "results": [
                {"platform":"ubuntu","appId":"omp","appLabel":"OMP","status":"current"},
                {"platform":"ubuntu","appId":"antigravity-acp","appLabel":"Antigravity ACP (T3)",
                 "status":"failed","message":"The old agent's result.","legacy":true}
            ]
        });
        let view = update_results(&job, &clock(1_763_121_600_000.0));
        assert!(!view.retry);
        assert!(view.head_runs[2].text.contains("1 result, 1 current"));
        let ubuntu = view
            .hosts
            .iter()
            .find(|host| host.id == "ubuntu")
            .expect("Ubuntu");
        assert_eq!(ubuntu.items[1].app, "Antigravity ACP (T3)");
        assert_eq!(ubuntu.items[1].result, "Failed");
        assert_eq!(ubuntu.items[1].tip, "The old agent's result.");
    }

    #[test]
    fn archived_retry_hosts_stay_visible_outside_the_active_scope() {
        for with_active in [false, true] {
            let mut job = json!({
                "state":"completed","expectedResults":0,"scope":{},
                "results":[{"platform":"ubuntu","appId":"antigravity-acp",
                    "appLabel":"Antigravity ACP (T3)","status":"failed","message":"Saved outcome.","legacy":true}]
            });
            if with_active {
                job["scope"] = json!({"mac":["omp"]});
                job["expectedResults"] = json!(1);
                job["results"].as_array_mut().expect("saved rows").push(
                    json!({"platform":"mac","appId":"omp","appLabel":"OMP","status":"current"}),
                );
            }
            let view = update_results(&job, &clock(1_763_121_600_000.0));
            let ubuntu = view
                .hosts
                .iter()
                .find(|host| host.id == "ubuntu")
                .expect("saved Ubuntu history");
            assert_eq!(ubuntu.items[0].app, "Antigravity ACP (T3)");
            assert_eq!(ubuntu.items[0].tip, "Saved outcome.");
            assert_eq!(view.hosts.len(), if with_active { 2 } else { 1 });
            assert!(!view.retry);
        }
    }

    #[test]
    fn deferred_legacy_updates_show_an_outcome_without_asking_for_action() {
        let job = json!({
            "state":"completed","results":[
                {"platform":"ubuntu","appId":"antigravity-acp","appLabel":"Antigravity ACP (T3)",
                 "status":"action_required","message":"Update deferred.","legacy":true}
            ]
        });
        let view = update_results(&job, &clock(1_763_121_600_000.0));
        let ubuntu = view
            .hosts
            .iter()
            .find(|host| host.id == "ubuntu")
            .expect("Ubuntu row");
        assert_eq!(ubuntu.items[0].app, "Antigravity ACP (T3)");
        assert_eq!(ubuntu.items[0].result, "Update deferred");
        assert_eq!(ubuntu.items[0].tip, "Update deferred.");
        assert!(!view.retry);
    }

    #[test]
    fn a_finished_run_counts_each_trouble_apart_and_offers_retry_only_for_failed_or_unknown() {
        let job = json!({
            "state": "failed", "expectedResults": 7,
            "finishedAt": "2026-11-14T11:55:00Z",
            "results": [
                { "platform": "mac", "appId": "a", "status": "failed", "message": "boom" },
                { "platform": "mac", "appId": "b", "status": "unknown" },
                { "platform": "windows", "appId": "c", "status": "action_required", "message": "Quit Claude first" }
            ]
        });
        let view = update_results(&job, &clock(1_763_121_600_000.0));
        assert!(view.retry);
        assert!(view.head_runs[2].text.contains("3 results"));
        assert!(view.head_runs[2].text.contains("1 failed"));
        assert!(view.head_runs[2].text.contains("1 need action"));
        assert!(view.head_runs[2].text.contains("1 unknown"));
        let mac = view.hosts.iter().find(|host| host.id == "mac").unwrap();
        assert_eq!(mac.items[1].app, "b");
        assert_eq!(mac.items[1].result, "Unknown");
    }

    #[test]
    fn a_muse_catalog_row_reads_as_a_failure_updated_or_not() {
        let job = json!({
            "state": "completed",
            "results": [
                { "platform": "mac", "appId": "muse-code", "status": "restart_failed", "message": "models are not registered yet" },
                { "platform": "mac", "appId": "muse-code", "status": "failed", "message": "not registered yet" }
            ]
        });
        let view = update_results(&job, &clock(1_763_121_600_000.0));
        let mac = view.hosts.iter().find(|host| host.id == "mac").unwrap();
        assert_eq!(mac.items[0].result, "Updated, model refresh failed");
        assert_eq!(mac.items[0].tone, "crit");
        assert_eq!(mac.items[1].result, "Model refresh failed");
    }

    #[test]
    fn a_held_antigravity_row_names_the_build_waiting_for_review() {
        let job = json!({
            "state": "completed",
            "results": [{
                "platform": "mac", "appId": "antigravity-cli", "status": "held",
                "heldVersion": "1.24.0", "version": "1.23.1", "message": "sign-in hold"
            }]
        });
        let view = update_results(&job, &clock(1_763_121_600_000.0));
        let mac = view.hosts.iter().find(|host| host.id == "mac").unwrap();
        assert_eq!(mac.items[0].result, "Update held");
        assert_eq!(mac.items[0].tone, "warn");
        assert_eq!(
            mac.items[0].tip,
            "Update held: Antigravity 1.24.0 is waiting for a review; 1.23.1 stays installed."
        );
    }

    #[test]
    fn an_action_required_row_says_what_to_do_never_failed() {
        let job = json!({
            "state": "completed",
            "results": [
                { "platform": "mac", "appId": "a", "status": "action_required", "message": "Quit Claude to update" },
                { "platform": "mac", "appId": "b", "status": "action_required", "message": "OMP is in use (pid 4)" },
                { "platform": "windows", "appId": "c", "status": "action_required", "message": "The download was blocked" }
            ]
        });
        let view = update_results(&job, &clock(1_763_121_600_000.0));
        let mac = view.hosts.iter().find(|host| host.id == "mac").unwrap();
        assert_eq!(mac.items[0].result, "Quit to finish update");
        assert_eq!(mac.items[1].result, "In use, try later");
        let windows = view.hosts.iter().find(|host| host.id == "windows").unwrap();
        assert_eq!(windows.items[0].result, "Update it in the app");
    }

    #[test]
    fn the_elapsed_text_ticks_in_whole_fifteen_second_steps() {
        assert_eq!(elapsed_tick(1_763_121_601_000.0), 1_763_121_600_000.0);
        let job = json!({
            "state": "running", "results": [],
            "hosts": { "mac": { "state": "running", "currentApp": "codex-cli", "phase": "downloading",
                "phaseSince": "2026-11-14T11:55:00Z" } }
        });
        let first = update_results(&job, &clock(1_763_121_601_000.0));
        let second = update_results(&job, &clock(1_763_121_605_000.0));
        let item = |view: &Update| {
            view.hosts
                .iter()
                .find(|host| host.id == "mac")
                .unwrap()
                .items[0]
                .result
                .clone()
        };
        assert_eq!(item(&first), item(&second), "same tick, same JSON");
    }

    #[test]
    fn a_retry_job_names_only_the_computers_it_reruns() {
        let job = json!({
            "state": "running", "scope": { "mac": ["a"] },
            "results": [], "hosts": {}
        });
        let view = update_results(&job, &clock(1_763_121_600_000.0));
        assert_eq!(view.hosts.len(), 1);
        assert_eq!(view.hosts[0].id, "mac");
    }
}
