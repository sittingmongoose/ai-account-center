//! The Model Scoreboard (docs/scoreboard.md, view v1): which models to use for which work.
//!
//! The server computes every value, interval, rank and verdict from the agent reports and the catalog; this page only
//! lays them out. Observed work and planned benchmarks stay in separate columns, every value shows how many runs are
//! behind it, and a row without enough runs is shown apart, unranked.

use crate::api::{FetchError, Link, Refresh, Run, nullable, send};
use crate::fmt;
use crate::scoreboard_arrange::{self as arr, Line, RowFilter, RowKeys, RowRef, SortKey};
use crate::status::{SheetGrab, sheet_drag_style};
use crate::ui::*;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::time::Duration;

pub const SCOREBOARD_VIEW_VERSION: u32 = 1;
const VIEW_KEY: &str = "aac.scoreboard.view.v1";

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ScoreboardView {
    pub version: u32,
    #[serde(deserialize_with = "nullable")]
    pub generated_at: String,
    /// A server cache hit's age at the read: every age in the view counts from the compose that
    /// produced it, so the page's own clock starts this far in (L1). Absent from an older
    /// server (0).
    pub cache_age_seconds: f64,
    pub refresh: Option<Refresh>,
    #[serde(deserialize_with = "nullable")]
    pub sources: Vec<SbSource>,
    pub catalog: Catalog,
    #[serde(deserialize_with = "nullable")]
    pub uses: Vec<Use>,
    #[serde(deserialize_with = "nullable")]
    pub recent: Vec<RunSummary>,
    /// Models by effort with verdicts per job (CONTRACT-spend-bymodel.md). Absent until the server sends it: the page
    /// says so and invents nothing.
    pub by_model: Option<ByModel>,
    /// Runs read but never scored, by reason (`Unscored::read`). Absent from an older server: the page shows no note.
    /// Kept as JSON and read by hand: a derived reader is more WebAssembly than the page's size limit leaves.
    pub unscored: Option<serde_json::Value>,
    /// Scoreboard v2: grouping and sort keys per by-model row (absent from an older server: no grouping).
    pub groups: Option<arr::Groups>,
    /// The server filters applied, and whether the server can filter at all.
    pub filters: Option<FiltersView>,
    pub history: Option<History>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FiltersView {
    pub available: bool,
    pub from: Option<String>,
    pub to: Option<String>,
    pub source: Option<String>,
    pub task_type: Option<String>,
    #[serde(deserialize_with = "nullable")]
    pub task_types: Vec<TaskRef>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskRef {
    #[serde(deserialize_with = "nullable")]
    pub id: String,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct History {
    pub store: Option<String>,
    pub runs: Option<u64>,
    pub importing: bool,
}

/// Runs the server read but could not score (`unscored` in the view), so none is hidden without a word.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Unscored {
    pub total: u32,
    /// Run files past the reader scan limit (the newest days are kept, named in the Sources list).
    pub scan_limit: u32,
    /// Run files the reader refused (named in the Sources list).
    pub unreadable: u32,
    pub no_model: u32,
    pub no_task_type: u32,
    pub unknown_model: u32,
    pub unknown_task_type: u32,
    /// The written ids of the unknown models, most runs first (the top 20). The view's `examples` are not read: the
    /// note names reasons and ids, and the bundle has no room to spare.
    pub unknown_models: Vec<UnknownModel>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UnknownModel {
    pub id: String,
    pub runs: u32,
}

impl Unscored {
    /// From the view's `unscored` JSON. A count that is missing or not a whole number reads as 0 (a total of 0 shows
    /// no note); an unknown model without a text id is left out.
    pub fn read(v: &serde_json::Value) -> Unscored {
        let count = |v: &serde_json::Value, key: &str| {
            v.get(key)
                .and_then(serde_json::Value::as_u64)
                .map_or(0, |n| u32::try_from(n).unwrap_or(u32::MAX))
        };
        Unscored {
            total: count(v, "total"),
            scan_limit: count(v, "scanLimit"),
            unreadable: count(v, "unreadable"),
            no_model: count(v, "noModel"),
            no_task_type: count(v, "noTaskType"),
            unknown_model: count(v, "unknownModel"),
            unknown_task_type: count(v, "unknownTaskType"),
            unknown_models: v
                .get("unknownModels")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|m| {
                    Some(UnknownModel {
                        id: m.get("id")?.as_str()?.to_string(),
                        runs: count(m, "runs"),
                    })
                })
                .collect(),
        }
    }
}

/// The by-model view: one row per model at one effort. Every word and number is decided on the server.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ByModel {
    pub default_view: Option<String>,
    #[serde(deserialize_with = "nullable")]
    pub intro: String,
    #[serde(deserialize_with = "nullable")]
    pub read_note: Vec<Run>,
    pub read_link: Option<ReadLink>,
    #[serde(deserialize_with = "nullable")]
    pub band_summary: String,
    #[serde(deserialize_with = "nullable")]
    pub views: Vec<ModelsView>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ReadLink {
    #[serde(deserialize_with = "nullable")]
    pub label: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelsView {
    #[serde(deserialize_with = "nullable")]
    pub id: String,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    #[serde(deserialize_with = "nullable")]
    pub short: String,
    #[serde(deserialize_with = "nullable")]
    pub meta: Vec<Run>,
    #[serde(deserialize_with = "nullable")]
    pub picks: Vec<Pick>,
    #[serde(deserialize_with = "nullable")]
    pub jobs: Vec<Job>,
    #[serde(deserialize_with = "nullable")]
    pub models: Vec<ModelRow>,
    #[serde(deserialize_with = "nullable")]
    pub foot: Vec<Run>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Pick {
    #[serde(deserialize_with = "nullable")]
    pub job_label: String,
    pub model: Option<PickModel>,
    pub none_label: Option<String>,
    #[serde(deserialize_with = "nullable")]
    pub why: Vec<Run>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PickModel {
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    pub effort: Option<String>,
    pub mark: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Job {
    #[serde(deserialize_with = "nullable")]
    pub id: String,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelRow {
    #[serde(deserialize_with = "nullable")]
    pub key: String,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    #[serde(deserialize_with = "nullable")]
    pub effort_text: String,
    /// The row's words when its provider names the surface ("Mistral Vibe, DeepSeek V4.1 Flash, high"); the server
    /// orders them, and absent means this row composes its own name as before.
    pub surface_label: Option<String>,
    #[serde(deserialize_with = "nullable")]
    pub runtime: String,
    pub mark: Option<String>,
    pub runs: Option<u32>,
    #[serde(deserialize_with = "nullable")]
    pub head: String,
    #[serde(deserialize_with = "nullable")]
    pub head_runs: Vec<Run>,
    #[serde(deserialize_with = "nullable")]
    pub sheet_head: String,
    pub source_state: Option<String>,
    pub as_of: Option<String>,
    pub age_seconds: Option<i64>,
    #[serde(deserialize_with = "nullable")]
    pub cells: BTreeMap<String, Option<ModelCell>>,
    #[serde(deserialize_with = "nullable")]
    pub report: Vec<JobReport>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelCell {
    /// recommended, fine, avoid or not-enough-data.
    #[serde(deserialize_with = "nullable")]
    pub verdict: String,
    #[serde(deserialize_with = "nullable")]
    pub word: String,
    #[serde(deserialize_with = "nullable")]
    pub sub: Vec<String>,
    pub source_state: Option<String>,
    pub as_of: Option<String>,
    pub age_seconds: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct JobReport {
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    #[serde(deserialize_with = "nullable")]
    pub verdict: String,
    #[serde(deserialize_with = "nullable")]
    pub word: String,
    #[serde(deserialize_with = "nullable")]
    pub basis: String,
    #[serde(deserialize_with = "nullable")]
    pub measures: Vec<JobMeasure>,
    #[serde(deserialize_with = "nullable")]
    pub compare: Vec<Run>,
    pub source_state: Option<String>,
    pub as_of: Option<String>,
    pub age_seconds: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct JobMeasure {
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    #[serde(deserialize_with = "nullable")]
    pub value: String,
    #[serde(deserialize_with = "nullable")]
    pub sub: String,
    #[serde(deserialize_with = "nullable")]
    pub note: String,
    pub range: Option<MeasureRange>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MeasureRange {
    pub low: f64,
    pub high: f64,
    pub value: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SbSource {
    #[serde(deserialize_with = "nullable")]
    pub id: String,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    #[serde(deserialize_with = "nullable")]
    pub state: String,
    pub as_of: Option<String>,
    pub age_seconds: Option<i64>,
    #[serde(deserialize_with = "nullable")]
    pub detail: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Catalog {
    pub min_runs: Option<u32>,
    #[serde(deserialize_with = "nullable")]
    pub measures: Vec<CatalogMeasure>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CatalogMeasure {
    #[serde(deserialize_with = "nullable")]
    pub id: String,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    /// "lower" or "higher".
    #[serde(deserialize_with = "nullable")]
    pub better: String,
    #[serde(deserialize_with = "nullable")]
    pub description: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Use {
    #[serde(deserialize_with = "nullable")]
    pub id: String,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    pub description: Option<String>,
    #[serde(deserialize_with = "nullable")]
    pub task_types: Vec<TaskType>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskType {
    #[serde(deserialize_with = "nullable")]
    pub id: String,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    pub description: Option<String>,
    #[serde(deserialize_with = "nullable")]
    pub unit: String,
    #[serde(deserialize_with = "nullable")]
    pub measures: Vec<String>,
    pub by_process: bool,
    #[serde(deserialize_with = "nullable")]
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Row {
    #[serde(deserialize_with = "nullable")]
    pub key: String,
    #[serde(deserialize_with = "nullable")]
    pub model: String,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    pub runtime: Option<String>,
    pub effort: Option<String>,
    pub process: Option<Process>,
    pub n: Counts,
    pub ranked: bool,
    pub rank: Option<u32>,
    /// "recommended", "fine", "avoid" or "not-enough-data".
    #[serde(deserialize_with = "nullable")]
    pub verdict: String,
    #[serde(deserialize_with = "nullable")]
    pub verdict_label: String,
    #[serde(deserialize_with = "nullable")]
    pub why: String,
    pub observed: Option<Column>,
    #[serde(deserialize_with = "nullable")]
    pub benchmarks: Vec<Column>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Process {
    #[serde(deserialize_with = "nullable")]
    pub id: String,
    pub version: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Counts {
    pub observed: u32,
    pub benchmark: u32,
}

/// One kind of evidence for a row: observed work, or one planned benchmark.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Column {
    /// "observed" or "benchmark".
    #[serde(deserialize_with = "nullable")]
    pub source: String,
    pub benchmark_label: Option<String>,
    /// Counts the server didn't send stay unknown, never 0.
    pub n: Option<u32>,
    pub imported: Option<u32>,
    pub reviews: Option<u32>,
    pub ranked: bool,
    pub preliminary: bool,
    #[serde(deserialize_with = "nullable")]
    pub measures: BTreeMap<String, MeasureValue>,
    #[serde(deserialize_with = "nullable")]
    pub flags: Vec<Flag>,
    #[serde(deserialize_with = "nullable")]
    pub runs: Vec<RunSummary>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MeasureValue {
    pub value: Option<f64>,
    #[serde(deserialize_with = "nullable")]
    pub unit: String,
    pub n: Option<u32>,
    pub low: Option<f64>,
    pub high: Option<f64>,
    /// "wilson90" (a share's 90% interval) or "range" (a median's low and high).
    pub interval: Option<String>,
    pub preliminary: bool,
    pub disputed: Option<u32>,
    pub estimate: Option<Estimate>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Estimate {
    pub credits: Option<Rate>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Rate {
    pub value: Option<f64>,
    #[serde(deserialize_with = "nullable")]
    pub unit: String,
    pub n: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Flag {
    #[serde(deserialize_with = "nullable")]
    pub kind: String,
    #[serde(deserialize_with = "nullable")]
    pub run: String,
    #[serde(deserialize_with = "nullable")]
    pub detail: String,
    #[serde(deserialize_with = "nullable")]
    pub evidence: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RunSummary {
    #[serde(deserialize_with = "nullable")]
    pub id: String,
    #[serde(deserialize_with = "nullable")]
    pub source: String,
    pub benchmark: Option<String>,
    pub task: RunTask,
    pub label: Option<String>,
    pub model: Option<String>,
    /// The harness the run used (claude-code, codex ...): the middle part of a row's key.
    pub runtime: Option<String>,
    pub effort: Option<String>,
    #[serde(deserialize_with = "nullable")]
    pub outcome: String,
    #[serde(deserialize_with = "nullable")]
    pub ended_at: String,
    pub wall_seconds: Option<f64>,
    pub imported: Option<serde_json::Value>,
    pub review: Option<RunReview>,
    pub flags: u32,
    #[serde(deserialize_with = "nullable")]
    pub evidence: Vec<Link>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RunTask {
    #[serde(deserialize_with = "nullable")]
    pub id: String,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    #[serde(deserialize_with = "nullable")]
    pub title: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RunReview {
    #[serde(deserialize_with = "nullable")]
    pub verdict: String,
    pub overturned: bool,
    pub disputed: bool,
}

pub async fn fetch_scoreboard(query: String) -> Result<ScoreboardView, FetchError> {
    let path = if query.is_empty() {
        "/api/scoreboard".to_string()
    } else {
        format!("/api/scoreboard?{query}")
    };
    let (status, text) = send("GET", &path, None).await?;
    if status == 401 {
        return Err(FetchError::SignedOut);
    }
    if status != 200 {
        return Err(crate::api::answer_error(status, &text));
    }
    let view: ScoreboardView = serde_json::from_str(&text).map_err(|_| FetchError::Malformed)?;
    if view.version != SCOREBOARD_VIEW_VERSION {
        return Err(FetchError::Version(view.version));
    }
    Ok(view)
}

// ---- Page --------------------------------------------------------------------------------------------------------

fn stored_view() -> Option<String> {
    window()
        .local_storage()
        .ok()
        .flatten()
        .and_then(|s| s.get_item(VIEW_KEY).ok().flatten())
}

fn store_view(id: &str) {
    store_item(VIEW_KEY, id);
}

const SORT_KEY: &str = "aac.scoreboard.sort.v1";
const GROUP_KEY: &str = "aac.scoreboard.group.v1";

fn stored_item(key: &str) -> Option<String> {
    window()
        .local_storage()
        .ok()
        .flatten()
        .and_then(|s| s.get_item(key).ok().flatten())
}

fn store_item(key: &str, value: &str) {
    if let Some(s) = window().local_storage().ok().flatten() {
        let _ = s.set_item(key, value);
    }
}

/// The browser's local date `days` before today, `YYYY-MM-DD`.
fn local_day(days_ago: i64) -> String {
    let at = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(
        js_sys::Date::now() - days_ago as f64 * 86_400_000.0,
    ));
    format!(
        "{:04}-{:02}-{:02}",
        at.get_full_year(),
        at.get_month() + 1,
        at.get_date()
    )
}

fn verdict_class(verdict: &str) -> &'static str {
    match verdict {
        "recommended" => "v-rec",
        "fine" => "v-fine",
        "avoid" => "v-avoid",
        _ => "v-nd",
    }
}

/// Per-row source health label shown beside a verdict when a row's backing source failed or went
/// stale, keyed off the row's own `sourceState`/`ageSeconds` rather than `board.error`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RowSourceChip {
    pub state: String,
    pub tone: &'static str,
    pub label: &'static str,
    pub age: Option<String>,
}

impl RowSourceChip {
    pub(crate) fn text(&self) -> String {
        match &self.age {
            Some(age) => format!("{} · {age}", self.label),
            None => self.label.to_string(),
        }
    }
}

pub(crate) fn row_source_chip_parts(
    state: Option<&str>,
    age_seconds: Option<i64>,
    elapsed_seconds: i64,
) -> Option<RowSourceChip> {
    let state = state.map(str::trim).filter(|s| !s.is_empty())?;
    let (label, tone) = match state {
        "unreadable" | "stale" => ("Cached", "warn"),
        "missing" | "error" => ("Unavailable", "crit"),
        _ => return None,
    };
    let age = fmt::live_age(age_seconds, elapsed_seconds).map(fmt::age);
    Some(RowSourceChip {
        state: state.to_string(),
        tone,
        label,
        age,
    })
}

#[cfg(test)]
pub(crate) fn row_source_chip(row: &ModelRow, elapsed_seconds: i64) -> Option<RowSourceChip> {
    row_source_chip_parts(
        row.source_state.as_deref(),
        row.age_seconds,
        elapsed_seconds,
    )
}

fn source_state_tag_opt(
    state: Option<String>,
    as_of: Option<String>,
    age_seconds: Option<i64>,
    board: Board,
) -> Option<AnyView> {
    let initial = row_source_chip_parts(state.as_deref(), age_seconds, 0)?;
    let title = as_of
        .as_deref()
        .map(fmt::clock)
        .filter(|t| !t.is_empty())
        .map(|t| format!("Source {} since {t}", initial.state))
        .unwrap_or_else(|| format!("Source {}", initial.state));
    let state_attr = initial.state;
    let tone = initial.tone;
    Some(
        view! {
            <span class="sb-src-state" data-source-state=state_attr data-tone=tone title=title>
                {move || {
                    row_source_chip_parts(state.as_deref(), age_seconds, board.view_age_seconds())
                        .map(|c| c.text())
                        .unwrap_or_default()
                }}
            </span>
        }
        .into_any(),
    )
}

fn source_state_tag(
    state: Option<String>,
    as_of: Option<String>,
    age_seconds: Option<i64>,
    board: Board,
) -> AnyView {
    source_state_tag_opt(state, as_of, age_seconds, board).unwrap_or_else(|| ().into_any())
}

#[derive(Clone, Copy)]
struct Board {
    view: RwSignal<Option<ScoreboardView>>,
    error: RwSignal<Option<FetchError>>,
    fetched_at_ms: RwSignal<f64>,
    now_ms: RwSignal<f64>,
    /// The server cache age of the view in hand (seconds): the view was composed that long
    /// before the read arrived, so its ages already count that much (L1).
    cache_age_seconds: RwSignal<i64>,
    loading: RwSignal<bool>,
    /// The server filters as a query string (Scoreboard v2); empty reads every run.
    query: RwSignal<String>,
    /// The header's Refresh presses waiting for the read under way (refreshing.rs).
    refreshed: RwSignal<Vec<crate::refreshing::Done>>,
}

impl Board {
    /// The header's Refresh: reads again (or joins the read under way) and tells `done` once it has answered.
    fn reload_then(self, done: crate::refreshing::Done) {
        // a page already gone reads nothing: nothing to wait for
        if self.refreshed.try_update(|all| all.push(done)).is_none() {
            done.finished();
            return;
        }
        self.reload();
    }

    fn reload(self) {
        // A page the frame has unmounted (at sign-out) reads nothing: its signals are gone.
        if self.loading.try_get_untracked().unwrap_or(true) {
            return;
        }
        self.loading.set(true);
        let asked = self.query.get_untracked();
        spawn_local(async move {
            let result = fetch_scoreboard(asked.clone()).await;
            if self.loading.try_get_untracked().is_none() {
                return;
            }
            crate::ui::reconcile_overlay_focus(|| {
                match result {
                    Ok(view) => {
                        let now = js_sys::Date::now();
                        self.cache_age_seconds
                            .set(view.cache_age_seconds.max(0.0).floor() as i64);
                        self.view.set(Some(view));
                        self.fetched_at_ms.set(now);
                        self.now_ms.set(now);
                        self.error.set(None);
                    }
                    Err(e) => self.error.set(Some(e)),
                }
                self.loading.set(false);
            });
            for done in self
                .refreshed
                .try_update(std::mem::take)
                .unwrap_or_default()
            {
                done.finished();
            }
            // The filters changed while this read ran: read again for the new ones.
            if self.query.try_get_untracked().is_some_and(|q| q != asked) {
                self.reload();
            }
        });
    }

    fn elapsed_seconds(self) -> i64 {
        ((self.now_ms.get() - self.fetched_at_ms.get()) / 1000.0).floor() as i64
    }

    /// The page's clock for every age the view itself carries: the response's own age plus the
    /// time since it arrived, so a cache hit starts where its compose started (L1).
    fn view_age_seconds(self) -> i64 {
        view_age(self.elapsed_seconds(), self.cache_age_seconds.get())
    }
}

/// The age to add to an age the view was composed with: the browser's time since the read plus
/// the server's cache age at that read. Never negative (a clock that moved backwards adds zero).
fn view_age(elapsed_seconds: i64, cache_age_seconds: i64) -> i64 {
    elapsed_seconds
        .max(0)
        .saturating_add(cache_age_seconds.max(0))
}

#[component]
pub fn ScoreboardPage(embedded: bool) -> impl IntoView {
    let board = Board {
        view: RwSignal::new(None),
        error: RwSignal::new(None),
        fetched_at_ms: RwSignal::new(js_sys::Date::now()),
        now_ms: RwSignal::new(js_sys::Date::now()),
        cache_age_seconds: RwSignal::new(0),
        loading: RwSignal::new(false),
        query: RwSignal::new(String::new()),
        refreshed: RwSignal::new(Vec::new()),
    };
    board.reload();
    // In the app frame a read the server refused (the session ended) brings the frame's sign-in, as Status does.
    // Inside the classic shell (`embedded`) the shell's own sign-in follows the session, as before.
    if !embedded {
        Effect::new(move |_| {
            if board
                .error
                .with(|e| matches!(e, Some(FetchError::SignedOut)))
            {
                crate::session::dashboard_signed_out("expired", None);
            }
        });
    }
    // The scoreboard moves slowly: re-read on its own poll while the page is visible, and keep ages running.
    let ticks = RwSignal::new(0u32);
    let reread = crate::live::on_status_event(
        || crate::page_on_screen(crate::Page::Scoreboard),
        board.error,
        move || board.reload(),
    );
    let _ = set_interval(
        move || {
            board.now_ms.set(js_sys::Date::now());
            let every = board
                .view
                .with_untracked(|v| {
                    v.as_ref()
                        .and_then(|v| v.refresh.as_ref())
                        .map(|r| r.poll_seconds)
                })
                .unwrap_or(60)
                .max(15);
            let t = ticks.get_untracked() + 15;
            if t >= every {
                ticks.set(0);
                reread();
            } else {
                ticks.set(t);
            }
        },
        Duration::from_secs(15),
    );
    // Shown again by the shell, or back online: read at once (a refusal the server explains still doesn't), until
    // the page is unmounted (owned.rs).
    for event in [crate::SHOWN_EVENT, "online"] {
        crate::owned::listen(
            &window(),
            event,
            crate::live::on_status_event(
                || crate::page_on_screen(crate::Page::Scoreboard),
                board.error,
                move || board.reload(),
            ),
        );
    }
    let by_model = Memo::new(move |_| {
        board
            .view
            .with(|v| v.as_ref().and_then(|v| v.by_model.clone()))
    });
    let chosen = RwSignal::new(stored_view());
    let current = Memo::new(move |_| {
        by_model.with(|b| {
            let b = b.as_ref()?;
            let pick = chosen.get().or_else(|| b.default_view.clone());
            b.views
                .iter()
                .find(|v| Some(&v.id) == pick.as_ref())
                .or(b.views.first())
                .cloned()
        })
    });
    let selected_id = Signal::derive(move || {
        current.with(|c| c.as_ref().map(|v| v.id.clone()).unwrap_or_default())
    });
    let select_view = Callback::new(move |id: String| {
        store_view(&id);
        chosen.set(Some(id));
    });
    let info = ChromeInfo {
        updated: Signal::derive(move || {
            if board.view.with(|v| v.is_none()) {
                String::new()
            } else {
                fmt::age(board.elapsed_seconds())
            }
        }),
        live: Signal::derive(move || board.error.with(|e| e.is_none())),
        summary: Signal::derive(move || {
            let text = by_model.with(|b| {
                b.as_ref()
                    .map(|b| b.band_summary.clone())
                    .unwrap_or_default()
            });
            vec![Run {
                text,
                ..Default::default()
            }]
        }),
        strip: None,
        refresh: Callback::new(move |done| board.reload_then(done)),
        lead: None,
    };
    let banner = move || {
        let error = board.error.get()?;
        let old = if board.view.with(|v| v.is_some()) {
            format!(
                " Showing the reading from {}.",
                fmt::age(board.elapsed_seconds())
            )
        } else {
            String::new()
        };
        Some(view! { <p class="banner" role="status">{error.sentence()}{old}</p> })
    };
    let sources_open = RwSignal::new(false);
    let how_open = RwSignal::new(false);
    let runs_open = RwSignal::new(false);
    // The sheet holds the model's key; what it shows comes from the current view, so it follows a refresh.
    let sheet = RwSignal::new(None::<String>);
    let open_sheet = Callback::new(move |m: ModelRow| sheet.set(Some(m.key)));
    let close_sheet = Callback::new(move |_: ()| sheet.set(None));
    if let Some(frame) = use_context::<crate::frame::FrameCtx>() {
        Effect::new(move |_| {
            if frame.route.get() != crate::Page::Scoreboard {
                sheet.set(None);
            }
        });
    }
    let sheet_key = Memo::new(move |_| sheet.get());
    let sheet_model = Memo::new(move |_| {
        let key = sheet.get()?;
        current.with(|v| {
            v.as_ref()
                .and_then(|v| v.models.iter().find(|m| m.key == key).cloned())
        })
    });
    // the model left the view: the sheet closes (outside any render)
    Effect::new(move |_| {
        if sheet_key.with(|k| k.is_some()) && sheet_model.with(|m| m.is_none()) {
            sheet.set(None);
        }
    });
    let selected = RwSignal::new(None::<String>);
    let on_row = Callback::new(move |key: String| selected.set(Some(key)));
    // Scoreboard v2: sort, grouping and filters. Sort and grouping are remembered on this device.
    let sort = RwSignal::new(SortKey::from_id(&stored_item(SORT_KEY).unwrap_or_default()));
    let grouped = RwSignal::new(stored_item(GROUP_KEY).as_deref() != Some("off"));
    let pick = RwSignal::new(RowFilter::default());
    let server = RwSignal::new(arr::ServerFilter::default());
    let filters_open = RwSignal::new(false);
    // A change of the server's filters reads the view again with them.
    Effect::new(move |before: Option<String>| {
        let query = server.with(|f| f.query(local_day));
        if before.as_ref().is_some_and(|b| *b != query) {
            board.query.set(query.clone());
            board.reload();
        }
        query
    });
    let rows = Memo::new(move |_| {
        current.with(|c| {
            c.as_ref()
                .map(|v| {
                    let refs: Vec<RowRef> = v
                        .models
                        .iter()
                        .map(|m| RowRef {
                            key: m.key.clone(),
                            label: m.label.clone(),
                        })
                        .collect();
                    (v.id.clone(), refs)
                })
                .unwrap_or_default()
        })
    });
    let groups = Memo::new(move |_| {
        board
            .view
            .with(|v| v.as_ref().and_then(|v| v.groups.clone()))
    });
    let facets = Memo::new(move |_| {
        rows.with(|(id, refs)| groups.with(|g| pick.with(|p| arr::facets(refs, g.as_ref(), id, p))))
    });
    let on_clear = Callback::new(move |_: ()| {
        pick.set(RowFilter::default());
        server.set(arr::ServerFilter::default());
    });
    crate::frame::mark_ready_when(crate::Page::Scoreboard, move || {
        board.view.with(|v| v.is_some()) || board.error.with(|e| e.is_some())
    });
    view! {
        <PageShell page=crate::Page::Scoreboard embedded=embedded info=info>
            <div class="page" data-stale=move || board.error.with(|e| e.is_some()).then_some("1")>
                <div class="page-head sb-head">
                    <div class="sb-title">
                        <h1 class="page-title">"Model Scoreboard"</h1>
                        {move || by_model.get().map(|b| {
                            let options: Vec<(String, AnyView)> = b.views.iter().map(|v| (v.id.clone(), view! {
                                <span class="lbl-long">{v.label.clone()}</span><span class="lbl-short">{v.short.clone()}</span>
                            }.into_any())).collect();
                            view! { <SwitchSeg options=options selected=selected_id on_select=select_view/> }
                        })}
                    </div>
                    <p class="page-sub">{move || by_model.with(|b| b.as_ref().map(|b| b.intro.clone())).unwrap_or_default()}</p>
                    <UnscoredNote board=board/>
                </div>
                {banner}
                <Show
                    when=move || board.view.with(|v| v.is_some())
                    fallback=move || board.error.with(|e| e.is_none()).then(|| view! { <PageSplash name="Model Scoreboard"/> })
                >
                    <div class="sb-stack">
                        <SbTools board=board sort=sort grouped=grouped pick=pick server=server open=filters_open facets=facets/>
                        {move || match current.get() {
                            None => view! { <section class="plate"><p class="sb-unavail">"The by-model scoreboard isn't available from this server yet. Every model's runs are still recorded."</p></section> }.into_any(),
                            Some(v) => {
                                let lines = rows.with(|(id, refs)| {
                                    groups.with(|g| arr::arrange(refs, g.as_ref(), id, sort.get(), grouped.get(), &pick.get()))
                                });
                                let keys = groups.with(|g| g.as_ref().and_then(|g| g.views.get(&v.id).cloned()).unwrap_or_default());
                                view! { <ModelsSections view=v lines=lines keys=keys sort=sort selected=selected how_open=how_open runs_open=runs_open on_row=on_row on_sheet=open_sheet on_clear=on_clear board=board/> }.into_any()
                            }
                        }}
                        <p class="sb-read">
                            {move || by_model.get().map(|b| {
                                let link = b.read_link.clone().map(|l| l.label);
                                view! {
                                    {runs_view(b.read_note)}" "
                                    {link.map(|l| view! { <a class="link" href="#sources" on:click=move |e| { e.prevent_default(); sources_open.update(|o| *o = !*o); }>{l}</a> })}
                                }
                            })}
                        </p>
                        <SourcesList board=board open=sources_open/>
                    </div>
                </Show>
                // mounted once per key: a refresh redraws its contents, not the sheet (drag and disclosure stay)
                {move || sheet_key.get().map(|_| view! { <ModelSheet model=sheet_model on_close=close_sheet board=board/> })}
            </div>
        </PageShell>
    }
}

/// The title-line switch. Its buttons carry a long and a short label; the page shows the one that fits.
#[component]
fn SwitchSeg(
    options: Vec<(String, AnyView)>,
    selected: Signal<String>,
    on_select: Callback<String>,
) -> impl IntoView {
    view! {
        <div class="seg" role="tablist" aria-label="Whose verdicts">
            {options.into_iter().map(|(id, text)| {
                let current = id.clone();
                let click = id.clone();
                view! {
                    <button role="tab" class:on=move || selected.get() == current
                        aria-selected={let id = id.clone(); move || (selected.get() == id).to_string()}
                        on:click=move |_| on_select.run(click.clone())>{text}</button>
                }
            }).collect_view()}
        </div>
    }
}

fn pick_card(pick: Pick) -> impl IntoView {
    let none = pick.model.is_none();
    view! {
        <div class="pick" class:none=none>
            <span class="cap">{pick.job_label.clone()}</span>
            {match pick.model.clone() {
                Some(m) => view! {
                    <div class="pick-model">
                        <Mark name=m.mark.clone() size=18/>
                        // One text: the effort is bound to the name's last word, so a narrow card never leaves
                        // "· max" alone on a line.
                        <span class="pm-name">{m.label.clone()}{m.effort.clone().map(|e| view! { <span class="eff">{format!("\u{a0}·\u{a0}{e}")}</span> })}</span>
                    </div>
                }.into_any(),
                None => view! { <div class="pick-model">{pick.none_label.clone().unwrap_or_else(|| "No pick yet".into())}</div> }.into_any(),
            }}
            <p class="pick-why">{runs_view(pick.why.clone())}</p>
        </div>
    }
}

/// A verdict cell's note: each piece stays whole, breaks fall only between them.
fn sub_chunks(sub: &[String]) -> impl IntoView + use<> {
    let parts = sub_parts(sub);
    let last = parts.len().saturating_sub(1);
    parts
        .into_iter()
        .enumerate()
        .map(|(i, (text, more))| {
            view! {
                <span class="nw">{text}{more.then_some(" ·")}</span>{(i < last).then_some(" ")}
            }
        })
        .collect_view()
}

/// A verdict note's unbreakable parts: each server part, split after its commas ("passed review 6 of 6," and "5 on
/// the first try"), so a narrow table column breaks a long part between its clauses, never inside "6 of 6"
/// (DEVICE-PROD M4). `true` marks the last clause of a part that another part follows (it takes the " ·").
pub(crate) fn sub_parts(sub: &[String]) -> Vec<(String, bool)> {
    let last = sub.len().saturating_sub(1);
    let mut out = Vec::new();
    for (i, part) in sub.iter().enumerate() {
        let clauses: Vec<&str> = part.split_inclusive(", ").collect();
        let n = clauses.len();
        for (j, clause) in clauses.into_iter().enumerate() {
            let text = if j + 1 < n { clause.trim_end() } else { clause };
            out.push((text.to_string(), j + 1 == n && i < last));
        }
    }
    out
}

/// The column each list card takes when the list lies two across: "1" or "2", restarting under every family and
/// model line, and again where a model's efforts end and a single-row model begins, so cards of one model pair only
/// with each other. Heading lines take no column (they span the row).
pub(crate) fn list_columns(lines: &[Line]) -> Vec<Option<&'static str>> {
    let mut next = 0usize;
    let mut last_sub = false;
    lines
        .iter()
        .map(|line| match line {
            Line::Family { .. } | Line::Model { .. } => {
                next = 0;
                last_sub = false;
                None
            }
            Line::Row { sub, .. } => {
                if last_sub && !*sub {
                    next = 0;
                }
                last_sub = *sub;
                let col = if next.is_multiple_of(2) { "1" } else { "2" };
                next += 1;
                Some(col)
            }
        })
        .collect()
}

pub(crate) fn effort_twins(rows: &[ModelRow]) -> std::collections::HashSet<String> {
    rows.iter()
        .filter(|row| {
            rows.iter().any(|other| {
                other.key != row.key
                    && arr::model_of(&other.key) == arr::model_of(&row.key)
                    && other.effort_text == row.effort_text
            })
        })
        .map(|row| row.key.clone())
        .collect()
}

/// A row's name: "Opus 5.5 · xhigh", or only the effort under its model's own line, with the
/// row's single source-health tag below the runtime line: desktop renders it once per row, the
/// phone list in the model row's heading (M4).
fn row_name_with_tag(
    m: &ModelRow,
    sub: bool,
    twin: bool,
    chevron: bool,
    row_tag: Option<AnyView>,
) -> AnyView {
    let eff = m.effort_text.clone();
    let runtime = m.runtime.clone();
    let runtime_class = if twin { "r twin" } else { "r" };
    // The owner's label rule (card TL-AR196-BOTHNAMES): a run whose provider names its surface reads
    // "<Provider>, <Model>, <effort>" on one line, provider first; the effort is already in those words, so no
    // second effort line and no repeated surface line. A sub row keeps only what its model's heading above lacks.
    if let Some(surface) = m
        .surface_label
        .clone()
        .filter(|surface| !surface.trim().is_empty())
    {
        if !sub {
            return view! {
                <div class="mname">
                    <Mark name=m.mark.clone()/>
                    <div>
                        <div class="t">{surface}</div>
                        {row_tag.map(|tag| view! { <div class="mname-src">{tag}</div> })}
                    </div>
                    {chevron.then(|| view! { <Icon name="chev-right" class="chev"/> })}
                </div>
            }
            .into_any();
        }
        return view! {
            <div class="mname sub">
                <div>
                    <div class="t"><span class="eff-w">{eff}</span></div>
                    {twin.then(|| view! { <div class="r twin">{runtime}</div> })}
                    {row_tag.map(|tag| view! { <div class="mname-src">{tag}</div> })}
                </div>
                {chevron.then(|| view! { <Icon name="chev-right" class="chev"/> })}
            </div>
        }
        .into_any();
    }
    if !sub {
        return view! {
            <div class="mname">
                <Mark name=m.mark.clone()/>
                <div>
                    <div class="t">{m.label.clone()}<span class="eff">{format!(" · {eff}")}</span></div>
                    <div class=runtime_class>{runtime}</div>
                    {row_tag.map(|tag| view! { <div class="mname-src">{tag}</div> })}
                </div>
                {chevron.then(|| view! { <Icon name="chev-right" class="chev"/> })}
            </div>
        }
        .into_any();
    }
    view! {
        <div class="mname sub">
            <div>
                <div class="t"><span class="eff-w">{eff}</span></div>
                <div class=runtime_class>{runtime}</div>
                {row_tag.map(|tag| view! { <div class="mname-src">{tag}</div> })}
            </div>
            {chevron.then(|| view! { <Icon name="chev-right" class="chev"/> })}
        </div>
    }
    .into_any()
}

/// Where a model row's health chips go, from the view alone: the row's heading carries the
/// model-wide health, and a job's verdict carries a chip only when that job's own evidence has
/// one. Model-wide health is never moved onto a healthy job (M4); the renderer still adds each
/// chip's live age.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ChipPlaces {
    /// The model's own aggregate source health, shown once in its heading.
    pub heading: bool,
    /// One per job in the row's cells: shown only from that cell's own evidence.
    pub jobs: Vec<bool>,
}

fn has_chip(state: Option<&str>, age_seconds: Option<i64>) -> bool {
    row_source_chip_parts(state, age_seconds, 0).is_some()
}

pub(crate) fn chip_places(model: &ModelRow, jobs: &[Job]) -> ChipPlaces {
    ChipPlaces {
        heading: has_chip(model.source_state.as_deref(), model.age_seconds),
        jobs: jobs
            .iter()
            .map(|job| {
                model
                    .cells
                    .get(&job.id)
                    .and_then(|cell| cell.as_ref())
                    .is_some_and(|cell| has_chip(cell.source_state.as_deref(), cell.age_seconds))
            })
            .collect(),
    }
}

/// The detail grid's jobs: each carries its own report's chip, and nothing the model's aggregate
/// health alone would place on it (M4).
pub(crate) fn report_chip_places(report: &[JobReport]) -> Vec<bool> {
    report
        .iter()
        .map(|job| has_chip(job.source_state.as_deref(), job.age_seconds))
        .collect()
}

/// "4h ago" from an ISO time, or "–".
fn ago(iso: Option<&str>) -> String {
    let Some(iso) = iso else { return "–".into() };
    let at = js_sys::Date::new(&wasm_bindgen::JsValue::from_str(iso)).get_time();
    if at.is_nan() {
        return "–".into();
    }
    fmt::age(((js_sys::Date::now() - at) / 1000.0).floor() as i64)
}

/// "1 run", "1,838 runs".
fn runs_count(n: i64) -> String {
    format!("{} {}", count(n), if n == 1 { "run" } else { "runs" })
}

/// A whole number with thousands separators ("1,838").
fn count(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

#[component]
fn ModelsSections(
    view: ModelsView,
    /// The rows filtered, grouped and sorted (scoreboard_arrange).
    lines: Vec<Line>,
    keys: BTreeMap<String, RowKeys>,
    /// The active sort; a Cost sort labels each row with the cost and its basis.
    sort: RwSignal<SortKey>,
    selected: RwSignal<Option<String>>,
    how_open: RwSignal<bool>,
    runs_open: RwSignal<bool>,
    on_row: Callback<String>,
    on_sheet: Callback<ModelRow>,
    on_clear: Callback<()>,
    board: Board,
) -> impl IntoView {
    let measures = move || {
        board.view.with(|v| {
            v.as_ref()
                .map(|v| v.catalog.measures.clone())
                .unwrap_or_default()
        })
    };
    let recent = move || {
        board
            .view
            .with(|v| v.as_ref().map(|v| v.recent.clone()).unwrap_or_default())
    };
    let jobs = view.jobs.clone();
    let first_key = lines.iter().find_map(|line| match line {
        Line::Row { index, .. } => view.models.get(*index).map(|m| m.key.clone()),
        _ => None,
    });
    let shown: Vec<String> = lines
        .iter()
        .filter_map(|line| match line {
            Line::Row { index, .. } => view.models.get(*index).map(|m| m.key.clone()),
            _ => None,
        })
        .collect();
    let empty = shown.is_empty();
    let models = StoredValue::new(view.models.clone());
    let shown = StoredValue::new(shown);
    let selected_key = Signal::derive({
        let first = first_key.clone();
        move || {
            selected
                .get()
                .filter(|k| shown.with_value(|list| list.contains(k)))
                .or_else(|| first.clone())
        }
    });
    let meta = view.meta.clone();
    let foot = view.foot.clone();
    let detail = move || {
        let key = selected_key.get()?;
        models.with_value(|list| list.iter().find(|m| m.key == key).cloned())
    };
    let cols = jobs.len() + 4;
    let twins = effort_twins(&view.models);
    let table_rows = lines
        .iter()
        .map(|line| match line {
            Line::Family { label, short, runs, .. } => view! {
                <tr class="sb-fam"><td colspan=cols><span class="sb-fam-in">
                    <span class="lbl-long">{label.clone()}</span><span class="lbl-short">{short.clone()}</span>
                    <span class="fam-n">{runs_count(*runs)}</span>
                </span></td></tr>
            }
            .into_any(),
            Line::Model { label, first, .. } => {
                let mark = view.models.get(*first).and_then(|m| m.mark.clone());
                view! { <tr class="sb-mod"><td colspan=cols><div class="mname"><Mark name=mark/><div class="t">{label.clone()}</div></div></td></tr> }.into_any()
            }
            Line::Row { index, sub } => {
                let Some(m) = view.models.get(*index).cloned() else { return ().into_any() };
                let key = m.key.clone();
                let k2 = m.key.clone();
                let k = keys.get(&m.key).cloned();
                let row_state = m.source_state.clone();
                let row_tag = source_state_tag_opt(
                    m.source_state.clone(),
                    m.as_of.clone(),
                    m.age_seconds,
                    board,
                );
                let cells = jobs
                    .iter()
                    .map(|j| match m.cells.get(&j.id).cloned().flatten() {
                        Some(c) => view! {
                            <td>
                                <span class=format!("verdict {}", verdict_class(&c.verdict))>{c.word.clone()}</span>
                                <span class="vsub">{sub_chunks(&c.sub)}</span>
                            </td>
                        }
                        .into_any(),
                        None => view! { <td><span class="verdict v-none">"–"</span></td> }.into_any(),
                    })
                    .collect_view();
                // sb2-R1-L1: a Cost sort groups rows by cost basis, so the row names the value,
                // its unit and its job; any other sort draws nothing extra.
                let cost_base = matches!(sort.get(), SortKey::Cost)
                    .then(|| arr::cost_text(k.as_ref()))
                    .flatten();
                let pass = arr::pass_text(k.as_ref());
                let last = ago(k.as_ref().and_then(|k| k.last_run_at.as_deref()));
                view! {
                    <tr data-row="1" data-source-state=row_state class:sub=*sub class:sel=move || selected_key.get().as_ref() == Some(&k2) on:click=move |_| on_row.run(key.clone())>
                        <td>{row_name_with_tag(&m, *sub, twins.contains(&m.key), false, row_tag)}{cost_base.map(|text| view! { <span class="cost-basis">{text}</span> })}</td>
                        {cells}
                        <td class="num-col">{pass}</td>
                        <td class="num-col last-col">{last}</td>
                        <td class="runs-col">{m.runs.map(|r| count(r as i64)).unwrap_or_else(|| "–".into())}</td>
                    </tr>
                }
                .into_any()
            }
        })
        .collect_view();
    // Two cards across (the Duo open upright, an iPhone on its side): the family and model lines span the row and
    // each card names the column it takes, so a model's heading always sits above its own efforts (DEVICE-PROD M3).
    let list_cols = list_columns(&lines);
    let list_rows = lines
        .iter()
        .zip(list_cols)
        .map(|(line, col)| match line {
            Line::Family { label, short, runs, .. } => view! {
                <div class="sbm-fam"><span class="lbl-long">{label.clone()}</span><span class="lbl-short">{short.clone()}</span><span class="fam-n">{count(*runs)}</span></div>
            }
            .into_any(),
            Line::Model { label, first, .. } => {
                let mark = view.models.get(*first).and_then(|m| m.mark.clone());
                view! { <div class="sbm-mod"><Mark name=mark size=16/>{label.clone()}</div> }.into_any()
            }
            Line::Row { index, sub } => {
                let Some(m) = view.models.get(*index).cloned() else { return ().into_any() };
                let open = m.clone();
                let k = keys.get(&m.key).cloned();
                let row_state = m.source_state.clone();
                // Model-wide health stays on the heading; a job's chip comes only from its own
                // evidence, never moved onto the first healthy job (M4).
                let places = chip_places(&m, &jobs);
                let heading_tag = places
                    .heading
                    .then(|| {
                        source_state_tag(m.source_state.clone(), m.as_of.clone(), m.age_seconds, board)
                    });
                let shown_jobs: Vec<(Job, ModelCell, bool)> = jobs
                    .iter()
                    .enumerate()
                    .filter_map(|(at, j)| {
                        let c = m.cells.get(&j.id).cloned().flatten()?;
                        Some((j.clone(), c, places.jobs.get(at).copied().unwrap_or(false)))
                    })
                    .collect();
                let job_rows = shown_jobs
                    .into_iter()
                    .map(|(j, c, tagged)| {
                        let tag = if tagged {
                            source_state_tag(c.source_state, c.as_of, c.age_seconds, board)
                        } else {
                            ().into_any()
                        };
                        view! {
                            <div class="sbm-job">
                                <span class="k">{j.label}</span>
                                <span class="sbm-v">
                                    <span class=verdict_class(&c.verdict)>{c.word}</span>
                                    {tag}
                                </span>
                            </div>
                        }
                    })
                    .collect_view();
                let stats = [
                    m.runs.map(|r| runs_count(r as i64)),
                    k.as_ref().and_then(|k| k.pass_rate()).map(|_| format!("{} pass", arr::pass_text(k.as_ref()))),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ");
                view! {
                    <button class="sbm" data-source-state=row_state data-col=col class:sub=*sub class:sel={let k = m.key.clone(); move || selected_key.get().as_ref() == Some(&k)} on:click=move |_| { on_row.run(open.key.clone()); on_sheet.run(open.clone()); }>
                        <div class="sbm-head">{row_name_with_tag(&m, *sub, twins.contains(&m.key), false, heading_tag)}<span class="sbm-n">{stats}</span><Icon name="chev-right" class="chev"/></div>
                        {matches!(sort.get(), SortKey::Cost).then(|| arr::cost_text(k.as_ref())).flatten().map(|text| view! { <div class="cost-basis">{text}</div> })}
                        <div class="sbm-jobs">{job_rows}</div>
                    </button>
                }
                .into_any()
            }
        })
        .collect_view();
    view! {
        <section class="plate">
            <div class="plate-head"><h2>"Best pick for each job"</h2><span class="plate-meta">"From real work unless it says benchmark"</span></div>
            <div class="picks">{view.picks.clone().into_iter().map(pick_card).collect_view()}</div>
        </section>
        <section class="plate">
            <div class="plate-head">
                <h2>"By model and effort"</h2>
                <span class="plate-meta">{runs_view(meta)}</span>
                <div class="plate-tools only-d"><Disclosure open=how_open label="How verdicts work".to_string()/></div>
            </div>
            <div class="sb-how-toggle not-d"><Disclosure open=how_open label="How verdicts work".to_string()/></div>
            <Show when=move || how_open.get()>
                <ul class="sb-how">
                    {move || measures().into_iter().map(|m| {
                        let better = if m.better == "lower" { "lower is better" } else { "higher is better" };
                        view! { <li><b>{m.label.clone()}</b>{format!(": {} ({better}).", m.description.trim_end_matches('.'))}</li> }
                    }).collect_view()}
                </ul>
            </Show>
            {empty.then(|| view! {
                <p class="sb-empty">"No model matches these filters. "<button class="link" on:click=move |_| on_clear.run(())>"Clear filters"</button></p>
            })}
            <div class="sb-matrix" class:hidden=empty>
                <table style=format!("--sb-jobs:{}", jobs.len())>
                    <thead>
                        <tr>
                            <th><span class="cap">"Model · effort"</span></th>
                            {jobs.iter().map(|j| view! { <th><span class="cap">{j.label.clone()}</span></th> }).collect_view()}
                            <th class="num-col"><span class="cap">"Pass"</span></th>
                            <th class="num-col last-col"><span class="cap">"Last run"</span></th>
                            <th style="text-align:right"><span class="cap">"Runs"</span></th>
                        </tr>
                    </thead>
                    <tbody>{table_rows}</tbody>
                </table>
            </div>
            <div class="sb-models">{list_rows}</div>
            <div class="plate-foot note"><Icon name="info"/><span>{runs_view(foot)}</span></div>
        </section>
        <section class="plate only-wide">
            {move || detail().map(|m| view! {
                <div class="plate-head">
                    <Mark name=m.mark.clone() size=22/>
                    <h2>{m.surface_label.clone().unwrap_or_else(|| format!("{} · {}", m.label, m.effort_text))}</h2>
                    {source_state_tag(m.source_state.clone(), m.as_of.clone(), m.age_seconds, board)}
                    <span class="plate-meta">{m.head.clone()}{runs_view(m.head_runs.clone())}</span>
                    <div class="plate-tools"><button class="link" style="font-size:12.5px" on:click=move |_| runs_open.update(|o| *o = !*o)>"Latest runs of this model and effort"</button></div>
                </div>
                <Show when=move || runs_open.get()>
                    {let key = m.key.clone(); move || runs_list(&recent(), &key)}
                </Show>
                <DetailGrid report=m.report.clone() board=board/>
            })}
        </section>
    }
}

/// The sort, the date range, the filters and grouping (Scoreboard v2). Family, model, effort and
/// sort act on the loaded view; dates, real or benchmark and task type read it again.
#[component]
fn SbTools(
    board: Board,
    sort: RwSignal<SortKey>,
    grouped: RwSignal<bool>,
    pick: RwSignal<RowFilter>,
    server: RwSignal<arr::ServerFilter>,
    open: RwSignal<bool>,
    facets: Memo<arr::Facets>,
) -> impl IntoView {
    let filters = move || {
        board
            .view
            .with(|v| v.as_ref().and_then(|v| v.filters.clone()))
    };
    let available = move || filters().is_some_and(|f| f.available);
    let task_types = move || filters().map(|f| f.task_types).unwrap_or_default();
    let kept = move || {
        board
            .view
            .with(|v| v.as_ref().and_then(|v| v.history.clone()))
            .and_then(|h| {
                h.runs.map(|n| {
                    if h.importing {
                        format!("{} runs kept · importing", count(n as i64))
                    } else {
                        format!("{} runs kept", count(n as i64))
                    }
                })
            })
    };
    let active = move || pick.with(RowFilter::active) + server.with(arr::ServerFilter::active);
    let set_pick = move |f: fn(&mut RowFilter, Option<String>), value: String| {
        pick.update(|p| f(p, (value != "*").then_some(value)));
    };
    view! {
        <div class="sb-tools">
            <label class="sbt"><span class="cap">"Sort"</span>
                <select class="sb-sel" aria-label="Sort models by" prop:value=move || sort.get().id()
                    on:change=move |e| { let v = event_target_value(&e); store_item(SORT_KEY, &v); sort.set(SortKey::from_id(&v)); }>
                    {arr::SORTS.iter().map(|(_, id, label)| view! { <option value=*id>{*label}</option> }).collect_view()}
                </select>
            </label>
            <label class="sbt"><span class="cap">"Dates"</span>
                <select class="sb-sel" aria-label="Runs ended" disabled=move || !available() prop:value=move || server.with(|f| f.dates.clone())
                    on:change=move |e| { let v = event_target_value(&e); server.update(|f| f.dates = v); }>
                    {arr::DATES.iter().map(|(id, label)| view! { <option value=*id>{*label}</option> }).collect_view()}
                </select>
            </label>
            <button class="sbt-more" aria-expanded=move || open.get().to_string() on:click=move |_| open.update(|o| *o = !*o)>
                <Icon name="filter"/>"Filters"{move || (active() > 0).then(|| view! { <span class="sbt-n">{active()}</span> })}
            </button>
            <label class="sbt-check"><input type="checkbox" prop:checked=move || grouped.get()
                on:change=move |e| { let on = event_target_checked(&e); store_item(GROUP_KEY, if on { "on" } else { "off" }); grouped.set(on); }/>"Group"</label>
            <span class="sbt-kept">{kept}</span>
        </div>
        <Show when=move || server.with(|f| f.dates == "custom")>
            <div class="sb-range">
                <label class="sbt"><span class="cap">"From"</span><input class="sb-sel" type="date" prop:value=move || server.with(|f| f.from.clone())
                    on:change=move |e| { let v = event_target_value(&e); server.update(|f| f.from = v); }/></label>
                <label class="sbt"><span class="cap">"To"</span><input class="sb-sel" type="date" prop:value=move || server.with(|f| f.to.clone())
                    on:change=move |e| { let v = event_target_value(&e); server.update(|f| f.to = v); }/></label>
            </div>
        </Show>
        <Show when=move || open.get()>
            <div class="sb-filters">
                <label class="sbt"><span class="cap">"Family"</span>
                    <select class="sb-sel" prop:value=move || pick.with(|p| p.family.clone().unwrap_or_else(|| "*".into()))
                        on:change=move |e| { let v = event_target_value(&e); pick.update(|p| { p.model = None; p.effort = None; }); set_pick(|p, v| p.family = v, v); }>
                        <option value="*">"All"</option>
                        {move || facets.with(|f| f.families.clone()).into_iter().map(|(id, label)| view! { <option value=id>{label}</option> }).collect_view()}
                    </select>
                </label>
                <label class="sbt"><span class="cap">"Model"</span>
                    <select class="sb-sel" prop:value=move || pick.with(|p| p.model.clone().unwrap_or_else(|| "*".into()))
                        on:change=move |e| { let v = event_target_value(&e); pick.update(|p| p.effort = None); set_pick(|p, v| p.model = v, v); }>
                        <option value="*">"All"</option>
                        {move || facets.with(|f| f.models.clone()).into_iter().map(|(id, label)| view! { <option value=id>{label}</option> }).collect_view()}
                    </select>
                </label>
                <label class="sbt"><span class="cap">"Effort"</span>
                    <select class="sb-sel" prop:value=move || pick.with(|p| p.effort.clone().unwrap_or_else(|| "*".into()))
                        on:change=move |e| set_pick(|p, v| p.effort = v, event_target_value(&e))>
                        <option value="*">"All"</option>
                        {move || facets.with(|f| f.efforts.clone()).into_iter().map(|(id, label)| view! { <option value=id>{label}</option> }).collect_view()}
                    </select>
                </label>
                <label class="sbt"><span class="cap">"Task"</span>
                    <select class="sb-sel" disabled=move || !available() prop:value=move || server.with(|f| if f.task.is_empty() { "*".to_string() } else { f.task.clone() })
                        on:change=move |e| { let v = event_target_value(&e); server.update(|f| f.task = if v == "*" { String::new() } else { v }); }>
                        <option value="*">"All"</option>
                        {move || task_types().into_iter().map(|t| view! { <option value=t.id.clone()>{t.label.clone()}</option> }).collect_view()}
                    </select>
                </label>
                <label class="sbt"><span class="cap">"Runs"</span>
                    <select class="sb-sel" disabled=move || !available() prop:value=move || server.with(|f| f.source.clone())
                        on:change=move |e| { let v = event_target_value(&e); server.update(|f| f.source = v); }>
                        {arr::SOURCES.iter().map(|(id, label)| view! { <option value=*id>{*label}</option> }).collect_view()}
                    </select>
                </label>
                <button class="link sbt-clear" on:click=move |_| { pick.set(RowFilter::default()); server.set(arr::ServerFilter::default()); }>"Clear"</button>
                {move || (!available() && filters().is_some()).then(|| view! { <p class="sbt-note">"Dates, task and runs filters need the history store."</p> })}
            </div>
        </Show>
    }
}

#[component]
fn DetailGrid(report: Vec<JobReport>, board: Board) -> impl IntoView {
    // Each job's chip is its own evidence; the model's aggregate health stays in the heading
    // (M4).
    let places = report_chip_places(&report);
    view! {
        <div class="detail-grid">
            {report.into_iter().enumerate().map(|(at, j)| {
                let tag = if places.get(at).copied().unwrap_or(false) {
                    source_state_tag(j.source_state, j.as_of, j.age_seconds, board)
                } else {
                    ().into_any()
                };
                view! {
                    <div class="job">
                        <h3>{j.label.clone()}" "<span class=verdict_class(&j.verdict)>{j.word.clone()}</span>{tag}</h3>
                        <p class="basis">{j.basis.clone()}</p>
                        {j.measures.iter().map(|m| {
                            let note = m.note.clone();
                            view! {
                                <div class="measure">
                                    <div class="mt"><span class="ml">{m.label.clone()}</span><span class="mv">{m.value.clone()}" "<small>{m.sub.clone()}</small></span></div>
                                    {m.range.map(|r| view! { <RangeBar low=r.low high=r.high value=r.value/> })}
                                    {(!note.is_empty()).then(|| view! { <p class="mn">{note}</p> })}
                                </div>
                            }
                        }).collect_view()}
                        {(!j.compare.is_empty()).then(|| view! { <p class="cmp">{runs_view(j.compare.clone())}</p> })}
                    </div>
                }
            }).collect_view()}
        </div>
    }
}

/// The newest runs of one model and effort (the row's key is "model|runtime|effort"), with their evidence.
/// The runs of one row: the row's key is the server's `model|runtime|effort`, a missing part read as "" (as the
/// server builds it), so a row with no effort never lists another effort's runs.
fn runs_of(recent: &[RunSummary], key: &str) -> Vec<RunSummary> {
    let mut parts = key.splitn(3, '|');
    let (model, runtime, effort) = (
        parts.next().unwrap_or(""),
        parts.next().unwrap_or(""),
        parts.next().unwrap_or(""),
    );
    recent
        .iter()
        .filter(|r| {
            r.model.as_deref().unwrap_or("") == model
                && r.runtime.as_deref().unwrap_or("") == runtime
                && r.effort.as_deref().unwrap_or("") == effort
        })
        .take(20)
        .cloned()
        .collect()
}

fn runs_list(recent: &[RunSummary], key: &str) -> AnyView {
    let runs = runs_of(recent, key);
    if runs.is_empty() {
        // recent is the newest runs of every model, not this row's history
        return view! { <p class="sb-how q3">{format!("None of the {} newest runs is this model and effort.", recent.len())}</p> }
            .into_any();
    }
    view! {
        <ul class="sb-how">
            {runs.into_iter().map(|r| {
                let meta = [Some(if r.source == "benchmark" { "benchmark".to_string() } else { "real work".to_string() }), Some(fmt::clock(&r.ended_at)).filter(|s| !s.is_empty()), Some(r.outcome.clone()).filter(|s| !s.is_empty())].into_iter().flatten().collect::<Vec<_>>().join(" · ");
                view! { <li><b>{r.task.title.clone()}</b>{format!(" · {meta}")}{r.evidence.first().map(|e| view! { <code class="sb-ev">{e.path.clone()}</code> })}</li> }
            }).collect_view()}
        </ul>
    }
    .into_any()
}

#[component]
fn ModelSheet(
    model: Memo<Option<ModelRow>>,
    on_close: Callback<()>,
    board: Board,
) -> impl IntoView {
    let offset = RwSignal::new(0.0f64);
    let runs_open = RwSignal::new(false);
    let recent = move || {
        board
            .view
            .with(|v| v.as_ref().map(|v| v.recent.clone()).unwrap_or_default())
    };
    view! {
        <OverlayPortal on_close=on_close>
        <div class="sheet-host" role="dialog" aria-modal="true">
            <button class="sheet-scrim" aria-label="Close" on:click=move |_| on_close.run(())></button>
            <div class="sheet" style=move || sheet_drag_style(offset.get())>
                // The grabber and the close button stay at the top while the sheet scrolls (pkg P recheck N2).
                <div class="sheet-top">
                    <SheetGrab offset=offset on_close=on_close/>
                    <button class="icon-btn bare sheet-close" aria-label="Close" on:click=move |_| on_close.run(())><Icon name="close"/></button>
                </div>
                {move || model.get().map(|m| view! {
                    <div class="sheet-title">
                        <Mark name=m.mark.clone() size=24/>
                        <div><div class="t">{m.surface_label.clone().unwrap_or_else(|| format!("{} · {}", m.label, m.effort_text))}</div><div class="s">{m.sheet_head.clone()}</div></div>
                        {source_state_tag(m.source_state.clone(), m.as_of.clone(), m.age_seconds, board)}
                    </div>
                    <DetailGrid report=m.report board=board/>
                })}
                // the desktop detail's runs, here too: the phone shows no detail plate
                <div class="sb-sheet-runs"><Disclosure open=runs_open label="Latest runs of this model and effort".to_string()/></div>
                <Show when=move || runs_open.get()>
                    {move || model.with(|m| m.as_ref().map(|m| m.key.clone())).map(|key| runs_list(&recent(), &key))}
                </Show>
            </div>
        </div>
        </OverlayPortal>
    }
}

// ---- Runs not scored ----------------------------------------------------------------------------------------------

/// One reason a run was read but not scored: its runs, the note's words and the popover's.
#[derive(Clone, Debug, PartialEq)]
pub struct UnscoredReason {
    pub runs: u32,
    /// The note's words after the count ("unknown model").
    pub short: &'static str,
    /// The popover's term and its meaning.
    pub label: &'static str,
    pub why: &'static str,
}

/// The summary worth a note: none when the server sent none or nothing went unscored.
pub fn shown_unscored(view: &ScoreboardView) -> Option<Unscored> {
    view.unscored
        .as_ref()
        .map(Unscored::read)
        .filter(|u| u.total > 0)
}

/// The reasons that have runs, in one fixed order (unreadable, not read (scan limit), unknown model, unknown task
/// type, no task type, no model), so the note keeps its shape from one refresh to the next.
pub fn unscored_reasons(u: &Unscored) -> Vec<UnscoredReason> {
    [
        UnscoredReason {
            runs: u.unreadable,
            short: "unreadable",
            label: "Unreadable",
            why: "the reader refused the run file (each is named under Sources)",
        },
        UnscoredReason {
            runs: u.scan_limit,
            short: "not read (scan limit)",
            label: "Not read (scan limit)",
            why: "the reader did not read the file (the newest days are kept)",
        },
        UnscoredReason {
            runs: u.unknown_model,
            short: "unknown model",
            label: "Unknown model",
            why: "its model is not in the catalog or its alias table",
        },
        UnscoredReason {
            runs: u.unknown_task_type,
            short: "unknown task type",
            label: "Unknown task type",
            why: "its task type is not in the catalog",
        },
        UnscoredReason {
            runs: u.no_task_type,
            short: "no task type",
            label: "No task type",
            why: "the report names no task type, so no job can score it",
        },
        UnscoredReason {
            runs: u.no_model,
            short: "no model",
            label: "No model",
            why: "the report names no model",
        },
    ]
    .into_iter()
    .filter(|r| r.runs > 0)
    .collect()
}

fn runs_word(n: u32) -> &'static str {
    if n == 1 { "run" } else { "runs" }
}

/// The unit the unscored total counts: run files when every reason is a file (the scan limit or
/// unreadable), runs when none is, and both when the count mixes them — the total counts runs and
/// run files (docs/scoreboard.md), so the head never calls a file a run.
fn unscored_unit(u: &Unscored) -> &'static str {
    let files = u.scan_limit + u.unreadable;
    if files == 0 {
        runs_word(u.total)
    } else if files == u.total {
        if u.total == 1 {
            "run file"
        } else {
            "run files"
        }
    } else {
        "runs and run files"
    }
}

/// "41 runs not scored", "2 run files not scored", or "5 runs and run files not scored".
pub fn unscored_head(u: &Unscored) -> String {
    format!("{} {} not scored", u.total, unscored_unit(u))
}

fn plain(text: String) -> Run {
    Run {
        text,
        ..Default::default()
    }
}

fn bold(text: String) -> Run {
    Run {
        text,
        strong: true,
        ..Default::default()
    }
}

/// The note as runs for `runs_view`: each count in bold, then its words, joined by no-break spaces so a count and its
/// words stay on one line; a narrow screen breaks only after a comma or the colon, never leaving a word alone.
/// "41 runs not scored: 12 unknown model, 29 no task type".
pub fn unscored_note(u: &Unscored) -> Vec<Run> {
    let reasons = unscored_reasons(u);
    let last = reasons.len();
    let nb = |words: &str| words.replace(' ', "\u{a0}");
    let mut runs = vec![
        bold(u.total.to_string()),
        plain(format!(
            "\u{a0}{}{}",
            nb(&format!("{} not scored", unscored_unit(u))),
            if last > 0 { ": " } else { "" }
        )),
    ];
    for (i, r) in reasons.into_iter().enumerate() {
        runs.push(bold(r.runs.to_string()));
        runs.push(plain(format!(
            "\u{a0}{}{}",
            nb(r.short),
            if i + 1 < last { ", " } else { "" }
        )));
    }
    runs
}

/// The open list, line by line (a class and its runs): the total, what the reasons mean with their runs, and the
/// unknown model ids with theirs, then the runs under ids past the listed ones.
pub fn unscored_lines(u: &Unscored) -> Vec<(&'static str, Vec<Run>)> {
    let mut lines = vec![
        ("sbu-head", vec![bold(unscored_head(u))]),
        (
            "q3 sbu-lead",
            vec![plain(
                "In the agent reports, left out of every verdict:".into(),
            )],
        ),
    ];
    for r in unscored_reasons(u) {
        lines.push((
            "sbu-why",
            vec![
                bold(r.label.into()),
                plain(format!(": {} {} · {}", r.runs, runs_word(r.runs), r.why)),
            ],
        ));
    }
    if !u.unknown_models.is_empty() {
        lines.push(("cap sbu-cap", vec![plain("Unknown model ids".into())]));
    }
    for m in &u.unknown_models {
        lines.push((
            "sbu-id",
            vec![
                plain(m.id.clone()),
                plain(format!("{} {}", m.runs, runs_word(m.runs))),
            ],
        ));
    }
    let more = unlisted_unknown_runs(u);
    if more > 0 {
        lines.push((
            "q3 sbu-more",
            vec![plain(format!(
                "{more} more {} under other ids.",
                runs_word(more)
            ))],
        ));
    }
    lines
}

/// Runs with an unknown model whose ids are past the listed top ones.
pub fn unlisted_unknown_runs(u: &Unscored) -> u32 {
    let listed: u32 = u.unknown_models.iter().map(|m| m.runs).sum();
    u.unknown_model.saturating_sub(listed)
}

/// The quiet line under the head that names the runs left out of every verdict, hidden at none. The line is a native
/// disclosure: a tap, a click or the keyboard opens the reasons and the unknown model ids with their runs under it, and
/// with a mouse a hover shows them floating until the pointer leaves (CSS). The list is the disclosure's next sibling,
/// so the hover rule can show it while the native disclosure is closed. Keep the chosen state if a refresh briefly
/// removes all unscored runs.
#[component]
fn UnscoredNote(board: Board) -> impl IntoView {
    let unscored = Memo::new(move |_| board.view.with(|v| v.as_ref().and_then(shown_unscored)));
    let open = RwSignal::new(false);
    view! {
        <Show when=move || unscored.with(Option::is_some)>
        <div class="sb-unscored">
            <details open=move || open.get() on:toggle=move |event| {
                open.set(event_target::<web_sys::HtmlElement>(&event).has_attribute("open"));
            }>
                <summary>{move || unscored.with(|u| u.as_ref().map(|u| {
                    // Keep the last count with its chevron when the line wraps.
                    let mut note = unscored_note(u);
                    let last = note.split_off(note.len().saturating_sub(2));
                    view! { {runs_view(note)}<span class="nw">{runs_view(last)}<Icon name="chev-down" class="chev"/></span> }
                }))}</summary>
            </details>
            <div class="sbu-list">
                {move || unscored.with(|u| u.as_ref().map(|u| {
                    unscored_lines(u).into_iter().map(|(class, runs)| view! { <p class=class>{runs_view(runs)}</p> }).collect_view()
                }))}
            </div>
        </div>
        </Show>
    }
}

#[component]
fn SourcesList(board: Board, open: RwSignal<bool>) -> impl IntoView {
    view! {
        <ul class="sb-sources" id="sources" hidden=move || !open.get()>
            {move || board.view.with(|v| v.as_ref().map(|v| v.sources.clone()).unwrap_or_default()).into_iter().map(|s| {
                let age = fmt::live_age(s.age_seconds, board.view_age_seconds()).map(fmt::age);
                view! { <li><b>{s.label.clone()}</b>{age.map(|a| format!(" · {a}"))}{format!(": {}", s.detail)}</li> }
            }).collect_view()}
        </ul>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn by_model_row(key: &str, effort: &str, runtime: &str) -> ModelRow {
        ModelRow {
            key: key.into(),
            label: "Opus 5.5".into(),
            effort_text: effort.into(),
            runtime: runtime.into(),
            ..ModelRow::default()
        }
    }

    #[test]
    fn two_runtimes_of_one_model_at_one_effort_are_named_apart() {
        let rows = [
            by_model_row("claude-opus-5-5|claude-code|high", "high", "Claude Code"),
            by_model_row("claude-opus-5-5|omp|high", "high", "OMP"),
            by_model_row("claude-opus-5-5|claude-code|xhigh", "xhigh", "Claude Code"),
            by_model_row("claude-fable-5-2|claude-code|high", "high", "Claude Code"),
        ];
        let twins = effort_twins(&rows);
        assert!(twins.contains("claude-opus-5-5|claude-code|high"));
        assert!(twins.contains("claude-opus-5-5|omp|high"));
        assert_eq!(twins.len(), 2, "{twins:?}");
    }

    #[test]
    fn verdict_notes_break_between_clauses() {
        let parts = sub_parts(&[
            "7 runs".into(),
            "passed review 6 of 6, 5 on the first try".into(),
        ]);
        assert_eq!(
            parts,
            [
                ("7 runs".to_string(), true),
                ("passed review 6 of 6,".to_string(), false),
                ("5 on the first try".to_string(), false)
            ]
        );
        assert_eq!(
            sub_parts(&["2 runs".into(), "needs 5".into()]),
            [("2 runs".to_string(), true), ("needs 5".to_string(), false)]
        );
        assert!(sub_parts(&[]).is_empty());
    }

    #[test]
    fn two_across_cards_pair_only_under_their_own_heading() {
        let fam = || Line::Family {
            id: "a".into(),
            label: "Anthropic · Claude".into(),
            short: "Claude".into(),
            runs: 9,
        };
        let model = || Line::Model {
            model: "opus".into(),
            label: "Opus 5.5".into(),
            first: 0,
        };
        let row = |sub| Line::Row { index: 0, sub };
        // Family, a model with three efforts, then two single-row models: the single rows start a fresh pair.
        let lines = [
            fam(),
            model(),
            row(true),
            row(true),
            row(true),
            row(false),
            row(false),
            row(false),
        ];
        assert_eq!(
            list_columns(&lines),
            [
                None,
                None,
                Some("1"),
                Some("2"),
                Some("1"),
                Some("1"),
                Some("2"),
                Some("1")
            ]
        );
        // A second model line restarts the pair even after an odd count.
        let lines = [model(), row(true), model(), row(true), row(true)];
        assert_eq!(
            list_columns(&lines),
            [None, Some("1"), None, Some("1"), Some("2")]
        );
    }

    fn run(id: &str, model: &str, runtime: Option<&str>, effort: Option<&str>) -> RunSummary {
        RunSummary {
            id: id.into(),
            model: Some(model.into()),
            runtime: runtime.map(String::from),
            effort: effort.map(String::from),
            ..Default::default()
        }
    }

    #[test]
    fn a_rows_runs_match_model_runtime_and_effort_exactly() {
        let recent = vec![
            run(
                "a",
                "anthropic/claude-opus-5-5",
                Some("claude-code"),
                Some("xhigh"),
            ),
            run(
                "b",
                "anthropic/claude-opus-5-5",
                Some("codex"),
                Some("xhigh"),
            ),
            run(
                "c",
                "anthropic/claude-opus-5-5",
                Some("claude-code"),
                Some("high"),
            ),
            run("d", "anthropic/claude-opus-5-5", Some("claude-code"), None),
        ];
        let ids = |key: &str| {
            runs_of(&recent, key)
                .into_iter()
                .map(|r| r.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ids("anthropic/claude-opus-5-5|claude-code|xhigh"),
            vec!["a"]
        );
        // another runtime is another row
        assert_eq!(ids("anthropic/claude-opus-5-5|codex|xhigh"), vec!["b"]);
        // a row with no effort lists only the runs with none, never every effort
        assert_eq!(ids("anthropic/claude-opus-5-5|claude-code|"), vec!["d"]);
        assert!(ids("zai/glm-5.3|zcode|max").is_empty());
    }

    #[test]
    fn the_example_view_reads() {
        let text = include_str!("../fixtures/scoreboard-view.json");
        let view: ScoreboardView = serde_json::from_str(text).expect("example parses");
        assert_eq!(view.version, SCOREBOARD_VIEW_VERSION);
        assert_eq!(view.uses.len(), 3);
        assert!(view.by_model.is_none());
    }

    #[test]
    fn by_model_is_read_and_a_cells_null_stays_empty() {
        let text = include_str!("../fixtures/scoreboard-by-model.json");
        let by: ByModel = serde_json::from_str(text).expect("by-model parses");
        assert_eq!(by.default_view.as_deref(), Some("pipeline"));
        let pipeline = &by.views[0];
        // Package M's regenerated example: rows below the review bar are never ranked, so the
        // pipeline keeps three jobs, and a pass rate names its first-try count (B6).
        assert_eq!(pipeline.picks.len(), 3);
        let opus = &pipeline.models[0];
        assert_eq!(opus.label, "Opus 5.5");
        assert_eq!(opus.effort_text, "xhigh");
        assert!(opus.cells.contains_key("plan"));
        assert_eq!(opus.cells["plan"], None);
        let cell = opus.cells["worknode-build"].clone().unwrap();
        assert_eq!(cell.word, "Recommended");
        assert_eq!(
            cell.sub,
            vec![
                "7 runs".to_string(),
                "passed review 6 of 6, 5 on the first try".to_string()
            ]
        );
    }

    fn unscored(no_model: u32, no_task_type: u32, unknown_model: u32) -> Unscored {
        Unscored {
            total: no_model + no_task_type + unknown_model,
            no_model,
            no_task_type,
            unknown_model,
            ..Default::default()
        }
    }

    fn sentence(u: &Unscored) -> String {
        unscored_note(u)
            .into_iter()
            .map(|r| r.text)
            .collect::<String>()
            .replace('\u{a0}', " ")
            .trim_end()
            .to_string()
    }

    #[test]
    fn the_unscored_note_names_each_reason_with_its_runs() {
        assert_eq!(
            sentence(&unscored(0, 29, 12)),
            "41 runs not scored: 12 unknown model, 29 no task type"
        );
        // the order is fixed and a reason without runs is left out
        assert_eq!(
            sentence(&unscored(6, 23, 12)),
            "41 runs not scored: 12 unknown model, 23 no task type, 6 no model"
        );
        assert_eq!(sentence(&unscored(1, 0, 0)), "1 run not scored: 1 no model");
        // unreadable files and unknown task types are reasons of their own, first and third
        let all = Unscored {
            total: 10,
            unreadable: 4,
            unknown_task_type: 1,
            ..unscored(2, 2, 1)
        };
        assert_eq!(
            sentence(&all),
            "10 runs and run files not scored: 4 unreadable, 1 unknown model, 1 unknown task type, 2 no task type, 2 no model"
        );
        assert_eq!(
            sentence(&Unscored {
                total: 4,
                unreadable: 4,
                ..Default::default()
            }),
            "4 run files not scored: 4 unreadable"
        );
        // each piece stays whole: a bold count, then its words joined by no-break spaces; the only break
        // opportunity is the plain space after a comma or the colon
        let runs = unscored_note(&unscored(6, 23, 12));
        assert_eq!(runs.len(), 8);
        for (i, r) in runs.iter().enumerate() {
            assert_eq!(r.strong, i % 2 == 0);
            let words = r.text.trim_end_matches(' ');
            assert!(!words.contains(' '), "{:?} breaks inside", r.text);
        }
        assert_eq!(runs[0].text, "41");
        assert_eq!(runs[1].text, "\u{a0}runs\u{a0}not\u{a0}scored: ");
        assert_eq!(runs[7].text, "\u{a0}no\u{a0}model");
        let reasons = unscored_reasons(&unscored(0, 29, 12));
        assert_eq!(
            reasons
                .iter()
                .map(|r| (r.label, r.runs))
                .collect::<Vec<_>>(),
            vec![("Unknown model", 12), ("No task type", 29)]
        );
    }

    #[test]
    fn the_unscored_note_names_scan_limit_and_stays_nowrap_safe() {
        let with_limit = Unscored {
            total: 5,
            scan_limit: 2,
            unreadable: 1,
            ..unscored(0, 0, 2)
        };
        // order: unreadable first, scan limit second, then the model and task type reasons
        assert_eq!(
            sentence(&with_limit),
            "5 runs and run files not scored: 1 unreadable, 2 not read (scan limit), 2 unknown model"
        );
        // each count and its words stay on one line (no-break spaces): no plain space inside a piece
        let runs = unscored_note(&with_limit);
        for (i, r) in runs.iter().enumerate() {
            assert_eq!(r.strong, i % 2 == 0);
            let words = r.text.trim_end_matches(' ');
            assert!(!words.contains(' '), "{:?} breaks inside", r.text);
        }
        let reasons = unscored_reasons(&with_limit);
        assert_eq!(
            reasons
                .iter()
                .map(|r| (r.label, r.runs))
                .collect::<Vec<_>>(),
            vec![
                ("Unreadable", 1),
                ("Not read (scan limit)", 2),
                ("Unknown model", 2)
            ]
        );
        let lines = unscored_lines(&with_limit);
        let flat = lines
            .iter()
            .map(|l| {
                l.1.iter()
                    .map(|r| r.text.as_str())
                    .collect::<Vec<_>>()
                    .join("|")
            })
            .collect::<Vec<_>>();
        assert!(
            flat.iter()
                .any(|t| t.starts_with("Not read (scan limit)|: 2 runs"))
        );
        // missing field reads as 0; stated 0 shows no reason
        let missing = Unscored::read(&serde_json::json!({ "total": 1, "noModel": 1 }));
        assert_eq!(missing.scan_limit, 0);
        assert_eq!(sentence(&missing), "1 run not scored: 1 no model");
        let stated =
            Unscored::read(&serde_json::json!({ "total": 3, "scanLimit": 2, "noModel": 1 }));
        assert_eq!(stated.scan_limit, 2);
        assert_eq!(
            sentence(&stated),
            "3 runs and run files not scored: 2 not read (scan limit), 1 no model"
        );
    }

    #[test]
    fn the_unscored_head_distinguishes_run_files_from_runs() {
        // Two skipped files and no other reason: the count is files, not runs (RECHECK-lane-c Low 3).
        let files = Unscored {
            total: 2,
            scan_limit: 2,
            ..Default::default()
        };
        assert_eq!(unscored_head(&files), "2 run files not scored");
        assert_eq!(
            sentence(&files),
            "2 run files not scored: 2 not read (scan limit)"
        );
        let one = Unscored {
            total: 1,
            unreadable: 1,
            ..Default::default()
        };
        assert_eq!(unscored_head(&one), "1 run file not scored");
        // A mixed total names both units; a pure-run total keeps "runs".
        let mixed = Unscored {
            total: 3,
            scan_limit: 2,
            no_model: 1,
            ..Default::default()
        };
        assert_eq!(unscored_head(&mixed), "3 runs and run files not scored");
        assert_eq!(unscored_head(&unscored(1, 0, 0)), "1 run not scored");
        // The mixed words stay one no-break piece, like every other count's words.
        let note = unscored_note(&mixed);
        assert_eq!(
            note[1].text,
            "\u{a0}runs\u{a0}and\u{a0}run\u{a0}files\u{a0}not\u{a0}scored: "
        );
    }

    #[test]
    fn the_unscored_note_is_hidden_at_none_and_without_the_field() {
        let mut view = ScoreboardView::default();
        assert_eq!(shown_unscored(&view), None);
        view.unscored = Some(
            serde_json::json!({ "total": 0, "noModel": 0, "noTaskType": 0, "unknownModel": 0 }),
        );
        assert_eq!(shown_unscored(&view), None);
        view.unscored = Some(serde_json::json!({ "total": 1, "noTaskType": 1 }));
        assert_eq!(shown_unscored(&view), Some(unscored(0, 1, 0)));
        // a count that is not a whole number reads as 0; an unknown model without a text id is left out
        let odd = Unscored::read(&serde_json::json!({
            "total": 3, "noModel": -1, "unknownModel": 3,
            "unknownModels": [{ "id": 7, "runs": 1 }, { "id": "a/b", "runs": "2" }, { "id": "c/d", "runs": 2 }]
        }));
        assert_eq!(odd.no_model, 0);
        assert_eq!(
            odd.unknown_models,
            vec![
                UnknownModel {
                    id: "a/b".into(),
                    runs: 0
                },
                UnknownModel {
                    id: "c/d".into(),
                    runs: 2
                }
            ]
        );
        // an older server's view without the field, or with null, reads and shows nothing
        let old: ScoreboardView = serde_json::from_str(r#"{"version":1,"unscored":null}"#).unwrap();
        assert_eq!(shown_unscored(&old), None);
    }

    #[test]
    fn unknown_ids_past_the_listed_ones_are_counted_not_dropped() {
        let text = include_str!("../fixtures/scoreboard-view.json");
        let view: ScoreboardView = serde_json::from_str(text).expect("example parses");
        let u = shown_unscored(&view).expect("the fixture has runs not scored");
        assert_eq!(
            sentence(&u),
            "48 runs and run files not scored: 4 unreadable, 12 unknown model, 3 unknown task type, 23 no task type, 6 no model"
        );
        assert_eq!((u.unreadable, u.unknown_task_type), (4, 3));
        assert_eq!(u.unknown_models.len(), 2);
        assert_eq!(
            u.unknown_models[1].id,
            "builtin:example-coding-plan\\Example-4.2"
        );
        assert_eq!(unlisted_unknown_runs(&u), 2);
        let lines = unscored_lines(&u);
        let text = |l: &(&str, Vec<Run>)| {
            l.1.iter()
                .map(|r| r.text.as_str())
                .collect::<Vec<_>>()
                .join("|")
        };
        assert_eq!(lines[0].0, "sbu-head");
        assert_eq!(text(&lines[0]), "48 runs and run files not scored");
        assert_eq!(
            text(&lines[2]),
            "Unreadable|: 4 runs · the reader refused the run file (each is named under Sources)"
        );
        assert_eq!(
            text(&lines[3]),
            "Unknown model|: 12 runs · its model is not in the catalog or its alias table"
        );
        assert_eq!(
            text(&lines[4]),
            "Unknown task type|: 3 runs · its task type is not in the catalog"
        );
        assert_eq!(lines[7].0, "cap sbu-cap");
        assert_eq!(
            text(&lines[8]),
            "example-vendor/example-model-9-preview|7 runs"
        );
        assert_eq!(
            lines.last().map(text).as_deref(),
            Some("2 more runs under other ids.")
        );
        assert_eq!(lines.len(), 11);
        // no unknown ids: no heading for them and nothing over
        let bare = unscored(0, 4, 0);
        assert!(
            unscored_lines(&bare)
                .iter()
                .all(|l| !l.0.contains("sbu-cap") && !l.0.contains("sbu-more"))
        );
        // a list that already covers every run leaves nothing over (and never underflows)
        let mut all = u.clone();
        all.unknown_models[0].runs = 40;
        assert_eq!(unlisted_unknown_runs(&all), 0);
    }

    #[test]
    fn verdicts_are_words_with_one_class_each() {
        assert_eq!(verdict_class("recommended"), "v-rec");
        assert_eq!(verdict_class("avoid"), "v-avoid");
        assert_eq!(verdict_class("not-enough-data"), "v-nd");
    }

    #[test]
    fn row_source_chip_keys_off_row_state_and_live_age_without_inventing_missing_age() {
        let bare: ModelRow = serde_json::from_str(r#"{"key":"m|r|e"}"#).unwrap();
        assert_eq!(row_source_chip(&bare, 0), None);

        let ok: ModelRow = serde_json::from_str(
            r#"{"key":"m|r|e","sourceState":"ok","asOf":"2026-11-06T16:30:00.000Z","ageSeconds":12}"#,
        )
        .unwrap();
        assert_eq!(row_source_chip(&ok, 30), None);

        let unreadable: ModelRow = serde_json::from_str(
            r#"{"key":"m|r|e","sourceState":"unreadable","asOf":"2026-11-06T16:25:00.000Z","ageSeconds":300}"#,
        )
        .unwrap();
        let chip = row_source_chip(&unreadable, 0).expect("unreadable row carries a chip");
        assert_eq!(chip.state, "unreadable");
        assert_eq!(chip.tone, "warn");
        assert_eq!(chip.text(), "Cached · 5m ago");
        assert_eq!(
            row_source_chip(&unreadable, 60).unwrap().text(),
            "Cached · 6m ago"
        );

        let stale: ModelRow =
            serde_json::from_str(r#"{"key":"m|r|e","sourceState":"stale","ageSeconds":600}"#)
                .unwrap();
        let chip = row_source_chip(&stale, 0).expect("stale row carries a chip");
        assert_eq!(chip.tone, "warn");
        assert_eq!(chip.text(), "Cached · 10m ago");

        let error_cached: ModelRow =
            serde_json::from_str(r#"{"key":"m|r|e","sourceState":"error","ageSeconds":420}"#)
                .unwrap();
        let chip = row_source_chip(&error_cached, 0).expect("error row carries a chip");
        assert_eq!(chip.tone, "crit");
        assert_eq!(chip.text(), "Unavailable · 7m ago");

        let error_no_age: ModelRow = serde_json::from_str(
            r#"{"key":"m|r|e","sourceState":"error","asOf":null,"ageSeconds":null}"#,
        )
        .unwrap();
        let chip = row_source_chip(&error_no_age, 120).expect("error row without age still warns");
        assert_eq!(chip.tone, "crit");
        assert_eq!(chip.age, None);
        assert_eq!(chip.text(), "Unavailable");

        let unknown: ModelRow =
            serde_json::from_str(r#"{"key":"m|r|e","sourceState":"mystery","ageSeconds":60}"#)
                .unwrap();
        assert_eq!(row_source_chip(&unknown, 0), None);
    }
}

#[cfg(test)]
mod m4_l1_tests {
    use super::*;

    /// The fixture's case: the kept Scout 1.0 benchmark file failed, so the model's aggregate
    /// health is unreadable while both of its jobs' own evidence is healthy.
    fn model() -> ModelRow {
        serde_json::from_str(
            r#"{
                "key":"anthropic/claude-opus-5-5|claude-code|xhigh",
                "label":"Opus 5.5","effortText":"xhigh","runtime":"Claude Code",
                "sourceState":"unreadable","asOf":"2026-11-06T16:25:00.000Z","ageSeconds":300,
                "cells":{
                    "worknode-build":{"verdict":"recommended","word":"Recommended","sub":[]},
                    "scout":{"verdict":"fine","word":"Fine","sub":[]}
                },
                "report":[]
            }"#,
        )
        .unwrap()
    }

    /// A row whose Scout job has its own failed file.
    fn own_failure() -> ModelRow {
        serde_json::from_str(
            r#"{
                "key":"anthropic/claude-opus-5-5|claude-code|xhigh",
                "label":"Opus 5.5","effortText":"xhigh","runtime":"Claude Code",
                "sourceState":"unreadable","asOf":"2026-11-06T16:25:00.000Z","ageSeconds":300,
                "cells":{
                    "worknode-build":{"verdict":"recommended","word":"Recommended","sub":[]},
                    "scout":{"verdict":"fine","word":"Fine","sub":[],"sourceState":"unreadable","ageSeconds":60}
                },
                "report":[]
            }"#,
        )
        .unwrap()
    }

    fn jobs() -> Vec<Job> {
        vec![
            Job {
                id: "worknode-build".into(),
                label: "WorkNode build".into(),
            },
            Job {
                id: "scout".into(),
                label: "Scout".into(),
            },
        ]
    }

    /// M4: the model's aggregate health sits in its heading; a job's verdict shows a chip only
    /// from that job's own evidence (the first-cell fallback must not put Cached on a healthy
    /// WorkNode build because a Scout benchmark file failed).
    #[test]
    fn model_health_stays_on_the_heading_and_never_moves_to_a_healthy_job() {
        let places = chip_places(&model(), &jobs());
        assert!(
            places.heading,
            "the model-wide chip belongs in the model heading"
        );
        assert_eq!(
            places.jobs,
            vec![false, false],
            "no healthy job carries the model's chip"
        );
        let places = chip_places(&own_failure(), &jobs());
        assert_eq!(
            places.jobs,
            vec![false, true],
            "a job with its own failed file still carries its own chip"
        );
    }

    /// The detail grid, same rule: each job's report supplies its chip, never the model's.
    #[test]
    fn detail_jobs_carry_only_their_own_report_chip() {
        let report: Vec<JobReport> = serde_json::from_str(
            r#"[
                {"label":"WorkNode build","verdict":"recommended","word":"Recommended","basis":"observed","measures":[],"compare":[]},
                {"label":"Scout","verdict":"fine","word":"Fine","basis":"observed","measures":[],"compare":[],
                 "sourceState":"unreadable","ageSeconds":300}
            ]"#,
        )
        .unwrap();
        assert_eq!(report_chip_places(&report), vec![false, true]);
    }

    /// L1: a cache hit's view was composed before it was read, so every age it carries starts
    /// that much older. A second visitor 50 s after a failure reads a 5-minute-old failure, not
    /// "just now".
    #[test]
    fn a_cache_hit_starts_the_view_clock_at_its_server_age() {
        assert_eq!(view_age(0, 50), 50);
        assert_eq!(view_age(10, 50), 60);
        assert_eq!(
            view_age(-4, 50),
            50,
            "a browser clock that moved back adds no time"
        );
        assert_eq!(
            view_age(10, -3),
            10,
            "an older server's absent cache age is 0"
        );
        let failing: ModelRow =
            serde_json::from_str(r#"{"key":"m|r|e","sourceState":"unreadable","ageSeconds":300}"#)
                .unwrap();
        let chip = row_source_chip(&failing, view_age(0, 50)).expect("a failing row has a chip");
        assert_eq!(chip.text(), "Cached · 6m ago");
        assert_eq!(
            row_source_chip(&failing, view_age(0, 0)).unwrap().text(),
            "Cached · 5m ago",
            "without the server age the same read would be too young (the bug)"
        );
    }
}
