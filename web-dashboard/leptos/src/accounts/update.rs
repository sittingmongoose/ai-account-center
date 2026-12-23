use super::Page;
use super::model::{UpdHost, UpdItem};
use crate::host_labels::host_rows;
use crate::ui::*;
use leptos::prelude::*;
use serde_json::Value;
use std::sync::LazyLock;

pub fn app_row(key: &str) -> bool {
    !(key.ends_with("|current") || key.ends_with("|state") || key.ends_with("|more"))
}

#[derive(Clone, Debug, PartialEq)]
pub struct AppRow {
    pub app: String,
    pub cells: Vec<Option<UpdItem>>,
}

pub fn table(hosts: &[UpdHost]) -> Vec<AppRow> {
    let mut rows: Vec<AppRow> = Vec::new();
    for (col, host) in hosts.iter().enumerate() {
        for item in &host.items {
            let current = item.key.ends_with("|current");
            if !(app_row(&item.key) || current) {
                continue;
            }
            let at = match rows.iter().position(|r| r.app == item.app) {
                Some(i) => i,
                None => {
                    rows.push(AppRow {
                        app: item.app.clone(),
                        cells: vec![None; hosts.len()],
                    });
                    rows.len() - 1
                }
            };
            rows[at].cells[col] = Some(item.clone());
        }
    }
    rows
}

pub fn host_state(host: &UpdHost) -> Option<UpdItem> {
    host.items
        .iter()
        .find(|i| !app_row(&i.key) && !i.key.ends_with("|current"))
        .cloned()
}

static UPDATE_APPS_PER_HOST: LazyLock<u32> = LazyLock::new(|| {
    let table: Value =
        serde_json::from_str(include_str!("../../../../config/tables/app-updates.json"))
            .expect("app update catalog");
    table["labels"]
        .as_object()
        .expect("active app labels")
        .len() as u32
});

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UpdateWords {
    pub running: bool,
    pub done: bool,
    pub count: u32,
    pub total: u32,
    pub tip: String,
    pub summary: String,
}

fn state_of(job: Option<&serde_json::Value>) -> &str {
    job.and_then(|j| j.get("state"))
        .and_then(|s| s.as_str())
        .unwrap_or("")
}

pub fn is_active_result(row: &Value) -> bool {
    row.is_object() && row["legacy"] != true && row["appId"] != "antigravity-acp"
}

pub fn active_results(job: Option<&Value>) -> impl Iterator<Item = &Value> + Clone {
    job.and_then(|j| j.get("results"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|row| is_active_result(row))
}

pub fn is_catalog_pending(row: &serde_json::Value) -> bool {
    let status = row.get("status").and_then(|s| s.as_str()).unwrap_or("");
    if status != "restart_failed" && status != "failed" {
        return false;
    }
    row.get("message")
        .and_then(|m| m.as_str())
        .is_some_and(|m| m.contains("not registered yet"))
}

pub fn update_total(job: Option<&serde_json::Value>) -> u32 {
    let expected = job
        .and_then(|j| j.get("expectedResults"))
        .and_then(Value::as_f64);
    crate::words::update_total(expected, host_rows().len(), *UPDATE_APPS_PER_HOST) as u32
}

pub fn update_running_hosts(job: Option<&serde_json::Value>) -> Vec<String> {
    if state_of(job) != "running" {
        return Vec::new();
    }
    match job.and_then(|j| j.get("hosts")).filter(|v| v.is_object()) {
        Some(hosts) => host_rows()
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| {
                hosts
                    .get(id)
                    .and_then(|h| h.get("state"))
                    .and_then(|s| s.as_str())
                    == Some("running")
            })
            .collect(),
        None => job
            .and_then(|j| j.get("activePlatform"))
            .and_then(|p| p.as_str())
            .map(|p| vec![p.to_string()])
            .unwrap_or_default(),
    }
}

fn list_words(words: &[String]) -> String {
    match words.split_last() {
        None => String::new(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

fn platform_label(id: &str) -> String {
    if id == "linux" {
        return "Linux".into();
    }
    if let Some((_, label)) = host_rows().into_iter().find(|(row, _)| row == id) {
        return label;
    }
    match id.chars().next() {
        Some(first) => first.to_uppercase().collect::<String>() + &id[first.len_utf8()..],
        None => "Unknown".into(),
    }
}

fn comma(count: u32, word: &str) -> String {
    if count > 0 {
        format!(", {count} {word}")
    } else {
        String::new()
    }
}

fn dot(count: u32, word: &str) -> String {
    if count > 0 {
        format!(" · {count} {word}")
    } else {
        String::new()
    }
}

pub fn update_words(job: Option<&serde_json::Value>, done: bool) -> UpdateWords {
    let results = active_results(job);
    let count_status = |status| {
        results
            .clone()
            .filter(|row| row["status"] == status)
            .count() as u32
    };
    let failed = count_status("failed") + count_status("restart_failed");
    let action = count_status("action_required");
    let held = count_status("held");
    let catalog = results
        .clone()
        .filter(|row| is_catalog_pending(row))
        .count() as u32;
    let catalog_words = if catalog > 0 {
        format!(
            "{catalog} model{} not yet registered",
            if catalog == 1 { "" } else { "s" }
        )
    } else {
        String::new()
    };
    let running = state_of(job) == "running";
    let count = results.count() as u32;
    let tip = if running {
        let where_ = list_words(
            &update_running_hosts(job)
                .iter()
                .map(|id| platform_label(id))
                .collect::<Vec<_>>(),
        );
        let where_ = if where_.is_empty() {
            "your computers".to_string()
        } else {
            where_
        };
        format!("Updating apps on {where_} · running apps may restart")
    } else if job.is_some() {
        let catalog_part = if catalog_words.is_empty() {
            String::new()
        } else {
            format!(", {catalog_words}")
        };
        format!(
            "Last run {}: {count} results{}{}{}{catalog_part}. Details under Accounts & Settings.",
            state_of(job),
            comma(failed, "failed"),
            comma(action, "need action"),
            comma(held, "held")
        )
    } else {
        format!(
            "Update the Claude and Codex apps and CLIs on {}",
            list_words(
                &host_rows()
                    .into_iter()
                    .map(|(_, label)| label)
                    .collect::<Vec<_>>()
            )
        )
    };
    let summary = if job.is_none() {
        String::new()
    } else {
        format!(
            "{count} results{}{}{}{}",
            dot(failed, "failed"),
            dot(action, "need action"),
            dot(held, "held"),
            if catalog_words.is_empty() {
                String::new()
            } else {
                format!(" · {catalog_words}")
            }
        )
    };
    UpdateWords {
        running,
        done: !running && done,
        count,
        total: update_total(job),
        tip,
        summary,
    }
}

pub fn short_word(result: &str) -> String {
    let r = result.trim();
    if let Some(version) = r.strip_prefix("Updated to ") {
        return format!("→ {version}");
    }
    let short = match r {
        "Already current" => "current",
        "Not installed" => "not installed",
        "Failed" => "failed",
        "Updated, restart failed" => "restart failed",
        "Quit to finish update" => "quit to finish",
        "Needs action" => "needs action",
        "Codex busy, try later" => "busy, try later",
        "In use, try later" => "in use, try later",
        "Update it in the app" => "update in the app",
        "Update held" => "held",
        "Skipped: cancelled" => "skipped",
        "Updated, model refresh failed" => "updated, model refresh failed",
        "Model refresh failed" => "model refresh failed",
        "Check timed out" | "Timed out" => "timed out",
        "Unknown" | "Unknown result" => "unknown",
        "Running" => "running",
        _ if r.starts_with("Unknown: ") && r.ends_with("not reachable") => "not reachable",
        _ => "",
    };
    if !short.is_empty() {
        return short.to_string();
    }
    let mut chars = r.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

pub fn tiny_word(result: &str) -> String {
    let r = result.trim();
    if let Some(version) = r.strip_prefix("Updated to ") {
        return format!("→{version}");
    }
    let step = r.split(" · ").next().unwrap_or(r);
    let tiny = match step {
        "Already current" => "✓",
        "Updated" => "updated",
        "Not installed" => "absent",
        "Failed" | "Installer failed" => "failed",
        "Updated, restart failed" => "failed",
        "Quit to finish update" => "quit",
        "Needs action" => "action",
        "Codex busy, try later" => "busy",
        "In use, try later" => "in use",
        "Update it in the app" => "in app",
        "Update held" => "held",
        "Skipped: cancelled" => "skipped",
        "Updated, model refresh failed" | "Model refresh failed" => "models failed",
        "Check timed out" | "Timed out" => "timed out",
        "Unknown" | "Unknown result" => "unknown",
        "Sign-in needed" => "sign-in",
        "Blocked by policy" => "policy",
        "Another copy runs" => "other copy",
        "Updated the wrong copy" => "wrong copy",
        "Folder not writable" => "locked",
        "T3 reply lost" => "reply lost",
        "T3 not installed" => "no T3",
        "T3 not ready" => "T3 slow",
        "After T3 restarts" => "pending",
        "Running" => "running",
        "Checking" => "check",
        "Downloading" => "fetch",
        "Updating" => "update",
        _ if r.starts_with("Unknown: ") && r.ends_with("not reachable") => "offline",
        _ => "",
    };
    if tiny.is_empty() {
        short_word(r)
    } else {
        tiny.to_string()
    }
}

pub fn tiny_lead(result: &str) -> Option<&'static str> {
    (result.trim() == "Updated, model refresh failed").then_some("updated")
}

fn em_600(c: char) -> f64 {
    let thousandths = match c {
        '0' => 677,
        '1' => 387,
        '2' => 557,
        '3' => 579,
        '4' => 615,
        '5' => 581,
        '6' => 615,
        '7' => 561,
        '8' => 598,
        '9' => 619,
        '.' => 275,
        '-' => 493,
        '+' | '~' => 544,
        '_' => 466,
        ' ' => 193,
        'a' | 'k' => 558,
        'b' | 'd' | 'g' | 'p' | 'q' => 621,
        'c' => 552,
        'e' => 571,
        'f' => 370,
        'h' | 'n' => 612,
        'i' | 'j' | 'l' => 260,
        'm' => 941,
        'o' => 597,
        'r' => 390,
        's' => 494,
        't' => 406,
        'u' => 604,
        'v' | 'y' => 536,
        'w' => 800,
        'x' => 587,
        'z' => 513,
        _ => 1000,
    };
    f64::from(thousandths) / 1000.0
}

pub fn text_width(text: &str, px: f64) -> f64 {
    text.chars().map(em_600).sum::<f64>() * px
}

const COMPACT_PAD: f64 = 8.0;
const COMPACT_GAP: f64 = 3.0;
const COMPACT_FONT: f64 = 10.5;
const WIDE_FONT: f64 = 12.0;

pub fn column_width(width: f64, hosts: usize, compact: bool) -> f64 {
    let h = hosts.max(1) as f64;
    if compact {
        return (width - 2.0 * COMPACT_PAD - COMPACT_GAP * (h - 1.0)) / h;
    }
    let room = width - 32.0 - 12.0 * h;
    let share = room / (1.3 + h);
    if 1.3 * share >= 130.0 {
        share
    } else {
        (room - 130.0) / h
    }
}

pub fn cell_words(result: &str, wide: f64, tiny: f64) -> (String, String) {
    let r = result.trim();
    if let Some(version) = r.strip_prefix("Updated to ") {
        let fit = |text: String, px: f64, col: f64| {
            if text_width(&text, px) * 1.03 + 1.0 <= col {
                text
            } else {
                "updated".to_string()
            }
        };
        return (
            fit(format!("→ {version}"), WIDE_FONT, wide),
            fit(format!("→{version}"), COMPACT_FONT, tiny),
        );
    }
    (short_word(r), tiny_word(r))
}

pub fn host_tiny(state: &UpdItem) -> String {
    match state.app.as_str() {
        "No results from this computer" => "no results".into(),
        "Waiting for its turn" => "waiting".into(),
        "Starting" => "starting".into(),
        "Checking the apps" | "More apps" => "running".into(),
        other => short_word(other),
    }
}

pub fn short_labels(labels: &[String]) -> Vec<String> {
    let short: Vec<String> = labels
        .iter()
        .map(|label| {
            let first = label.split_whitespace().next().unwrap_or("");
            if first.chars().count() > 6 {
                first.chars().take(3).collect()
            } else {
                first.to_string()
            }
        })
        .collect();
    short
        .iter()
        .zip(labels)
        .map(|(s, full)| {
            if s.is_empty() || short.iter().filter(|o| *o == s).count() > 1 {
                full.clone()
            } else {
                s.clone()
            }
        })
        .collect()
}

const WIDE_COLUMN_MIN: f64 = 100.0;

pub fn compact_table(width: f64, hosts: usize) -> bool {
    let hosts = hosts as f64;
    (width - 32.0 - 12.0 * hosts) / (1.3 + hosts) < WIDE_COLUMN_MIN
}

fn full_words(item: &UpdItem) -> String {
    [item.result.clone(), item.tip.clone()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

fn hover_words(item: &UpdItem) -> String {
    std::iter::once(full_words(item))
        .chain(item.commands.iter().cloned())
        .collect::<Vec<_>>()
        .join("\n")
}

fn tone_class(tone: &str) -> &'static str {
    match tone {
        "good" => "w-good",
        "crit" => "w-crit",
        "warn" => "w-warn",
        "run" => "w-acc",
        _ => "q3",
    }
}

fn glyph_id(platform: &str) -> String {
    match platform {
        "apple" => "mac".into(),
        other => other.into(),
    }
}

#[component]
pub fn UpdateCard(page: Page) -> impl IntoView {
    let update = Memo::new(move |_| {
        page.view
            .with(|v| v.as_ref().map(|v| v.update.clone()).unwrap_or_default())
    });
    let wide = window()
        .inner_width()
        .ok()
        .and_then(|w| w.as_f64())
        .unwrap_or(1280.0)
        >= 900.0;
    let open = RwSignal::new(wide);
    let expanded = RwSignal::new(Vec::<String>::new());
    let rows = Memo::new(move |_| update.with(|u| table(&u.hosts)));
    let hosts = Memo::new(move |_| update.with(|u| u.hosts.clone()));
    let card = NodeRef::<leptos::html::Section>::new();
    let card_width = RwSignal::new(0.0f64);
    Effect::new(move |_| {
        if let Some(el) = card.get() {
            crate::ui::charts::observe_size(&el, move |w, _| card_width.set(w.round()));
        }
    });
    let compact = Memo::new(move |_| compact_table(card_width.get(), hosts.with(|h| h.len())));
    let columns = Memo::new(move |_| {
        let (w, h) = (card_width.get(), hosts.with(|h| h.len()));
        (column_width(w, h, false), column_width(w, h, true))
    });
    view! {
        <section class="plate ac-card upd" data-probe="update-card" node_ref=card>
            <button type="button" class="upd-head" aria-expanded=move || if open.get() { "true" } else { "false" }
                on:click=move |_| open.update(|o| *o = !*o)>
                <span class="uh-title"><Icon name="download"/><h2>"Update apps"</h2></span>
                <span class="uh-line tnum">{move || runs_view(update.with(|u| u.head_runs.clone()))}</span>
                {move || update.with(|u| u.shown && !u.hosts.is_empty()).then(|| view! {
                    <span class="uh-chev" class:open=move || open.get()><Icon name="chev-down"/></span>
                })}
            </button>
            <Show when=move || update.with(|u| u.shown && u.running)>
                <div class="upd-cancel">
                    <button type="button" class="btn sm" data-probe="update-cancel"
                        title="Finishes the update running now, then skips the queued apps. Finished updates stay as they are."
                        disabled=move || update.with(|u| u.cancelling)
                        on:click=move |_| page.send("update-cancel", "")>
                        {move || if update.with(|u| u.cancelling) { "Cancelling…" } else { "Cancel" }}
                    </button>
                </div>
            </Show>
            <Show when=move || update.with(|u| u.shown && u.retry && !u.running)>
                <div class="upd-retry">
                    <button type="button" class="btn sm" data-probe="update-retry"
                        title="Runs only the apps that failed or were not checked in the last run, on the computers where they failed."
                        disabled=move || page.busy.get()
                        on:click=move |_| page.send("update-retry", "")>
                        "Retry failed"
                    </button>
                </div>
            </Show>
            <Show when=move || open.get() && update.with(|u| u.shown && !u.hosts.is_empty())>
                <div class="upd-table" class:compact=move || compact.get() role="table" aria-label="Update apps results"
                    style=move || format!("--hosts:{}", hosts.with(|h| h.len()))>
                    <div class="ut-row ut-head" role="row">
                        <span class="ut-app cap" role="columnheader">"App"</span>
                        {move || {
                            let hosts = hosts.get();
                            let short = short_labels(&hosts.iter().map(|h| h.label.clone()).collect::<Vec<_>>());
                            hosts.into_iter().zip(short).map(|(h, short)| {
                                let state = host_state(&h);
                                view! {
                                    <span class="ut-host" role="columnheader" title=h.label.clone()>
                                        <span class="ut-hname"><PlatformGlyph id=glyph_id(&h.platform)/><span class="cap">{h.label.clone()}</span><span class="ut-hs" aria-hidden="true">{short}</span></span>
                                        {state.map(|s| {
                                            let words = if s.result.is_empty() { s.app.clone() } else { format!("{} · {}", s.app, s.result) };
                                            let tone = tone_class(&s.tone);
                                            view! {
                                                <span class=format!("ut-hstate {tone}") class:running=s.running>{words}</span>
                                                <span class=format!("ut-hst {tone}") class:running=s.running aria-hidden="true">{host_tiny(&s)}</span>
                                            }
                                        })}
                                    </span>
                                }
                            }).collect_view()
                        }}
                    </div>
                    <For each=move || rows.get() key=|r| format!("{r:?}") children=move |r: AppRow| {
                        let app = r.app.clone();
                        let app2 = r.app.clone();
                        let app3 = r.app.clone();
                        let is_open = Memo::new(move |_| expanded.with(|e| e.contains(&app)));
                        let details: Vec<(String, String, Vec<String>)> = r.cells.iter().enumerate().filter_map(|(i, c)| {
                            let c = c.as_ref()?;
                            let words = full_words(c);
                            if words.is_empty() { return None; }
                            let host = hosts.with_untracked(|h| h.get(i).map(|h| h.label.clone()).unwrap_or_default());
                            Some((host, words, c.commands.clone()))
                        }).collect();
                        let has_details = !details.is_empty();
                        view! {
                            <div class="ut-item" class:open=move || is_open.get()>
                                <button type="button" class="ut-row" role="row" disabled=!has_details
                                    aria-expanded=move || if is_open.get() { "true" } else { "false" }
                                    on:click=move |_| expanded.update(|e| {
                                        if let Some(i) = e.iter().position(|a| a == &app2) { e.remove(i); } else { e.push(app2.clone()); }
                                    })>
                                    <span class="ut-app" role="rowheader">
                                        {has_details.then(|| view! { <Icon name="chev-right" class="ut-chev"/> })}
                                        <span>{app3}</span>
                                    </span>
                                    {r.cells.into_iter().map(|c| match c {
                                        Some(c) => {
                                            let (r1, r2) = (c.result.clone(), c.result.clone());
                                            view! {
                                                <span class=format!("ut-cell {}", tone_class(&c.tone)) class:running=c.running role="cell"
                                                    title=hover_words(&c) aria-label=(!c.result.is_empty()).then(|| c.result.clone())>
                                                    <span class="ut-w">{move || cell_words(&r1, columns.get().0, columns.get().1).0}</span>
                                                    {tiny_lead(&c.result).map(|lead| view! { <span class="ut-l" aria-hidden="true">{lead}</span> })}
                                                    <span class="ut-t" aria-hidden="true">{move || cell_words(&r2, columns.get().0, columns.get().1).1}</span>
                                                    {c.running.then(|| view! { <span class="ut-bar"></span> })}
                                                </span>
                                            }.into_any()
                                        }
                                        None => view! { <span class="ut-cell q4" role="cell">"–"</span> }.into_any(),
                                    }).collect_view()}
                                </button>
                                <Show when=move || is_open.get()>
                                    <ul class="ut-details">
                                        {details.iter().map(|(host, tip, commands)| view! {
                                            <li><b>{host.clone()}</b>" "{tip.clone()}
                                                {commands.iter().map(|command| view! { <code class="ut-cmd">{command.clone()}</code> }).collect_view()}
                                            </li>
                                        }).collect_view()}
                                    </ul>
                                </Show>
                            </div>
                        }
                    }/>
                </div>
            </Show>
            <p class="upd-note q3">
                <span class="by-header">"Runs from Update apps in the header"</span>
                <span class="by-topbar">"Runs from Update apps in the top bar"</span>
                <span class="by-rail">"Runs from Update apps in the side rail"</span>
            </p>
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(key: &str, app: &str, result: &str) -> UpdItem {
        UpdItem {
            key: key.into(),
            app: app.into(),
            result: result.into(),
            ..Default::default()
        }
    }

    fn job(json: &str) -> serde_json::Value {
        serde_json::from_str(json).expect("the job is JSON")
    }

    #[test]
    fn a_running_job_counts_its_results_and_names_its_computer() {
        let job = job(
            r#"{"state":"running","activePlatform":"mac","results":[{"status":"updated"},{"status":"current"}]}"#,
        );
        assert_eq!(
            update_words(Some(&job), false),
            UpdateWords {
                running: true,
                done: false,
                count: 2,
                total: 84,
                tip: "Updating apps on Mac · running apps may restart".into(),
                summary: "2 results".into(),
            }
        );
    }

    #[test]
    fn the_jobs_own_expected_results_wins_over_the_row_count() {
        let running = job(r#"{"state":"running","expectedResults":32,"results":[]}"#);
        assert_eq!(update_words(Some(&running), false).total, 32);
        let done = job(r#"{"state":"completed","expectedResults":24,"results":[]}"#);
        assert_eq!(update_words(Some(&done), false).total, 24);
        assert_eq!(update_words(None, false).total, 84);
    }

    #[test]
    fn every_running_computer_is_named_in_the_registry_order() {
        let all = job(r#"{"state":"running","activePlatform":"ubuntu","hosts":{
                "ubuntu":{"state":"running"},"mac":{"state":"running"},
                "windows":{"state":"running"},"nas1":{"state":"running"}},"results":[]}"#);
        assert_eq!(
            update_words(Some(&all), false).tip,
            "Updating apps on Ubuntu, Mac, Windows and Nas1 · running apps may restart"
        );
        let one = job(r#"{"state":"running","hosts":{
                "ubuntu":{"state":"done"},"mac":{"state":"done"},
                "windows":{"state":"done"},"nas1":{"state":"running"}},"results":[]}"#);
        assert_eq!(
            update_words(Some(&one), false).tip,
            "Updating apps on Nas1 · running apps may restart"
        );
    }

    #[test]
    fn a_job_saved_before_hosts_reads_its_single_computer() {
        let job = job(r#"{"state":"running","activePlatform":"windows","hosts":{
                "ubuntu":{"state":"done"},"mac":{"state":"done"},"windows":{"state":"running"}},"results":[]}"#);
        assert_eq!(
            update_words(Some(&job), false).tip,
            "Updating apps on Windows · running apps may restart"
        );
    }

    #[test]
    fn no_job_says_where_the_update_runs() {
        assert_eq!(
            update_words(None, false).tip,
            "Update the Claude and Codex apps and CLIs on Ubuntu, Mac, Windows, Nas1, Alexis PC, Odroid and 1070ti"
        );
        assert_eq!(update_words(None, false).count, 0);
    }

    #[test]
    fn done_is_the_job_finishing_not_the_press() {
        let failed = job(r#"{"state":"completed","results":[{"status":"failed"}]}"#);
        assert!(update_words(Some(&failed), true).done);
        let running = job(r#"{"state":"running","results":[]}"#);
        assert!(!update_words(Some(&running), true).done);
    }

    #[test]
    fn archived_app_failures_do_not_count_in_the_header_or_progress() {
        let mut saved = job(r#"{"state":"completed","expectedResults":1,"results":[
            {"appId":"omp","status":"current"},
            {"appId":"antigravity-acp","status":"failed","legacy":true}
        ]}"#);
        let words = update_words(Some(&saved), false);
        assert_eq!(words.summary, "1 results");
        assert!(words.tip.contains("1 results."));
        saved["state"] = serde_json::json!("running");
        let words = update_words(Some(&saved), false);
        assert_eq!((words.count, words.total), (1, 1));
        saved
            .as_object_mut()
            .expect("job")
            .remove("expectedResults");
        assert_eq!(update_words(Some(&saved), false).total, 84);
    }

    #[test]
    fn each_kind_of_trouble_has_its_own_count() {
        let action = job(
            r#"{"state":"completed","results":[{"status":"updated"},{"status":"action_required"},{"status":"action_required"}]}"#,
        );
        let action = update_words(Some(&action), false);
        assert_eq!(action.summary, "3 results · 2 need action");
        let one = job(r#"{"state":"completed","results":[{"status":"action_required"}]}"#);
        let one = update_words(Some(&one), false);
        assert!(one.tip.contains("1 need action"), "{}", one.tip);
        let held =
            job(r#"{"state":"completed","results":[{"status":"current"},{"status":"held"}]}"#);
        let held = update_words(Some(&held), false);
        assert_eq!(held.summary, "2 results · 1 held");
        assert!(held.tip.contains("2 results, 1 held."), "{}", held.tip);
        let clean = job(r#"{"state":"completed","results":[{"status":"updated"}]}"#);
        assert_eq!(update_words(Some(&clean), false).summary, "1 results");
    }

    #[test]
    fn a_catalog_that_lagged_the_binary_is_named() {
        let job = job(
            r#"{"state":"failed","results":[{"status":"updated"},{"status":"restart_failed",
                "message":"The new models are not registered yet. Open Muse once on this computer, then run Update apps again."}]}"#,
        );
        let words = update_words(Some(&job), false);
        assert_eq!(
            words.summary,
            "2 results · 1 failed · 1 model not yet registered"
        );
        assert!(
            words
                .tip
                .contains("Last run failed: 2 results, 1 failed, 1 model not yet registered."),
            "{}",
            words.tip
        );
    }

    #[test]
    fn one_row_per_app_with_a_line_per_computer() {
        let hosts = vec![
            UpdHost {
                id: "mac".into(),
                label: "Mac".into(),
                platform: "apple".into(),
                items: vec![
                    item("mac|codex-cli", "Codex CLI", "Already current"),
                    item("mac|claude-code", "Claude Code", "Updated to 2.1.0"),
                ],
            },
            UpdHost {
                id: "windows".into(),
                label: "Windows".into(),
                platform: "windows".into(),
                items: vec![item("windows|state", "Waiting for its turn", "")],
            },
            UpdHost {
                id: "ubuntu".into(),
                label: "Ubuntu".into(),
                platform: "ubuntu".into(),
                items: vec![
                    item("ubuntu|claude-code", "Claude Code", "Already current"),
                    item("ubuntu|current", "T3 Code", "Checking · 45s"),
                ],
            },
        ];
        let rows = table(&hosts);
        let apps: Vec<&str> = rows.iter().map(|r| r.app.as_str()).collect();
        assert_eq!(apps, ["Codex CLI", "Claude Code", "T3 Code"]);
        assert_eq!(rows[1].cells[2].as_ref().unwrap().result, "Already current");
        assert!(rows[1].cells[1].is_none());
        assert_eq!(rows[2].cells[2].as_ref().unwrap().result, "Checking · 45s");
        assert_eq!(host_state(&hosts[1]).unwrap().app, "Waiting for its turn");
        assert!(host_state(&hosts[2]).is_none());
    }

    #[test]
    fn cells_say_it_short_and_keep_the_sentence() {
        assert_eq!(short_word("Updated to 2.1.3"), "→ 2.1.3");
        assert_eq!(short_word("Already current"), "current");
        assert_eq!(short_word("Quit to finish update"), "quit to finish");
        assert_eq!(short_word("Unknown: Mac not reachable"), "not reachable");
        assert_eq!(short_word("Checking · 45s"), "checking · 45s");
        assert_eq!(
            short_word("A word from a newer server"),
            "a word from a newer server"
        );
        let item = UpdItem {
            result: "Failed".into(),
            tip: "The download stopped.".into(),
            ..Default::default()
        };
        assert_eq!(full_words(&item), "Failed · The download stopped.");
        assert_eq!(hover_words(&item), "Failed · The download stopped.");
        let broken = UpdItem {
            commands: vec!["uv one".into(), "uv two".into()],
            ..item
        };
        assert_eq!(
            hover_words(&broken),
            "Failed · The download stopped.\nuv one\nuv two"
        );
    }

    #[test]
    fn narrow_tables_use_short_words_that_never_break() {
        assert_eq!(tiny_word("Already current"), "✓");
        assert_eq!(tiny_word("Updated to 2.1.3"), "→2.1.3");
        assert_eq!(tiny_word("Quit to finish update"), "quit");
        assert_eq!(tiny_word("Installer failed"), "failed");
        assert_eq!(tiny_word("Updated, restart failed"), "failed");
        assert_eq!(short_word("Updated, restart failed"), "restart failed");
        assert_eq!(tiny_word("Unknown: Nas1 not reachable"), "offline");
        assert_eq!(tiny_word("Checking · 45s"), "check");
        assert_eq!(
            tiny_word("A word from a newer server"),
            "a word from a newer server"
        );
        let labels: Vec<String> = [
            "Mac",
            "Windows",
            "Ubuntu",
            "Nas1",
            "Alexis PC",
            "Odroid",
            "1070ti",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_eq!(
            short_labels(&labels),
            ["Mac", "Win", "Ubuntu", "Nas1", "Alexis", "Odroid", "1070ti"]
        );
        let twins: Vec<String> = ["Alexis PC", "Alexis Mac"]
            .into_iter()
            .map(String::from)
            .collect();
        assert_eq!(short_labels(&twins), twins);
        let none = UpdItem {
            app: "No results from this computer".into(),
            ..Default::default()
        };
        assert_eq!(host_tiny(&none), "no results");
    }

    #[test]
    fn a_failed_model_refresh_reads_as_a_failure_and_says_whether_the_app_updated() {
        assert_eq!(tiny_word("Updated, model refresh failed"), "models failed");
        assert_eq!(tiny_lead("Updated, model refresh failed"), Some("updated"));
        assert_eq!(tiny_word("Model refresh failed"), "models failed");
        assert_eq!(tiny_lead("Model refresh failed"), None);
        assert_eq!(
            short_word("Updated, model refresh failed"),
            "updated, model refresh failed"
        );
        assert_eq!(short_word("Model refresh failed"), "model refresh failed");
        assert_eq!(tiny_word("Updated the wrong copy"), "wrong copy");
        assert_eq!(tiny_word("T3 reply lost"), "reply lost");
        assert_eq!(tiny_word("Another copy runs"), "other copy");
        assert_eq!(tiny_word("Timed out"), "timed out");
        assert_eq!(tiny_lead("Updated, restart failed"), None);
    }

    #[test]
    fn an_update_names_its_version_only_where_the_whole_version_fits() {
        let (wide, tiny) = (column_width(357.0, 7, false), column_width(357.0, 7, true));
        assert!((tiny - 46.14).abs() < 0.01);
        assert_eq!(cell_words("Updated to 2.1.3", wide, tiny).1, "→2.1.3");
        assert_eq!(
            cell_words("Updated to 26.1113.36452.0", wide, tiny).1,
            "updated"
        );
        assert_eq!(
            cell_words("Updated to 0.1.10-nightly.20261113.4616", wide, tiny).1,
            "updated"
        );
        let wide = column_width(947.0, 7, false);
        assert!(wide > 100.0 && wide < 100.5);
        assert_eq!(
            cell_words("Updated to 0.1.10-nightly.20261113.4616", wide, 0.0).0,
            "updated"
        );
        assert_eq!(
            cell_words("Updated to 26.1113.36452.0", wide, 0.0).0,
            "updated"
        );
        assert_eq!(cell_words("Updated to 2.1.3", wide, 0.0).0, "→ 2.1.3");
        let wide = column_width(1840.0, 7, false);
        assert_eq!(
            cell_words("Updated to 0.1.10-nightly.20261113.4616", wide, 0.0).0,
            "→ 0.1.10-nightly.20261113.4616"
        );
        assert_eq!(
            cell_words("Updated to 26.1113.36452.0", wide, 0.0).0,
            "→ 26.1113.36452.0"
        );
        assert_eq!(
            cell_words("Quit to finish update", 50.0, 50.0),
            ("quit to finish".to_string(), "quit".to_string())
        );
        assert!(text_width("26.1113.36452.0", 11.0) >= 77.9);
        assert!((text_width("updated", 11.0) - 44.0).abs() < 0.5);
    }

    #[test]
    fn the_table_is_compact_whenever_a_computer_column_would_cut_its_words() {
        assert!(compact_table(374.0, 7));
        assert!(compact_table(640.0, 7));
        assert!(compact_table(730.0, 7));
        assert!(!compact_table(1840.0, 7));
        assert!(compact_table(945.0, 7));
        assert!(!compact_table(947.0, 7));
        assert!(!compact_table(374.0, 1));
        assert!(compact_table(0.0, 7));
    }
}
