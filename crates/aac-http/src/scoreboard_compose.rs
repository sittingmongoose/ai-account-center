//! Aggregate-backed Scoreboard view composer.
//!
//! Composes `/api/scoreboard` directly from the pre-aggregated `run_sb_*` buckets and bounded
//! recent windows in [`aac_store::scoreboard_agg::ScoreboardRead`], without materializing
//! `ResolvedHistory`, parsing full run documents, or building the multi-megabyte presentation
//! facts JSON. Produces byte-identical JSON to `aac_status::read_scoreboard::compose_fed_parts`.

use crate::compress::{SpliceStream, SpliceStreamResult};
use aac_num::view;
use aac_status::model_identity::{AliasTable, Model, normalize_model};
use aac_status::read_context::{
    PROTO_NAMES, age, array, median, number, plural, proto_named, rounded, s,
};
use aac_status::scoreboard::{
    CatalogIn, ColumnIn, ColumnRunIn, CountsIn, IdentityIn, MeasureIn, ProcessIn, RowIn, SourceIn,
    TaskIn, UseIn, ViewIn,
};
use aac_store::scoreboard_agg::{
    BucketAgg, BucketCostSample, BucketFlag, BucketJoinedReview, BucketKey, BucketMetricRow,
    BucketRunSummary, ScoreboardFilter, ScoreboardRead, SpeedSample, newest_cmp,
};
use aac_views::decline::Decline;
use aac_views::js_json::{CLOCK_KEYS, Writer, array_index, ordered};
use serde_json::{Map, Value as V, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

const NAME_WITHHELD: &str = "(name withheld)";

pub(crate) struct ComposeInput<'a> {
    pub(crate) now: i64,
    pub(crate) now_clock: &'a str,
    pub(crate) time_zone: &'a str,
    pub(crate) root: &'a str,
    pub(crate) catalog: &'a V,
    pub(crate) read: ScoreboardRead,
    pub(crate) filter: &'a ScoreboardFilter,
    pub(crate) filter_from: Option<&'a str>,
    pub(crate) filter_to: Option<&'a str>,
    pub(crate) filter_source: &'a str,
    pub(crate) filter_task_type: Option<&'a str>,
    pub(crate) pass_state: &'a str,
    pub(crate) pass_problems: &'a [V],
    pub(crate) safe_paths: &'a HashMap<String, String>,
    pub(crate) seed_failures: &'a [V],
    pub(crate) importing: bool,
}

pub(crate) struct ComposedEncoded {
    pub(crate) stream: SpliceStreamResult,
    pub(crate) etag: String,
    pub(crate) swr_safe: bool,
}

struct JsonStream {
    full: SpliceStream,
    identity: Sha256,
    hidden: usize,
}

struct StreamObject<'w> {
    writer: &'w mut JsonStream,
    first: bool,
    first_identity: bool,
}

impl JsonStream {
    fn new() -> Self {
        Self {
            full: SpliceStream::new(),
            identity: Sha256::new(),
            hidden: 0,
        }
    }

    fn raw(&mut self, bytes: &[u8]) {
        self.full.write(bytes);
        if self.hidden == 0 {
            self.identity.update(bytes);
        }
    }

    fn preformatted(&mut self, full_bytes: &[u8], identity_bytes: &[u8]) {
        self.full.write(full_bytes);
        if self.hidden == 0 {
            self.identity.update(identity_bytes);
        }
    }

    fn string(&mut self, text: &str) {
        let bytes = text.as_bytes();
        self.raw(b"\"");
        let mut start = 0;
        for (i, &b) in bytes.iter().enumerate() {
            let escape: &[u8] = match b {
                b'"' => b"\\\"",
                b'\\' => b"\\\\",
                0x08 => b"\\b",
                0x09 => b"\\t",
                0x0a => b"\\n",
                0x0c => b"\\f",
                0x0d => b"\\r",
                0x00..=0x1f => b"",
                _ => continue,
            };
            self.raw(&bytes[start..i]);
            if escape.is_empty() {
                const HEX: &[u8; 16] = b"0123456789abcdef";
                self.raw(&[
                    b'\\',
                    b'u',
                    b'0',
                    b'0',
                    HEX[usize::from(b >> 4)],
                    HEX[usize::from(b & 0xf)],
                ]);
            } else {
                self.raw(escape);
            }
            start = i + 1;
        }
        self.raw(&bytes[start..]);
        self.raw(b"\"");
    }

    fn opt_str(&mut self, text: Option<&str>) {
        match text {
            Some(t) => self.string(t),
            None => self.raw(b"null"),
        }
    }

    fn bool_val(&mut self, value: bool) {
        self.raw(if value { b"true" } else { b"false" });
    }

    fn usize_val(&mut self, value: usize) {
        let mut w = Writer::plain(24);
        w.number(&serde_json::Number::from(value));
        self.raw(&w.into_bytes());
    }

    fn u64_val(&mut self, value: u64) {
        let mut w = Writer::plain(24);
        w.number(&serde_json::Number::from(value));
        self.raw(&w.into_bytes());
    }

    fn f64_opt(&mut self, value: Option<f64>) {
        match value {
            Some(v) if v.is_finite() => self.raw(aac_num::ecma::to_string(v).as_bytes()),
            _ => self.raw(b"null"),
        }
    }

    fn number(&mut self, n: &serde_json::Number) {
        const EXACT: u64 = 1 << 53;
        match (n.as_u64(), n.as_i64()) {
            (Some(u), _) if u <= EXACT => self.raw(u.to_string().as_bytes()),
            (_, Some(i)) if i.unsigned_abs() <= EXACT => self.raw(i.to_string().as_bytes()),
            _ => {
                let mut w = Writer::plain(32);
                w.number(n);
                self.raw(&w.into_bytes());
            }
        }
    }

    fn value(&mut self, value: &V) {
        match value {
            V::Null => self.raw(b"null"),
            V::Bool(true) => self.raw(b"true"),
            V::Bool(false) => self.raw(b"false"),
            V::Number(n) => self.number(n),
            V::String(s) => self.string(s),
            V::Array(items) => {
                self.raw(b"[");
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        self.raw(b",");
                    }
                    self.value(item);
                }
                self.raw(b"]");
            }
            V::Object(map) => self.map(map),
        }
    }

    fn map(&mut self, map: &Map<String, V>) {
        let mut obj = self.object();
        if map.keys().any(|k| array_index(k).is_some()) {
            for (key, member) in ordered(map) {
                obj.member(key, |w| w.value(member));
            }
        } else {
            for (key, member) in map {
                obj.member(key, |w| w.value(member));
            }
        }
        obj.end();
    }

    fn object(&mut self) -> StreamObject<'_> {
        self.raw(b"{");
        StreamObject {
            writer: self,
            first: true,
            first_identity: true,
        }
    }

    fn begin_age_slot(&mut self) {
        self.full.begin_slot();
    }

    fn end_age_slot(&mut self) {
        self.full.end_slot();
    }

    fn finish(self) -> Option<(SpliceStreamResult, String)> {
        let stream = self.full.finish()?;
        let digest = self.identity.finalize();
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        Some((stream, format!("W/\"{hex}\"")))
    }
}

impl StreamObject<'_> {
    fn member(&mut self, key: &str, write: impl FnOnce(&mut JsonStream)) {
        let clock = CLOCK_KEYS.contains(&key);
        let w = &mut *self.writer;
        if !self.first {
            w.full.write(b",");
        }
        self.first = false;
        if w.hidden == 0 && !clock {
            if !self.first_identity {
                w.identity.update(b",");
            }
            self.first_identity = false;
        }
        if clock {
            w.hidden += 1;
        }
        w.string(key);
        w.raw(b":");
        write(w);
        if clock {
            w.hidden -= 1;
        }
    }

    fn end(self) {
        self.writer.raw(b"}");
    }
}

struct ClockCtx<'a> {
    now: i64,
    now_clock: &'a str,
    zone: aac_num::intl::Zone,
}

impl<'a> ClockCtx<'a> {
    fn new(time_zone: &str, now: i64, now_clock: &'a str) -> Option<Self> {
        let offsets = crate::zone_facts::server_zone_facts(time_zone, now)?;
        Some(Self {
            now,
            now_clock,
            zone: offsets.zone,
        })
    }

    fn iso(&self, ms: Option<i64>) -> Option<V> {
        match ms {
            None => Some(V::Null),
            Some(m) => aac_num::ecma::to_iso_string(m).map(V::String),
        }
    }

    fn clock(&self, ms: i64) -> Option<String> {
        if ms == self.now {
            return Some(self.now_clock.to_string());
        }
        self.zone.words(ms).map(|(clock, _)| clock)
    }

    /// Match `read_context::Context::epoch`: `Ok(Some(ms))` = parsed instant, `Ok(None)` = null
    /// or ISO-prefixed NaN, `Err(())` = invalid (declines view).
    fn epoch(&self, value: &V) -> Result<Option<i64>, ()> {
        if value.is_null() {
            return Ok(None);
        }
        if let Some(ms) = value
            .as_i64()
            .filter(|ms| ms.unsigned_abs() <= aac_num::ecma::MAX_SAFE_INTEGER as u64)
        {
            return Ok(Some(ms));
        }
        if let Some(text) = value.as_str() {
            if let Some(ms) = aac_num::ecma::parse_instant(text) {
                return Ok(Some(ms));
            }
            if aac_num::ecma::iso_prefixed(text) {
                return Ok(None);
            }
        }
        Err(())
    }

    fn compare(&self, a: &str, b: &str) -> std::cmp::Ordering {
        if a == b {
            std::cmp::Ordering::Equal
        } else {
            aac_num::intl::collate(a, b)
        }
    }
}

fn is_proto_str(text: &str) -> bool {
    PROTO_NAMES.contains(&text)
}

fn unit_index(unit: &str) -> Option<usize> {
    match unit {
        "record" => Some(0),
        "file" => Some(1),
        "item" => Some(2),
        "word" => Some(3),
        "task" => Some(4),
        _ => None,
    }
}

fn units_for_size(task_size: &[Option<u64>; 5], unit_idx: usize) -> Option<u64> {
    match task_size[unit_idx] {
        Some(n) if n > 0 => Some(n),
        Some(_) => None,
        None if unit_idx == 4 => Some(1),
        _ => None,
    }
}

fn verdict_label(verdict: &str) -> &'static str {
    match verdict {
        "recommended" => "Recommended",
        "fine" => "Fine",
        "avoid" => "Avoid for this",
        _ => "Not enough data yet",
    }
}

/// Build the store-backed `runs.problems` array in the exact order of `ScoreboardOwned::state_rows`:
/// refused files (by pathHash), pass problems, then correction refusal problems (by cursor).
pub(crate) fn build_problems(
    read: &ScoreboardRead,
    pass_problems: &[V],
    safe_paths: &HashMap<String, String>,
) -> Vec<V> {
    let mut problems: Vec<V> = read
        .refused
        .iter()
        .map(|row| {
            let file = safe_paths
                .get(&row.path_hash)
                .cloned()
                .or_else(|| row.retained_file.clone())
                .unwrap_or_else(|| {
                    format!(
                        "refused/{NAME_WITHHELD} {}",
                        &row.path_hash[..row.path_hash.len().min(12)]
                    )
                });
            json!({
                "file": file,
                "reason": row.reason,
                "since": row.at_ms,
            })
        })
        .collect();
    problems.extend(pass_problems.iter().cloned());
    for cp in &read.correction_problems {
        problems.push(json!({
            "file": cp.file,
            "reason": cp.reason,
            "since": cp.since,
        }));
    }
    problems
}

/// Live-catalog model normalizer (same logic as `ScoreboardOwned::held_docs`).
struct CatalogNorm<'a> {
    models: Vec<Model<'a>>,
    aliases: &'a Map<String, V>,
    effort_suffixes: Vec<String>,
    memo: HashMap<(String, Option<String>), (String, Option<String>)>,
}

impl<'a> CatalogNorm<'a> {
    fn new(
        catalog: &'a V,
        efforts_buf: &'a [Vec<String>],
        empty_aliases: &'a Map<String, V>,
    ) -> Self {
        let models: Vec<Model<'a>> = catalog["models"]
            .as_array()
            .map(|rows| {
                rows.iter()
                    .zip(efforts_buf.iter())
                    .map(|(row, eff)| Model {
                        model: row["model"].as_str().unwrap_or_default(),
                        efforts: eff,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let aliases = catalog["aliases"].as_object().unwrap_or(empty_aliases);
        let effort_suffixes: Vec<String> = catalog["effortSuffixes"]
            .as_array()
            .map(|rows| {
                rows.iter()
                    .filter_map(V::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        Self {
            models,
            aliases,
            effort_suffixes,
            memo: HashMap::new(),
        }
    }

    fn normalize(&mut self, model_id: &str, effort: Option<&str>) -> (String, Option<String>) {
        if model_id.is_empty() {
            return (String::new(), effort.map(str::to_string));
        }
        let key = (model_id.to_string(), effort.map(str::to_string));
        if let Some(hit) = self.memo.get(&key) {
            return hit.clone();
        }
        let table = AliasTable {
            aliases: self.aliases,
            effort_suffixes: &self.effort_suffixes,
        };
        let resolved = normalize_model(model_id, effort, &self.models, Some(&table));
        let out = (resolved.id, resolved.effort);
        self.memo.insert(key, out.clone());
        out
    }
}

fn collect_catalog_efforts(catalog: &V) -> Vec<Vec<String>> {
    catalog["models"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .map(|row| {
                    row["efforts"]
                        .as_array()
                        .map(|efforts| {
                            efforts
                                .iter()
                                .filter_map(V::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default()
                })
                .collect()
        })
        .unwrap_or_default()
}

fn write_opt_str_plain(w: &mut Writer, text: Option<&str>) {
    match text {
        Some(t) => w.string(t),
        None => w.raw(b"null"),
    }
}

fn summary_bytes(
    run: &BucketRunSummary,
    norm_model: &str,
    norm_effort: Option<&str>,
    model_labels: &HashMap<&str, &V>,
) -> Box<[u8]> {
    let mut w = Writer::plain(512);
    let mut obj = w.object();
    obj.member("id", |w| w.string(&run.id));
    obj.member("writer", |w| w.string(&run.writer));
    obj.member("source", |w| {
        w.string(if run.source_benchmark {
            "benchmark"
        } else {
            "observed"
        });
    });
    obj.member("benchmark", |w| {
        write_opt_str_plain(w, run.benchmark.as_deref());
    });
    obj.member("project", |w| {
        write_opt_str_plain(w, run.project.as_deref());
    });
    obj.member("stream", |w| {
        write_opt_str_plain(w, run.stream.as_deref());
    });
    obj.member("task", |w| {
        let mut task = w.object();
        task.member("id", |w| w.string(&run.task_id));
        task.member("type", |w| {
            write_opt_str_plain(w, run.task_type.as_deref());
        });
        task.member("title", |w| w.string(&run.task_title));
        task.end();
    });
    obj.member("model", |w| {
        if norm_model.is_empty() {
            w.raw(b"null");
        } else {
            w.string(norm_model);
        }
    });
    obj.member("label", |w| {
        if norm_model.is_empty() {
            w.raw(b"null");
        } else if let Some(label) = model_labels.get(norm_model) {
            w.value(label);
        } else {
            w.string(norm_model);
        }
    });
    obj.member("runtime", |w| {
        write_opt_str_plain(w, run.harness.as_deref());
    });
    obj.member("effort", |w| write_opt_str_plain(w, norm_effort));
    obj.member("process", |w| match &run.process {
        Some((id, ver)) => {
            let mut proc_obj = w.object();
            proc_obj.member("id", |w| w.string(id));
            proc_obj.member("version", |w| write_opt_str_plain(w, ver.as_deref()));
            proc_obj.end();
        }
        None => w.raw(b"null"),
    });
    obj.member("outcome", |w| w.string(&run.outcome));
    obj.member("endedAt", |w| w.string(&run.ended_at));
    obj.member("wallSeconds", |w| match run.wall_seconds {
        Some(v) if v.is_finite() => w.raw(aac_num::ecma::to_string(v).as_bytes()),
        _ => w.raw(b"null"),
    });
    obj.member("imported", |w| match &run.imported {
        Some((from, at)) => {
            let mut imp = w.object();
            imp.member("from", |w| w.string(from));
            imp.member("at", |w| w.string(at));
            imp.end();
        }
        None => w.raw(b"null"),
    });
    obj.member("review", |w| match &run.review {
        Some(rev) => {
            let mut r = w.object();
            r.member("of", |w| w.string(&rev.of));
            r.member("verdict", |w| w.string(&rev.verdict));
            r.member("overturned", |w| {
                w.raw(if rev.overturned { b"true" } else { b"false" });
            });
            r.member("disputed", |w| {
                w.raw(if rev.disputed { b"true" } else { b"false" });
            });
            r.member("by", |w| write_opt_str_plain(w, rev.by.as_deref()));
            r.end();
        }
        None => w.raw(b"null"),
    });
    obj.member("flags", |w| w.raw(run.flags_len.to_string().as_bytes()));
    obj.member("evidence", |w| {
        w.raw(b"[");
        for (i, (label, path)) in run.evidence.iter().enumerate() {
            if i > 0 {
                w.raw(b",");
            }
            let mut ev = w.object();
            ev.member("label", |w| w.string(label));
            ev.member("path", |w| w.string(path));
            ev.end();
        }
        w.raw(b"]");
    });
    obj.end();
    w.into_bytes().into_boxed_slice()
}

fn flags_bytes(flags: &[&BucketFlag]) -> Box<[u8]> {
    let mut w = Writer::plain(flags.len().saturating_mul(160).max(2));
    w.raw(b"[");
    for (i, f) in flags.iter().enumerate() {
        if i > 0 {
            w.raw(b",");
        }
        let mut obj = w.object();
        obj.member("kind", |w| w.string(&f.kind));
        obj.member("run", |w| w.string(&f.run_id));
        obj.member("detail", |w| w.string(&f.detail));
        obj.member("evidence", |w| w.string(&f.evidence));
        obj.member("reportedBy", |w| {
            write_opt_str_plain(w, f.reported_by.as_deref());
        });
        obj.end();
    }
    w.raw(b"]");
    w.into_bytes().into_boxed_slice()
}

/// One row's key: model, harness and effort, then the process when the task is scored by process. One rule with
/// `read_scoreboard::row_key`, which builds the same key from a run document.
fn row_key(
    model: &str,
    harness: &str,
    effort: &str,
    by_process: bool,
    proc_id: &str,
    proc_ver: &str,
) -> String {
    aac_status::read_scoreboard::row_key(
        model,
        harness,
        effort,
        by_process.then_some((proc_id, proc_ver)),
    )
}

/// The surface words one row may carry: the buckets' answer when every bucket of the row gives the same one, else
/// `None`. Two surfaces that share a harness id would otherwise be captioned by whichever of them ran first.
fn group_surface<'a>(buckets: impl Iterator<Item = &'a BucketKey>) -> Option<String> {
    let mut labels = buckets
        .map(|key| aac_status::scoreboard::surface_label(Some(&key.provider), Some(&key.harness)));
    let first = labels.next().flatten()?;
    labels
        .all(|label| label.as_deref() == Some(first.as_str()))
        .then_some(first)
}

fn stat_json(values: &[f64]) -> Option<V> {
    Some(json!({
        "value": rounded(median(values))?,
        "n": values.len(),
        "low": rounded(values.iter().copied().reduce(f64::min))?,
        "high": rounded(values.iter().copied().reduce(f64::max))?,
    }))
}

fn blank_measure(unit: &str) -> V {
    json!({
        "value": null,
        "unit": unit,
        "n": 0,
        "low": null,
        "high": null,
        "interval": null,
        "of": null,
        "per": null,
        "preliminary": false,
    })
}

fn range_measure(unit: &str, values: &[f64]) -> Option<V> {
    let mut v = blank_measure(unit);
    for (k, item) in stat_json(values)?.as_object()? {
        v[k] = item.clone();
    }
    v["interval"] = if values.is_empty() {
        V::Null
    } else {
        json!("range")
    };
    Some(v)
}

fn share_measure(unit: &str, of: f64, per: f64, n: usize) -> Option<V> {
    let mut v = blank_measure(unit);
    v["n"] = json!(n);
    if per <= 0.0 {
        return Some(v);
    }
    v["value"] = json!(view::precision(of / per, 4)?);
    v["of"] = json!(view::precision(of, 10)?);
    v["per"] = json!(view::precision(per, 10)?);
    if of >= 0.0 && of <= per {
        let z = 1.6448536269514722;
        let z2 = z * z;
        let p = of / per;
        let den = 1.0 + z2 / per;
        let centre = (p + z2 / (2.0 * per)) / den;
        let margin = z * ((p * (1.0 - p)) / per + z2 / (4.0 * per * per)).sqrt() / den;
        v["low"] = json!(view::precision((centre - margin).max(0.0), 4)?);
        v["high"] = json!(view::precision((centre + margin).min(1.0), 4)?);
        v["interval"] = json!("wilson90");
    }
    Some(v)
}

struct ValidJoinedReview<'a> {
    rev: &'a BucketJoinedReview,
    in_filter: bool,
    reviewer_model_id: String,
    reviewer_effort: Option<String>,
}

fn review_in_filter(filter: &ScoreboardFilter, rev: &BucketJoinedReview) -> bool {
    filter.from_ms.is_none_or(|f| rev.review_cursor_ms >= f)
        && filter.to_ms.is_none_or(|t| rev.review_cursor_ms <= t)
        && filter
            .source_benchmark
            .is_none_or(|b| rev.review_source_benchmark == b)
        && filter
            .task_type
            .as_deref()
            .is_none_or(|tt| rev.review_task_type.as_deref() == Some(tt))
}

struct BucketRef<'a> {
    key: &'a BucketKey,
    agg: &'a BucketAgg,
    norm_model: String,
    norm_effort: Option<String>,
}

fn collect_valid_reviews<'a>(
    buckets: &[&BucketRef<'a>],
    filter: &ScoreboardFilter,
    known_models: &HashSet<&str>,
    known_types: &HashSet<&str>,
    norm: &mut CatalogNorm<'_>,
) -> Result<Vec<ValidJoinedReview<'a>>, Decline> {
    let review_type_known = known_types.contains("review");
    let mut out: Vec<ValidJoinedReview<'a>> = Vec::new();
    for b in buckets {
        for rev in &b.agg.joined_reviews {
            let in_f = review_in_filter(filter, rev);
            if !in_f && !filter.from_ms.is_none_or(|f| rev.review_cursor_ms >= f) {
                continue;
            }
            if !in_f && rev.review_has_proto {
                return Err(Decline::Unsupported);
            }
            let Some(raw_rev_model) = rev.review_model_id.as_deref() else {
                continue;
            };
            if rev.review_task_type.as_deref() != Some("review") || !review_type_known {
                continue;
            }
            if rev.review_id == rev.target_id || rev.review_ended_epoch < rev.target_ended_epoch {
                continue;
            }
            let (rev_model_id, rev_effort) = if in_f {
                norm.normalize(raw_rev_model, rev.review_effort.as_deref())
            } else {
                (raw_rev_model.to_string(), rev.review_effort.clone())
            };
            if !known_models.contains(rev_model_id.as_str()) {
                continue;
            }
            out.push(ValidJoinedReview {
                rev,
                in_filter: in_f,
                reviewer_model_id: rev_model_id,
                reviewer_effort: rev_effort,
            });
        }
    }
    out.sort_by(|a, b| {
        a.rev
            .target_cursor_ms
            .cmp(&b.rev.target_cursor_ms)
            .then_with(|| a.rev.target_id.cmp(&b.rev.target_id))
            .then_with(|| a.rev.review_ended_epoch.cmp(&b.rev.review_ended_epoch))
            .then_with(|| b.in_filter.cmp(&a.in_filter))
            .then_with(|| a.rev.review_cursor_ms.cmp(&b.rev.review_cursor_ms))
            .then_with(|| a.rev.review_id.cmp(&b.rev.review_id))
    });
    Ok(out)
}

fn compute_cost(
    buckets: &[&BucketRef<'_>],
    unit: &str,
    valid_reviews: &[ValidJoinedReview<'_>],
) -> Option<V> {
    let mut samples: Vec<&BucketCostSample> = Vec::new();
    for b in buckets {
        samples.extend(b.agg.cost_samples.iter());
    }
    samples.sort_by(|a, b| {
        a.cursor_ms
            .cmp(&b.cursor_ms)
            .then_with(|| a.run_id.cmp(&b.run_id))
    });

    let u_opt = unit_index(unit);
    let overturned_targets: HashSet<u32> = valid_reviews
        .iter()
        .filter(|vr| vr.rev.overturned && !vr.rev.disputed)
        .map(|vr| vr.rev.target_r)
        .collect();

    let eval_rate = |read: &dyn Fn(&BucketCostSample) -> Option<f64>, label: &str| -> Option<V> {
        let (mut total, mut accepted, mut n) = (0.0f64, 0.0f64, 0u64);
        for sample in &samples {
            let (Some(cost), Some(units)) = (
                read(sample),
                u_opt.and_then(|u| units_for_size(&sample.task_size, u)),
            ) else {
                continue;
            };
            n += 1;
            total += cost;
            if sample.outcome_done && !overturned_targets.contains(&sample.r) {
                accepted += units as f64;
            }
        }
        Some(json!({
            "value": if n > 0 && accepted > 0.0 {
                json!(view::precision(total / accepted, 4)?)
            } else {
                V::Null
            },
            "unit": format!("{label}/{unit}"),
            "n": n,
        }))
    };

    let eval_quotas = |estimated: bool| -> Option<V> {
        let mut windows: Vec<String> = samples
            .iter()
            .filter_map(|sample| {
                let q = if estimated {
                    sample.cost.estimate.as_ref()?.quota.as_ref()
                } else {
                    sample.cost.quota.as_ref()
                };
                q.map(|(w, _)| w.clone())
            })
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        windows.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        let mut out = Vec::with_capacity(windows.len());
        for window in windows {
            let r = eval_rate(
                &|sample| {
                    let (w, d) = if estimated {
                        sample.cost.estimate.as_ref()?.quota.as_ref()?
                    } else {
                        sample.cost.quota.as_ref()?
                    };
                    (w == &window && *d >= 0.0).then_some(*d)
                },
                "%",
            )?;
            let mut item = json!({"window": window});
            for (k, v) in r.as_object()? {
                item[k] = v.clone();
            }
            out.push(item);
        }
        Some(json!(out))
    };

    let credits = eval_rate(&|sample| sample.cost.credits, "credits")?;
    let usd = eval_rate(&|sample| sample.cost.usd, "usd")?;
    let estimate_credits = eval_rate(
        &|sample| sample.cost.estimate.as_ref().and_then(|e| e.credits),
        "credits",
    )?;
    let estimated: Vec<&BucketCostSample> = samples
        .iter()
        .copied()
        .filter(|sample| sample.cost.estimate.is_some())
        .collect();

    let mut out = blank_measure(s(&credits["unit"]));
    out["value"] = credits["value"].clone();
    out["n"] = credits["n"].clone();
    out["quota"] = eval_quotas(false)?;
    out["usd"] = if usd["n"] != 0 { usd } else { V::Null };
    out["estimate"] = if estimated.is_empty() {
        V::Null
    } else {
        let mut methods: Vec<String> = estimated
            .iter()
            .filter_map(|sample| sample.cost.estimate.as_ref().map(|e| e.method.clone()))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        methods.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        let mut sources: Vec<String> = estimated
            .iter()
            .filter_map(|sample| sample.cost.estimate.as_ref().map(|e| e.source.clone()))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        sources.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        json!({
            "label": "estimate",
            "credits": if estimate_credits["n"] != 0 { estimate_credits } else { V::Null },
            "quota": eval_quotas(true)?,
            "methods": methods,
            "sources": sources,
        })
    };
    Some(out)
}

fn compute_quality(valid_reviews: &[ValidJoinedReview<'_>], unit: &str) -> Option<V> {
    type QualityItemKey<'a> = (Option<&'a str>, &'a str);
    let mut items: Vec<(QualityItemKey<'_>, Vec<&ValidJoinedReview<'_>>)> = Vec::new();
    let mut cannot = 0usize;
    let mut overturns: Vec<V> = Vec::new();
    for vr in valid_reviews {
        let rev = vr.rev;
        if rev.verdict == "cannot-verify" {
            cannot += 1;
            continue;
        }
        let key = (rev.target_project.as_deref(), rev.target_task_id.as_str());
        let pos = items
            .iter()
            .position(|(k, _)| *k == key)
            .unwrap_or_else(|| {
                items.push((key, Vec::new()));
                items.len() - 1
            });
        items[pos].1.push(vr);
        if rev.overturned {
            let model = if !vr.reviewer_model_id.is_empty() {
                let effort = vr.reviewer_effort.as_deref().unwrap_or("");
                json!(if effort.is_empty() {
                    vr.reviewer_model_id.clone()
                } else {
                    format!("{} {effort}", vr.reviewer_model_id)
                })
            } else {
                V::Null
            };
            let by = match &rev.by {
                Some(b) => json!(b),
                None => model,
            };
            overturns.push(json!({
                "run": rev.target_id,
                "review": rev.review_id,
                "by": by,
                "disputed": rev.disputed,
                "evidence": rev.evidence0_path,
            }));
        }
    }
    let (mut passed, mut failed, mut disputed, mut first_try) = (0usize, 0usize, 0usize, 0usize);
    let mut rounds: Vec<f64> = Vec::new();
    for (_, reviews) in &mut items {
        reviews.sort_by_key(|vr| vr.rev.review_ended_epoch);
        let last = reviews.last()?.rev;
        if last.overturned && last.disputed {
            disputed += 1;
        } else if last.verdict == "fail" || last.overturned {
            failed += 1;
        } else {
            passed += 1;
            let round = reviews
                .iter()
                .position(|vr| vr.rev.verdict == "pass" && !vr.rev.overturned)
                .map(|i| i + 1)
                .unwrap_or(0);
            if round == 1 {
                first_try += 1;
            }
            rounds.push(round as f64);
        }
    }
    let mut out = share_measure(
        unit,
        passed as f64,
        (passed + failed) as f64,
        passed + failed,
    )?;
    out["disputed"] = json!(disputed);
    out["cannotVerify"] = json!(cannot);
    out["rounds"] = stat_json(&rounds)?;
    out["firstTry"] = json!(first_try);
    out["overturns"] = json!(overturns);
    Some(out)
}

fn compute_overclaim(valid_reviews: &[ValidJoinedReview<'_>], unit: &str) -> Option<V> {
    let mut by_target: HashMap<u32, bool> = HashMap::new();
    for vr in valid_reviews {
        let rev = vr.rev;
        if !rev.target_outcome_done {
            continue;
        }
        if rev.verdict == "cannot-verify" || (rev.overturned && rev.disputed) {
            continue;
        }
        let is_overturn = rev.overturned && !rev.disputed;
        by_target
            .entry(rev.target_r)
            .and_modify(|ov| *ov |= is_overturn)
            .or_insert(is_overturn);
    }
    let claimed = by_target.len();
    let overturned = by_target.values().filter(|&&ov| ov).count();
    share_measure(unit, overturned as f64, claimed as f64, claimed)
}

fn compute_speed(buckets: &[&BucketRef<'_>], unit: &str) -> Option<V> {
    let u_opt = unit_index(unit);
    let mut per_unit: Vec<f64> = Vec::new();
    let mut per_task: Vec<f64> = Vec::new();
    for b in buckets {
        for SpeedSample {
            wall_seconds,
            task_size,
        } in &b.agg.speed_samples
        {
            per_task.push(*wall_seconds);
            if let Some(u) = u_opt
                && let Some(units) = units_for_size(task_size, u)
            {
                per_unit.push(*wall_seconds / (units as f64));
            }
        }
    }
    let mut out = range_measure(&format!("s/{unit}"), &per_unit)?;
    out["perTask"] = stat_json(&per_task)?;
    Some(out)
}

fn compute_thoroughness(buckets: &[&BucketRef<'_>], unit: &str) -> Option<V> {
    let mut mins: Vec<f64> = Vec::new();
    let mut files: Vec<f64> = Vec::new();
    let mut records: Vec<f64> = Vec::new();
    for b in buckets {
        mins.extend_from_slice(&b.agg.thoroughness_min);
        files.extend_from_slice(&b.agg.thoroughness_files);
        records.extend_from_slice(&b.agg.thoroughness_records);
    }
    let mut v = range_measure(unit, &mins)?;
    v["files"] = stat_json(&files)?;
    v["records"] = stat_json(&records)?;
    Some(v)
}

fn compute_measures(
    buckets: &[&BucketRef<'_>],
    total_n: usize,
    unit: &str,
    listed: &[V],
    defs: &[V],
    valid_reviews: &[ValidJoinedReview<'_>],
) -> Option<V> {
    let mut out = json!({});
    let mut all_metric_rows: Vec<&BucketMetricRow> = buckets
        .iter()
        .flat_map(|b| b.agg.metric_rows.iter())
        .collect();
    all_metric_rows.sort_by(|a, b| {
        a.cursor_ms
            .cmp(&b.cursor_ms)
            .then_with(|| a.run_id.cmp(&b.run_id))
    });
    let total_metric_rows = all_metric_rows.len();
    for id_val in listed {
        let id = s(id_val);
        let Some(def) = defs.iter().find(|d| d["id"] == id) else {
            continue;
        };
        let label = s(&def["unit"]);
        let mut custom_behind: Option<Vec<&BucketMetricRow>> = None;
        let mut value = if def["metric"].is_object() {
            let of_key = s(&def["metric"]["of"]);
            let per_key = s(&def["metric"]["per"]);
            let (mut of_sum, mut per_sum) = (0.0, 0.0);
            let mut behind: Vec<&BucketMetricRow> = Vec::new();
            for row in &all_metric_rows {
                let a = row
                    .metrics
                    .iter()
                    .find(|(k, _)| k == of_key)
                    .map(|(_, v)| *v);
                let p = row
                    .metrics
                    .iter()
                    .find(|(k, _)| k == per_key)
                    .map(|(_, v)| *v);
                if let (Some(a), Some(p)) = (a, p)
                    && a >= 0.0
                    && p > 0.0
                {
                    of_sum += a;
                    per_sum += p;
                    behind.push(*row);
                }
            }
            let n = behind.len();
            custom_behind = Some(behind);
            share_measure(label, of_sum, per_sum, n)?
        } else {
            match id {
                "speed" => compute_speed(buckets, unit)?,
                "quality" => compute_quality(valid_reviews, label)?,
                "thoroughness" => compute_thoroughness(buckets, label)?,
                "laziness" => {
                    let counted: u64 = buckets.iter().map(|b| b.agg.laziness_counted).sum();
                    let lazy: u64 = buckets.iter().map(|b| b.agg.laziness_lazy).sum();
                    share_measure(label, lazy as f64, counted as f64, counted as usize)?
                }
                "cheating" => {
                    let cheated: u64 = buckets.iter().map(|b| b.agg.cheating_count).sum();
                    share_measure(label, cheated as f64, total_n as f64, total_n)?
                }
                "reliability" => {
                    let done: u64 = buckets.iter().map(|b| b.agg.outcome_done).sum();
                    let known: u64 = buckets.iter().map(|b| b.agg.outcome_known).sum();
                    share_measure(label, done as f64, known as f64, known as usize)?
                }
                "overclaim" => compute_overclaim(valid_reviews, label)?,
                "cost" => compute_cost(buckets, unit, valid_reviews)?,
                _ => blank_measure(label),
            }
        };
        let preliminary = def["preliminaryUnless"].as_str().is_some_and(|name| {
            let row_lacks_one =
                |row: &BucketMetricRow| !row.metrics.iter().any(|(k, v)| k == name && *v == 1.0);
            match &custom_behind {
                Some(rows) => rows.iter().any(|row| row_lacks_one(row)),
                None => {
                    total_metric_rows < total_n
                        || all_metric_rows.iter().any(|row| row_lacks_one(row))
                }
            }
        });
        value["preliminary"] = json!(preliminary);
        out[id] = value;
    }
    Some(out)
}

#[derive(Clone, Copy)]
struct JudgeMeasure {
    value: Option<f64>,
    n: Option<f64>,
    of: Option<f64>,
    per: Option<f64>,
    preliminary: bool,
}

struct BaseColumn {
    source: &'static str,
    benchmark: Option<String>,
    benchmark_label: V,
    n: usize,
    imported: usize,
    reviews: usize,
    preliminary: bool,
    first_run_id: String,
    run_ended_ats: Vec<String>,
    judge_measures: HashMap<String, JudgeMeasure>,
    view_measures: HashMap<String, Option<MeasureIn>>,
    measures_json: Box<[u8]>,
    measures_identity_json: Option<Box<[u8]>>,
    flags_json: Box<[u8]>,
    run_items_json: Vec<Box<[u8]>>,
}

struct BaseRow {
    key: String,
    model: String,
    runtime: Option<String>,
    effort: Option<String>,
    process: Option<(String, Option<String>)>,
    observed: Option<BaseColumn>,
    benchmarks: Vec<BaseColumn>,
    runtime_label: Option<String>,
    traced: Option<(V, V)>,
}

struct Judgment {
    ranked: bool,
    rank: Option<usize>,
    score: Option<f64>,
    verdict: &'static str,
    verdict_label: &'static str,
    why: String,
}

#[derive(Clone, Copy)]
enum RowSourceState<'a> {
    Unreadable,
    Value(&'a V),
}

struct JudgedRowRef<'a> {
    base: &'a BaseRow,
    label: Option<&'a V>,
    in_catalog: bool,
    n_observed: u64,
    n_benchmark: u64,
    basis: Option<&'static str>,
    benchmark: Option<&'a str>,
    ranked: bool,
    rank: Option<usize>,
    verdict: &'static str,
    verdict_label: &'static str,
    why: String,
    observed: Option<Judgment>,
    benchmarks: Vec<Judgment>,
    source_health: Option<(RowSourceState<'a>, &'a V, &'a V)>,
}

#[allow(clippy::too_many_arguments)]
fn compose_column(
    buckets: &[&BucketRef<'_>],
    source: &'static str,
    benchmark: Option<&str>,
    task: &V,
    catalog: &V,
    model_labels: &HashMap<&str, &V>,
    filter: &ScoreboardFilter,
    known_models: &HashSet<&str>,
    known_types: &HashSet<&str>,
    norm: &mut CatalogNorm<'_>,
) -> Result<(BaseColumn, bool), Decline> {
    let valid_reviews = collect_valid_reviews(buckets, filter, known_models, known_types, norm)?;
    let used_review = !valid_reviews.is_empty();
    let total_n: usize = buckets.iter().map(|b| b.agg.n as usize).sum();
    let total_imported: usize = buckets.iter().map(|b| b.agg.imported as usize).sum();
    let decisive_reviews = valid_reviews
        .iter()
        .filter(|vr| vr.rev.verdict != "cannot-verify")
        .count();
    let task_measures = task["measures"].as_array().ok_or(Decline::Stale)?;
    let catalog_measures = catalog["measures"].as_array().ok_or(Decline::Stale)?;
    let values = compute_measures(
        buckets,
        total_n,
        s(&task["unit"]),
        task_measures,
        catalog_measures,
        &valid_reviews,
    )
    .ok_or(Decline::Stale)?;
    let values_obj = values.as_object().ok_or(Decline::Stale)?;
    let preliminary = values_obj.values().any(|v| v["preliminary"] == true);
    let mut judge_measures = HashMap::with_capacity(values_obj.len());
    let mut view_measures = HashMap::with_capacity(values_obj.len());
    for (k, v) in values_obj {
        judge_measures.insert(
            k.clone(),
            JudgeMeasure {
                value: number(&v["value"]),
                n: number(&v["n"]),
                of: number(&v["of"]),
                per: number(&v["per"]),
                preliminary: v["preliminary"] == true,
            },
        );
        view_measures.insert(
            k.clone(),
            serde_json::from_value::<MeasureIn>(native_input(v)).ok(),
        );
    }
    let mut mw = Writer::with_capacity(1024);
    mw.value(&values);
    let (m_full, m_ident) = mw.finish();
    let measures_identity_json = (m_ident != m_full).then(|| m_ident.into_boxed_slice());
    let measures_json = m_full.into_boxed_slice();
    drop(values);

    let mut all_flags: Vec<&BucketFlag> = buckets.iter().flat_map(|b| b.agg.flags.iter()).collect();
    all_flags.sort_by(|a, b| {
        newest_cmp(a.ended_epoch, &a.run_id, b.ended_epoch, &b.run_id)
            .then_with(|| a.flag_idx.cmp(&b.flag_idx))
    });
    let flags_json = flags_bytes(&all_flags);

    let mut recent_runs: Vec<(&BucketRunSummary, &str, Option<&str>)> = buckets
        .iter()
        .flat_map(|b| {
            b.agg
                .recent_runs
                .iter()
                .map(|r| (r, b.norm_model.as_str(), b.norm_effort.as_deref()))
        })
        .collect();
    recent_runs.sort_by(|a, b| newest_cmp(a.0.ended_epoch, &a.0.id, b.0.ended_epoch, &b.0.id));
    let first_run_id = recent_runs
        .first()
        .map(|(r, _, _)| r.id.clone())
        .unwrap_or_default();
    let mut run_ended_ats = Vec::with_capacity(recent_runs.len().min(20));
    let mut run_items_json = Vec::with_capacity(recent_runs.len().min(20));
    for (r, m, e) in recent_runs.into_iter().take(20) {
        run_ended_ats.push(r.ended_at.clone());
        run_items_json.push(summary_bytes(r, m, e, model_labels));
    }

    let benchmark_label = match benchmark {
        None => V::Null,
        Some(id) => array(&catalog["benchmarks"])
            .iter()
            .find(|b| b["id"].as_str() == Some(id))
            .map(|b| b["label"].clone())
            .unwrap_or_else(|| json!(id)),
    };

    let col = BaseColumn {
        source,
        benchmark: benchmark.map(str::to_owned),
        benchmark_label,
        n: total_n,
        imported: total_imported,
        reviews: decisive_reviews,
        preliminary,
        first_run_id,
        run_ended_ats,
        judge_measures,
        view_measures,
        measures_json,
        measures_identity_json,
        flags_json,
        run_items_json,
    };
    Ok((col, used_review))
}

fn below(column: &BaseColumn, min: f64) -> Option<String> {
    let n = column.n as f64;
    if n < min {
        Some(format!("too little data (n = {})", view::string(n)?))
    } else if column.source == "observed" && column.reviews == 0 {
        Some(format!("no blind review yet (n = {})", view::string(n)?))
    } else {
        None
    }
}

fn reviewed(c: &BaseColumn) -> f64 {
    if let Some(quality) = c.judge_measures.get("quality") {
        quality.per.unwrap_or(0.0)
    } else {
        c.reviews as f64
    }
}

fn review_bar(c: &BaseColumn, min: f64) -> bool {
    c.source == "observed"
        && c.judge_measures
            .get("cheating")
            .and_then(|m| m.value)
            .is_none_or(|v| v < 0.2)
        && reviewed(c) < min
}

struct Mark<'a> {
    def: &'a V,
    weight: f64,
    mark: f64,
    measure: JudgeMeasure,
}

struct Scored<'a> {
    at: usize,
    score: f64,
    coverage: f64,
    marks: Vec<Mark<'a>>,
}

fn judge(
    columns: &[&BaseColumn],
    usage: &V,
    task: &V,
    catalog: &V,
    ctx: &ClockCtx<'_>,
) -> Option<Vec<Judgment>> {
    let min = number(&catalog["minRuns"])?;
    view::string(min)?;
    for column in columns {
        view::string(column.n as f64)?;
    }
    let defs = catalog["measures"].as_array()?;
    let weighted: Vec<(&V, f64)> = array(&task["measures"])
        .iter()
        .filter_map(|id| {
            let def = defs.iter().find(|d| d["id"] == *id)?;
            let weight = number(&usage["weights"][s(id)])?;
            (weight > 0.0).then_some((def, weight))
        })
        .collect();
    let total: f64 = weighted.iter().map(|(_, w)| w).fold(0.0, |a, b| a + b);
    let eligible: Vec<(usize, &BaseColumn)> = columns
        .iter()
        .copied()
        .enumerate()
        .filter(|(_, c)| below(c, min).is_none() && !review_bar(c, min))
        .collect();
    let mut best: HashMap<&str, f64> = HashMap::new();
    for &(def, _) in &weighted {
        let def_id = s(&def["id"]);
        let known: Vec<f64> = eligible
            .iter()
            .filter_map(|(_, c)| c.judge_measures.get(def_id).and_then(|m| m.value))
            .collect();
        if let Some(value) = if def["better"] == "lower" {
            known.into_iter().reduce(f64::min)
        } else {
            known.into_iter().reduce(f64::max)
        } {
            best.insert(def_id, value);
        }
    }
    let mut scored: Vec<Scored<'_>> = Vec::new();
    for (at, c) in eligible {
        let mut marks = Vec::new();
        for &(def, weight) in &weighted {
            let def_id = s(&def["id"]);
            let Some(&measure) = c.judge_measures.get(def_id) else {
                continue;
            };
            let Some(value) = measure.value else {
                continue;
            };
            let best_val = best.get(def_id).copied().unwrap_or(0.0);
            let mark = if def["unit"] == "share" {
                let clamped = value.clamp(0.0, 1.0);
                if def["better"] == "higher" {
                    clamped
                } else {
                    1.0 - clamped
                }
            } else if def["better"] == "lower" {
                if value == 0.0 { 1.0 } else { best_val / value }
            } else if best_val == 0.0 {
                1.0
            } else {
                value / best_val
            };
            marks.push(Mark {
                def,
                weight,
                mark,
                measure,
            });
        }
        let known: f64 = marks.iter().map(|m| m.weight).sum();
        if known > 0.0 {
            scored.push(Scored {
                at,
                coverage: known / total,
                score: marks
                    .iter()
                    .map(|m| m.mark * m.weight)
                    .fold(0.0, |a, b| a + b)
                    / known,
                marks,
            });
        }
    }
    scored.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| columns[b.at].n.cmp(&columns[a.at].n))
            .then_with(|| ctx.compare(&columns[a.at].first_run_id, &columns[b.at].first_run_id))
    });
    let top = scored.first().map(|e| e.score).unwrap_or(0.0);
    let mut out = Vec::with_capacity(columns.len());
    for &c in columns {
        let why = if let Some(why) = below(c, min) {
            why
        } else if review_bar(c, min) {
            format!(
                "too few blind reviews yet ({} of {} needed, n = {})",
                view::string(reviewed(c))?,
                view::string(min)?,
                view::string(c.n as f64)?
            )
        } else {
            format!(
                "None of this use's measures is known yet (n = {}).",
                view::string(c.n as f64)?
            )
        };
        out.push(Judgment {
            ranked: false,
            rank: None,
            score: None,
            verdict: "not-enough-data",
            verdict_label: "Not enough data yet",
            why,
        });
    }
    for (position, e) in scored.iter().enumerate() {
        let col = columns[e.at];
        let n = view::string(col.n as f64)?;
        let cheating = e.marks.iter().find(|m| m.def["id"] == "cheating");
        let weakest = e.marks.iter().min_by(|a, b| a.mark.total_cmp(&b.mark))?;
        let heavy = e
            .marks
            .iter()
            .filter(|m| m.def["unit"] == "share" && m.weight >= 3.0 && m.mark < 0.5)
            .min_by(|a, b| a.mark.total_cmp(&b.mark));
        let (verdict, mut why) =
            if let Some(m) = cheating.filter(|m| m.measure.value.is_some_and(|v| v >= 0.2)) {
                (
                    "avoid",
                    format!(
                        "Flagged for cheating in {} of {} runs (n = {n}).",
                        view::string(m.measure.of?)?,
                        view::string(m.measure.per?)?
                    ),
                )
            } else if let Some(m) = heavy {
                (
                    "avoid",
                    format!(
                        "{} is {}% (n = {}).",
                        s(&m.def["label"]),
                        view::round_word(m.measure.value.unwrap_or(0.0) * 100.0)?,
                        view::string(m.measure.n?)?
                    ),
                )
            } else if e.score < 0.6 {
                (
                    "avoid",
                    format!(
                        "Scores {} against {} for the best row, weakest on {} (n = {n}).",
                        view::string(view::precision(e.score, 2)?)?,
                        view::string(view::precision(top, 2)?)?,
                        s(&weakest.def["label"])
                    ),
                )
            } else if scored.len() < 2 {
                (
                    "fine",
                    format!("The only ranked row here, so nothing to compare it with (n = {n})."),
                )
            } else if e.coverage < 0.5 {
                (
                    "fine",
                    format!("Too few measures known to recommend it (n = {n})."),
                )
            } else if e.score >= 0.8 && e.score >= top - 0.05 {
                let praised = e
                    .marks
                    .iter()
                    .filter(|m| m.def["better"] == "higher" || m.def["unit"] != "share")
                    .min_by(|a, b| (b.mark * b.weight).total_cmp(&(a.mark * a.weight)));
                let clean = if cheating.is_some_and(|m| m.measure.value == Some(0.0)) {
                    ", with no cheating flags"
                } else {
                    ""
                };
                (
                    "recommended",
                    format!(
                        "{}{clean} (n = {n}).",
                        praised
                            .map(|m| format!("Strongest on {}", s(&m.def["label"])))
                            .unwrap_or_else(|| "Top marks".to_owned())
                    ),
                )
            } else {
                (
                    "fine",
                    format!(
                        "Behind the top row, weakest on {} (n = {n}).",
                        s(&weakest.def["label"])
                    ),
                )
            };
        if e.marks.iter().any(|m| m.measure.preliminary) {
            why.push_str(" Preliminary.");
        }
        out[e.at] = Judgment {
            ranked: true,
            rank: Some(position + 1),
            score: Some(view::precision(e.score, 3)?),
            verdict,
            verdict_label: verdict_label(verdict),
            why,
        };
    }
    Some(out)
}

#[allow(clippy::too_many_arguments)]
fn base_rows(
    task: &V,
    entries: &[BucketRef<'_>],
    catalog: &V,
    model_labels: &HashMap<&str, &V>,
    filter: &ScoreboardFilter,
    known_models: &HashSet<&str>,
    known_types: &HashSet<&str>,
    norm: &mut CatalogNorm<'_>,
    read: &ScoreboardRead,
    review_source: &Option<(V, V)>,
    now: i64,
    ctx: &ClockCtx<'_>,
) -> Result<Vec<BaseRow>, Decline> {
    let by_process = task["byProcess"] == true;
    struct Group<'a> {
        key: String,
        earliest_cursor: (u64, &'a str),
        model: String,
        runtime: Option<String>,
        effort: Option<String>,
        process: Option<(String, Option<String>)>,
        buckets: Vec<&'a BucketRef<'a>>,
    }
    let mut groups: Vec<Group<'_>> = Vec::new();
    let mut group_idx: HashMap<String, usize> = HashMap::new();
    for b in entries {
        if b.norm_model.is_empty() {
            continue;
        }
        let harness = b.key.harness.as_str();
        let effort = b.norm_effort.as_deref().unwrap_or("");
        let key = row_key(
            &b.norm_model,
            harness,
            effort,
            by_process,
            &b.key.proc_id,
            &b.key.proc_ver,
        );
        let cand_cursor = (b.agg.min_cursor.0, b.agg.min_cursor.1.as_str());
        let make_proc = |b: &BucketRef<'_>| {
            if by_process && !b.key.proc_id.is_empty() {
                Some((
                    b.key.proc_id.clone(),
                    (!b.key.proc_ver.is_empty()).then(|| b.key.proc_ver.clone()),
                ))
            } else {
                None
            }
        };
        let pos = match group_idx.get(&key) {
            Some(&p) => {
                if cand_cursor < groups[p].earliest_cursor {
                    groups[p].earliest_cursor = cand_cursor;
                    groups[p].model = b.norm_model.clone();
                    groups[p].runtime = (!b.key.harness.is_empty()).then(|| b.key.harness.clone());
                    groups[p].effort = b.norm_effort.clone();
                    groups[p].process = make_proc(b);
                }
                p
            }
            None => {
                let p = groups.len();
                group_idx.insert(key.clone(), p);
                groups.push(Group {
                    key,
                    earliest_cursor: cand_cursor,
                    model: b.norm_model.clone(),
                    runtime: (!b.key.harness.is_empty()).then(|| b.key.harness.clone()),
                    effort: b.norm_effort.clone(),
                    process: make_proc(b),
                    buckets: Vec::new(),
                });
                p
            }
        };
        groups[pos].buckets.push(b);
    }

    let mut out = Vec::with_capacity(groups.len());
    for g in groups {
        let observed_buckets: Vec<&BucketRef<'_>> = g
            .buckets
            .iter()
            .copied()
            .filter(|b| !b.key.source_benchmark)
            .collect();
        let mut bench_map: HashMap<&str, Vec<&BucketRef<'_>>> = HashMap::new();
        for &b in &g.buckets {
            if b.key.source_benchmark {
                bench_map
                    .entry(b.key.benchmark.as_str())
                    .or_default()
                    .push(b);
            }
        }
        let mut bench_ids: Vec<&str> = bench_map.keys().copied().collect();
        bench_ids.sort_by(|a, b| ctx.compare(a, b));
        let mut used_review = false;
        let mut benchmarks = Vec::with_capacity(bench_ids.len());
        for id in bench_ids {
            let bench_opt = (!id.is_empty()).then_some(id);
            let col_buckets = bench_map.get(id).map(Vec::as_slice).unwrap_or(&[]);
            let (col, col_rev) = compose_column(
                col_buckets,
                "benchmark",
                bench_opt,
                task,
                catalog,
                model_labels,
                filter,
                known_models,
                known_types,
                norm,
            )?;
            used_review |= col_rev;
            benchmarks.push(col);
        }
        let observed = if observed_buckets.is_empty() {
            None
        } else {
            let (col, col_rev) = compose_column(
                &observed_buckets,
                "observed",
                None,
                task,
                catalog,
                model_labels,
                filter,
                known_models,
                known_types,
                norm,
            )?;
            used_review |= col_rev;
            Some(col)
        };
        let runtime_label = group_surface(g.buckets.iter().map(|b| b.key));
        let mut row_problem_matched = false;
        let mut row_problem_earliest: Option<i64> = None;
        for &b in &g.buckets {
            if read.problem_trace.bucket_matched.contains(b.key) {
                row_problem_matched = true;
                if let Some(Some(s)) = read.problem_trace.bucket_earliest_since.get(b.key)
                    && row_problem_earliest.is_none_or(|prev| *s < prev)
                {
                    row_problem_earliest = Some(*s);
                }
            }
        }
        let traced = if row_problem_matched {
            Some((
                ctx.iso(row_problem_earliest).ok_or(Decline::Stale)?,
                age(now, row_problem_earliest),
            ))
        } else if used_review {
            review_source.clone()
        } else {
            None
        };
        out.push(BaseRow {
            key: g.key,
            model: g.model,
            runtime: g.runtime,
            effort: g.effort,
            process: g.process,
            observed,
            benchmarks,
            runtime_label,
            traced,
        });
    }
    Ok(out)
}

fn judged_rows<'a>(
    base: &'a [BaseRow],
    task: &V,
    usage: &V,
    catalog: &'a V,
    model_labels: &HashMap<&str, &'a V>,
    catalog_health: &'a Option<(V, V, V)>,
    ctx: &ClockCtx<'_>,
) -> Option<Vec<JudgedRowRef<'a>>> {
    let observed_cols: Vec<&BaseColumn> = base.iter().filter_map(|r| r.observed.as_ref()).collect();
    let mut observed_out: Vec<Option<Judgment>> = judge(&observed_cols, usage, task, catalog, ctx)?
        .into_iter()
        .map(Some)
        .collect();
    let mut oi = 0usize;

    let mut ids: Vec<Option<&str>> = Vec::new();
    for row in base {
        for c in &row.benchmarks {
            let id = c.benchmark.as_deref();
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    let mut bench_judgments: Vec<Vec<Option<Judgment>>> = base
        .iter()
        .map(|row| (0..row.benchmarks.len()).map(|_| None).collect())
        .collect();
    for id in ids {
        let mut columns: Vec<&BaseColumn> = Vec::new();
        let mut positions: Vec<(usize, usize)> = Vec::new();
        for (ri, row) in base.iter().enumerate() {
            for (ci, c) in row.benchmarks.iter().enumerate() {
                if c.benchmark.as_deref() == id {
                    columns.push(c);
                    positions.push((ri, ci));
                }
            }
        }
        for ((ri, ci), out) in positions
            .into_iter()
            .zip(judge(&columns, usage, task, catalog, ctx)?)
        {
            bench_judgments[ri][ci] = Some(out);
        }
    }

    let mut rows = Vec::with_capacity(base.len());
    for (ri, row) in base.iter().enumerate() {
        let obs_judgment = if row.observed.is_some() {
            let j = observed_out.get_mut(oi)?.take()?;
            oi += 1;
            Some(j)
        } else {
            None
        };
        let mut bench_js = Vec::with_capacity(row.benchmarks.len());
        for slot in &mut bench_judgments[ri] {
            bench_js.push(slot.take()?);
        }

        let headline_idx: Option<Option<usize>> = if obs_judgment.as_ref().is_some_and(|j| j.ranked)
        {
            Some(None)
        } else {
            bench_js.iter().position(|j| j.ranked).map(Some)
        };
        let mut choices: Vec<(Option<usize>, usize)> = Vec::with_capacity(1 + row.benchmarks.len());
        if let Some(col) = &row.observed {
            choices.push((None, col.n));
        }
        for (ci, col) in row.benchmarks.iter().enumerate() {
            choices.push((Some(ci), col.n));
        }
        choices.sort_by_key(|a| std::cmp::Reverse(a.1));
        let shown_idx = headline_idx.or_else(|| choices.first().map(|(idx, _)| *idx))?;
        let (shown_j, headline_col_and_j) = {
            let shown_j = match shown_idx {
                None => obs_judgment.as_ref()?,
                Some(ci) => bench_js.get(ci)?,
            };
            let hl = match headline_idx {
                None => None,
                Some(None) => Some((row.observed.as_ref()?, obs_judgment.as_ref()?)),
                Some(Some(ci)) => Some((row.benchmarks.get(ci)?, bench_js.get(ci)?)),
            };
            (shown_j, hl)
        };

        let why = if let Some((hcol, _)) = headline_col_and_j
            && hcol.source == "benchmark"
        {
            format!(
                "In the benchmark {}: {}",
                hcol.benchmark_label.as_str().unwrap_or("with no id"),
                shown_j.why
            )
        } else {
            shown_j.why.clone()
        };
        let basis = headline_col_and_j.map(|(hcol, _)| hcol.source);
        let benchmark = headline_col_and_j.and_then(|(hcol, _)| hcol.benchmark.as_deref());
        let ranked = headline_col_and_j.is_some();
        let rank = headline_col_and_j.and_then(|(_, hj)| hj.rank);
        let verdict = shown_j.verdict;
        let verdict_label = shown_j.verdict_label;
        let n_observed = row.observed.as_ref().map_or(0, |c| c.n as u64);
        let n_benchmark: u64 = row.benchmarks.iter().map(|c| c.n as u64).sum();
        let label = model_labels.get(row.model.as_str()).copied();
        let in_catalog = label.is_some();
        let source_health = if let Some((as_of, age_seconds)) = &row.traced {
            Some((RowSourceState::Unreadable, as_of, age_seconds))
        } else if ranked && let Some((state, as_of, age_seconds)) = catalog_health {
            Some((RowSourceState::Value(state), as_of, age_seconds))
        } else {
            None
        };

        rows.push(JudgedRowRef {
            base: row,
            label,
            in_catalog,
            n_observed,
            n_benchmark,
            basis,
            benchmark,
            ranked,
            rank,
            verdict,
            verdict_label,
            why,
            observed: obs_judgment,
            benchmarks: bench_js,
            source_health,
        });
    }
    let order = |r: &JudgedRowRef<'_>| match r.basis {
        Some("observed") => 0,
        Some("benchmark") => 1,
        _ => 2,
    };
    rows.sort_by(|a, b| {
        order(a)
            .cmp(&order(b))
            .then_with(|| a.rank.unwrap_or(0).cmp(&b.rank.unwrap_or(0)))
            .then_with(|| (b.n_observed + b.n_benchmark).cmp(&(a.n_observed + a.n_benchmark)))
            .then_with(|| ctx.compare(&a.base.key, &b.base.key))
    });
    Some(rows)
}

fn write_column(w: &mut JsonStream, col: &BaseColumn, judgment: &Judgment) {
    let mut obj = w.object();
    obj.member("source", |w| w.string(col.source));
    obj.member("benchmark", |w| w.opt_str(col.benchmark.as_deref()));
    obj.member("benchmarkLabel", |w| w.value(&col.benchmark_label));
    obj.member("n", |w| w.usize_val(col.n));
    obj.member("imported", |w| w.usize_val(col.imported));
    obj.member("reviews", |w| w.usize_val(col.reviews));
    obj.member("ranked", |w| w.bool_val(judgment.ranked));
    obj.member("rank", |w| match judgment.rank {
        Some(rank) => w.usize_val(rank),
        None => w.raw(b"null"),
    });
    obj.member("score", |w| w.f64_opt(judgment.score));
    obj.member("verdict", |w| w.string(judgment.verdict));
    obj.member("verdictLabel", |w| w.string(judgment.verdict_label));
    obj.member("why", |w| w.string(&judgment.why));
    obj.member("preliminary", |w| w.bool_val(col.preliminary));
    obj.member("measures", |w| {
        let ident = col
            .measures_identity_json
            .as_deref()
            .unwrap_or(&col.measures_json);
        w.preformatted(&col.measures_json, ident);
    });
    obj.member("flags", |w| {
        w.preformatted(&col.flags_json, &col.flags_json);
    });
    obj.member("runs", |w| {
        w.raw(b"[");
        let cap = if judgment.ranked {
            5
        } else {
            col.run_items_json.len()
        };
        for (i, item) in col.run_items_json.iter().take(cap).enumerate() {
            if i > 0 {
                w.raw(b",");
            }
            w.preformatted(item, item);
        }
        w.raw(b"]");
    });
    obj.end();
}

fn write_row(w: &mut JsonStream, row: &JudgedRowRef<'_>) {
    let mut obj = w.object();
    obj.member("key", |w| w.string(&row.base.key));
    obj.member("model", |w| w.string(&row.base.model));
    obj.member("label", |w| match row.label {
        Some(label) => w.value(label),
        None => w.string(&row.base.model),
    });
    obj.member("inCatalog", |w| w.bool_val(row.in_catalog));
    obj.member("runtime", |w| w.opt_str(row.base.runtime.as_deref()));
    obj.member("effort", |w| w.opt_str(row.base.effort.as_deref()));
    obj.member("process", |w| match &row.base.process {
        Some((id, ver)) => {
            let mut proc_obj = w.object();
            proc_obj.member("id", |w| w.string(id));
            proc_obj.member("version", |w| w.opt_str(ver.as_deref()));
            proc_obj.end();
        }
        None => w.raw(b"null"),
    });
    obj.member("n", |w| {
        let mut counts = w.object();
        counts.member("observed", |w| w.u64_val(row.n_observed));
        counts.member("benchmark", |w| w.u64_val(row.n_benchmark));
        counts.end();
    });
    obj.member("basis", |w| w.opt_str(row.basis));
    obj.member("benchmark", |w| w.opt_str(row.benchmark));
    obj.member("ranked", |w| w.bool_val(row.ranked));
    obj.member("rank", |w| match row.rank {
        Some(rank) => w.usize_val(rank),
        None => w.raw(b"null"),
    });
    obj.member("verdict", |w| w.string(row.verdict));
    obj.member("verdictLabel", |w| w.string(row.verdict_label));
    obj.member("why", |w| w.string(&row.why));
    obj.member("observed", |w| match (&row.base.observed, &row.observed) {
        (Some(col), Some(j)) => write_column(w, col, j),
        _ => w.raw(b"null"),
    });
    obj.member("benchmarks", |w| {
        w.raw(b"[");
        for (i, (col, j)) in row.base.benchmarks.iter().zip(&row.benchmarks).enumerate() {
            if i > 0 {
                w.raw(b",");
            }
            write_column(w, col, j);
        }
        w.raw(b"]");
    });
    if let Some(surface) = &row.base.runtime_label {
        obj.member("runtimeLabel", |w| w.string(surface));
    }
    if let Some((state, as_of, age_seconds)) = &row.source_health {
        obj.member("sourceState", |w| match state {
            RowSourceState::Unreadable => w.string("unreadable"),
            RowSourceState::Value(v) => w.value(v),
        });
        obj.member("asOf", |w| w.value(as_of));
        obj.member("ageSeconds", |w| w.value(age_seconds));
    }
    obj.end();
}

fn column_in(col: &BaseColumn, judgment: &Judgment) -> Result<ColumnIn, Decline> {
    let mut measures = HashMap::with_capacity(col.view_measures.len());
    for (k, opt_m) in &col.view_measures {
        let m = opt_m.clone().ok_or(Decline::Stale)?;
        measures.insert(k.clone(), m);
    }
    let cap = if judgment.ranked {
        5
    } else {
        col.run_ended_ats.len()
    };
    let runs = col
        .run_ended_ats
        .iter()
        .take(cap)
        .map(|ended_at| ColumnRunIn {
            ended_at: Some(ended_at.clone()),
        })
        .collect();
    Ok(ColumnIn {
        n: i64::try_from(col.n).map_err(|_| Decline::Stale)?,
        reviews: i64::try_from(col.reviews).map_err(|_| Decline::Stale)?,
        ranked: judgment.ranked,
        why: judgment.why.clone(),
        measures,
        runs,
    })
}

fn row_in(row: &JudgedRowRef<'_>) -> Result<RowIn, Decline> {
    let label = match row.label {
        Some(v) => v.as_str().ok_or(Decline::Stale)?.to_owned(),
        None => row.base.model.clone(),
    };
    let observed = match (&row.base.observed, &row.observed) {
        (Some(col), Some(j)) => Some(column_in(col, j)?),
        (None, None) => None,
        _ => return Err(Decline::Stale),
    };
    let mut benchmarks = Vec::with_capacity(row.base.benchmarks.len());
    for (col, j) in row.base.benchmarks.iter().zip(&row.benchmarks) {
        benchmarks.push(column_in(col, j)?);
    }
    let (source_state, as_of, age_seconds) = match &row.source_health {
        Some((state, as_of, age_seconds)) => (
            match state {
                RowSourceState::Unreadable => Some("unreadable".to_owned()),
                RowSourceState::Value(v) => {
                    serde_json::from_value::<Option<String>>(native_input(v))
                        .map_err(|_| Decline::Stale)?
                }
            },
            serde_json::from_value::<Option<String>>(native_input(as_of))
                .map_err(|_| Decline::Stale)?,
            serde_json::from_value::<Option<i64>>(native_input(age_seconds))
                .map_err(|_| Decline::Stale)?,
        ),
        None => (None, None, None),
    };
    Ok(RowIn {
        model: row.base.model.clone(),
        label,
        runtime: row.base.runtime.clone(),
        runtime_label: row.base.runtime_label.clone(),
        effort: row.base.effort.clone(),
        process: row.base.process.as_ref().map(|(id, version)| ProcessIn {
            id: id.clone(),
            version: version.clone(),
        }),
        n: CountsIn {
            observed: i64::try_from(row.n_observed).map_err(|_| Decline::Stale)?,
            benchmark: i64::try_from(row.n_benchmark).map_err(|_| Decline::Stale)?,
        },
        basis: row.basis.map(str::to_owned),
        ranked: row.ranked,
        rank: row
            .rank
            .map(|r| i64::try_from(r).map_err(|_| Decline::Stale))
            .transpose()?,
        verdict: row.verdict.to_owned(),
        why: row.why.clone(),
        observed,
        benchmarks,
        source_state,
        as_of,
        age_seconds,
    })
}

fn problem_list(problems: &[V]) -> String {
    let mut v: Vec<_> = problems
        .iter()
        .take(5)
        .map(|p| {
            format!(
                "{} ({})",
                s(&p["file"])
                    .strip_prefix("writers/")
                    .unwrap_or(s(&p["file"])),
                s(&p["reason"])
            )
        })
        .collect();
    if problems.len() > 5 {
        v.push(format!("and {} more", problems.len() - 5));
    }
    v.join(", ")
}

fn source_base(id: &str, label: &str, at: Option<i64>, now: i64, ctx: &ClockCtx<'_>) -> Option<V> {
    Some(json!({
        "id": id,
        "label": label,
        "asOf": ctx.iso(at)?,
        "ageSeconds": age(now, at),
        "staleAfterSeconds": 180,
    }))
}

fn source_finish(mut base: V, state: &str, detail: String) -> V {
    base["state"] = json!(state);
    base["detail"] = json!(detail);
    base
}

fn counted(counts: &[(String, usize)], ctx: &ClockCtx<'_>) -> String {
    let mut counts = counts.to_vec();
    counts.sort_by(|a, b| ctx.compare(&a.0, &b.0));
    counts
        .iter()
        .take(8)
        .map(|(s, n)| format!("{s} ({})", plural(*n, "run")))
        .collect::<Vec<_>>()
        .join(", ")
}

fn catalog_verdict_health(catalog: &V, now: i64, ctx: &ClockCtx<'_>) -> Option<(V, V, V)> {
    if catalog["state"] == "error" {
        let failed = ctx.epoch(&catalog["failedSince"]).ok().flatten();
        let scanned = ctx.epoch(&catalog["scannedAt"]).ok().flatten();
        let at = failed.or(scanned);
        return Some((json!("error"), ctx.iso(at)?, age(now, at)));
    }
    if catalog["state"] != "ok" {
        return None;
    }
    let at = array(&catalog["problems"])
        .iter()
        .filter_map(|problem| ctx.epoch(&problem["since"]).ok().flatten())
        .min()?;
    Some((json!("unreadable"), ctx.iso(Some(at))?, age(now, Some(at))))
}

#[allow(clippy::too_many_arguments)]
fn runs_source(
    root: &str,
    runs_state: &str,
    total_runs: usize,
    total_bench: usize,
    writers_count: usize,
    unscored_no_model_or_type: usize,
    ignored_reviews: usize,
    unknown_outcomes: &[(String, usize)],
    negative_quota: &[(u64, u32, String)],
    problems: &[V],
    now: i64,
    ctx: &ClockCtx<'_>,
) -> Option<V> {
    let at = Some(now);
    let base = source_base("scoreboard-runs", "Agent runs", at, now, ctx)?;
    if runs_state == "disabled" {
        return Some(source_finish(
            base,
            "missing",
            "The run history store is disabled.".into(),
        ));
    }
    let at = at?;
    if runs_state == "missing" {
        return Some(source_finish(
            base,
            "missing",
            format!("No agent reports folder at {root}."),
        ));
    }
    if runs_state == "error" {
        return Some(source_finish(
            base,
            "error",
            "The agent reports folder could not be listed.".into(),
        ));
    }
    if number(&base["ageSeconds"])? > 180.0 {
        return Some(source_finish(
            base,
            "stale",
            format!(
                "The agent reports folder has not answered since {}.",
                ctx.clock(at)?
            ),
        ));
    }
    let mut parts = vec![format!(
        "{} from {} read {} ({} observed, {total_bench} benchmark).",
        plural(total_runs, "run"),
        plural(writers_count, "writer"),
        ctx.clock(at)?,
        total_runs - total_bench,
    )];
    if unscored_no_model_or_type > 0 {
        parts.push(format!(
            "{} with no model or task type not scored.",
            plural(unscored_no_model_or_type, "run")
        ));
    }
    if ignored_reviews > 0 {
        parts.push(format!(
            "{} ignored: not a review run, no earlier known run, or its own run not scored.",
            plural(ignored_reviews, "review")
        ));
    }
    if !unknown_outcomes.is_empty() {
        let sum: usize = unknown_outcomes.iter().map(|(_, n)| *n).sum();
        parts.push(format!(
            "{} with an outcome that is neither done nor a failure, left out of reliability, overclaim and speed and counted as no accepted units: {}.",
            plural(sum, "run"),
            counted(unknown_outcomes, ctx)
        ));
    }
    if !negative_quota.is_empty() {
        parts.push(format!(
            "{} with a negative quota move left out of the quota rates: {}{}.",
            plural(negative_quota.len(), "run"),
            negative_quota
                .iter()
                .take(5)
                .map(|(_, _, id)| id.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            if negative_quota.len() > 5 {
                format!(", and {} more", negative_quota.len() - 5)
            } else {
                String::new()
            }
        ));
    }
    let files: Vec<_> = problems
        .iter()
        .filter(|p| !s(&p["file"]).starts_with("limits/"))
        .cloned()
        .collect();
    if !files.is_empty() {
        let mut since: Option<i64> = None;
        for p in &files {
            let e = ctx.epoch(&p["since"]).ok()?;
            if let Some(m) = e
                && since.is_none_or(|prev| m < prev)
            {
                since = Some(m);
            }
        }
        let since = since?;
        parts.insert(
            0,
            format!(
                "{} unreadable since {}: {}.",
                plural(files.len(), "file"),
                ctx.clock(since)?,
                problem_list(&files)
            ),
        );
    }
    for p in problems
        .iter()
        .filter(|p| s(&p["file"]).starts_with("limits/"))
    {
        parts.push(s(&p["reason"]).to_owned());
    }
    Some(source_finish(
        base,
        if files.is_empty() { "ok" } else { "unreadable" },
        parts.join(" "),
    ))
}

fn catalog_source(
    catalog: &V,
    seed_failures: &[V],
    missing_types: &[(String, usize)],
    missing_models: &[(String, usize)],
    now: i64,
    ctx: &ClockCtx<'_>,
) -> Option<V> {
    let mut source = catalog_source_of(
        catalog,
        seed_failures,
        missing_types,
        missing_models,
        now,
        ctx,
    )?;
    if catalog["partial"] == true {
        source["detail"] = json!(format!(
            "{} The scan is still running; this view is partial.",
            s(&source["detail"])
        ));
    }
    Some(source)
}

fn catalog_source_of(
    catalog: &V,
    seed_failures: &[V],
    missing_types: &[(String, usize)],
    missing_models: &[(String, usize)],
    now: i64,
    ctx: &ClockCtx<'_>,
) -> Option<V> {
    let at = ctx.epoch(&catalog["scannedAt"]).ok()?;
    let base = source_base("scoreboard-catalog", "Scoreboard catalog", at, now, ctx)?;
    let Some(at) = at else {
        return Some(source_finish(
            base,
            "missing",
            "Waiting for the first scan.".into(),
        ));
    };
    if catalog["state"] == "missing" {
        return Some(source_finish(
            base,
            "missing",
            "No catalog folder in the agent reports.".into(),
        ));
    }
    if catalog["state"] == "error" {
        return Some(source_finish(
            base,
            "error",
            "The catalog folder could not be listed.".into(),
        ));
    }
    if number(&base["ageSeconds"])? > 180.0 {
        return Some(source_finish(
            base,
            "stale",
            format!(
                "The catalog folder has not answered since {}.",
                ctx.clock(at)?
            ),
        ));
    }
    let missing = array(&catalog["missingFiles"]);
    let not_added = seed_failures
        .iter()
        .filter(|f| !missing.contains(&f["file"]))
        .map(|f| {
            format!(
                " Could not add new packaged entries to {}: {}.",
                s(&f["file"]),
                s(&f["code"])
            )
        })
        .collect::<String>();
    let problems = array(&catalog["problems"]);
    if !problems.is_empty() {
        let mut since: Option<i64> = None;
        for p in &problems {
            let e = ctx.epoch(&p["since"]).ok()?;
            if let Some(m) = e
                && since.is_none_or(|prev| m < prev)
            {
                since = Some(m);
            }
        }
        let since = since?;
        return Some(source_finish(
            base,
            "unreadable",
            format!(
                "{} unreadable since {}: {}.{not_added}",
                plural(problems.len(), "catalog file"),
                ctx.clock(since)?,
                problem_list(&problems)
            ),
        ));
    }
    if !missing.is_empty() {
        let seeds = seed_failures
            .iter()
            .filter(|f| missing.contains(&f["file"]))
            .map(|f| format!(" Could not seed {}: {}.", s(&f["file"]), s(&f["code"])))
            .collect::<String>();
        return Some(source_finish(
            base,
            "missing",
            format!(
                "Catalog files missing: {}.{seeds}{not_added}",
                missing.iter().map(s).collect::<Vec<_>>().join(", ")
            ),
        ));
    }
    let mut parts = vec![format!("Catalog read {}.", ctx.clock(at)?)];
    if !missing_types.is_empty() {
        parts.push(format!(
            "Task types in runs but not in the catalog, not scored: {}.",
            counted(missing_types, ctx)
        ));
    }
    if !missing_models.is_empty() {
        parts.push(format!(
            "Models in runs but not in the catalog, not scored: {}.",
            counted(missing_models, ctx)
        ));
    }
    Some(source_finish(
        base,
        "ok",
        format!("{}{not_added}", parts.join(" ")),
    ))
}

fn native_input(value: &V) -> V {
    match value {
        V::Number(number) => {
            if let Some(value) = number.as_f64()
                && value.fract() == 0.0
                && value.abs() <= 9_007_199_254_740_991.0
            {
                return json!(value as i64);
            }
            V::Number(number.clone())
        }
        V::Array(items) => V::Array(items.iter().map(native_input).collect()),
        V::Object(object) => V::Object(
            object
                .iter()
                .map(|(key, value)| (key.clone(), native_input(value)))
                .collect(),
        ),
        value => value.clone(),
    }
}

pub(crate) fn compose_encoded(mut input: ComposeInput<'_>) -> Result<ComposedEncoded, Decline> {
    let ctx = ClockCtx::new(input.time_zone, input.now, input.now_clock).ok_or(Decline::Shape)?;
    let problems = build_problems(&input.read, input.pass_problems, input.safe_paths);

    if is_proto_str(input.root)
        || is_proto_str(input.time_zone)
        || input.filter_from.is_some_and(is_proto_str)
        || input.filter_to.is_some_and(is_proto_str)
        || input.filter_task_type.is_some_and(is_proto_str)
        || proto_named(input.catalog)
        || proto_named(&input.read.identity)
        || problems.iter().any(proto_named)
        || input.seed_failures.iter().any(proto_named)
    {
        return Err(Decline::Unsupported);
    }

    let models = input.catalog["models"].as_array().ok_or(Decline::Stale)?;
    let types = input.catalog["taskTypes"]
        .as_array()
        .ok_or(Decline::Stale)?;
    let uses_catalog = input.catalog["uses"].as_array().ok_or(Decline::Stale)?;
    let known_models: HashSet<&str> = models.iter().map(|m| s(&m["model"])).collect();
    let known_types: HashSet<&str> = types.iter().map(|t| s(&t["id"])).collect();
    let mut model_labels: HashMap<&str, &V> = HashMap::with_capacity(models.len());
    for m in models {
        if let Some(id) = m["model"].as_str() {
            model_labels.entry(id).or_insert(&m["label"]);
        }
    }

    let efforts_buf = collect_catalog_efforts(input.catalog);
    let empty_aliases = Map::new();
    let mut norm = CatalogNorm::new(input.catalog, &efforts_buf, &empty_aliases);

    let effective_runs_total = input.read.effective_runs_total;
    let identity = std::mem::replace(&mut input.read.identity, V::Null);

    let (unscored, recent_items, bases, populated_types, src_runs, src_catalog, unreadable) = {
        let (mut no_model, mut no_type, mut unknown_model, mut unknown_type) =
            (0usize, 0usize, 0usize, 0usize);
        let mut missing_types: BTreeMap<String, usize> = BTreeMap::new();
        let mut missing_models: BTreeMap<String, usize> = BTreeMap::new();
        let mut unknown_tally: BTreeMap<String, usize> = BTreeMap::new();
        let mut unknown_outcomes: BTreeMap<String, usize> = BTreeMap::new();
        let mut negative_quota: Vec<(u64, u32, String)> = Vec::new();
        let mut writers: BTreeSet<u32> = BTreeSet::new();
        let mut total_runs = 0usize;
        let mut total_bench = 0usize;
        let mut ignored_reviews = 0usize;
        let mut by_type: HashMap<String, Vec<BucketRef<'_>>> = HashMap::new();
        let mut recent_candidates: Vec<(&BucketRunSummary, String, Option<String>)> = Vec::new();
        let mut unscored_examples: Vec<(&BucketRunSummary, &'static str)> = Vec::new();

        for (bkey, agg) in &input.read.buckets {
            if agg.proto_count > 0 {
                return Err(Decline::Unsupported);
            }
            let raw_model_null = bkey.model_id.is_empty();
            let raw_model_id = bkey.model_id.as_str();
            let kind = bkey.task_type.as_str();
            let (norm_id, norm_effort) = norm.normalize(
                raw_model_id,
                (!bkey.effort.is_empty()).then_some(bkey.effort.as_str()),
            );
            if is_proto_str(&norm_id) || norm_effort.as_deref().is_some_and(is_proto_str) {
                return Err(Decline::Unsupported);
            }

            let bucket_n = agg.n as usize;
            total_runs += bucket_n;
            if bkey.source_benchmark {
                total_bench += bucket_n;
            }
            writers.extend(agg.writers.iter().copied());
            for (word, count) in &agg.unknown_outcomes {
                *unknown_outcomes.entry(word.clone()).or_insert(0) += *count as usize;
            }
            negative_quota.extend(agg.negative_quota_runs.iter().cloned());
            for run in &agg.recent_runs {
                recent_candidates.push((run, norm_id.clone(), norm_effort.clone()));
            }

            if !norm_id.is_empty() && !kind.is_empty() && !known_types.contains(kind) {
                *missing_types.entry(kind.to_owned()).or_insert(0) += bucket_n;
            } else if !norm_id.is_empty()
                && !kind.is_empty()
                && !known_models.contains(norm_id.as_str())
            {
                *missing_models.entry(norm_id.clone()).or_insert(0) += bucket_n;
            }

            let bucket_scored = !raw_model_null
                && !kind.is_empty()
                && !norm_id.is_empty()
                && known_models.contains(norm_id.as_str())
                && known_types.contains(kind);

            for own in &agg.own_review_refs {
                let target_in_filter = own.target_effective
                    && own.target_r.is_some()
                    && own.target_r != Some(own.self_r)
                    && input
                        .filter
                        .from_ms
                        .is_none_or(|f| own.target_cursor_ms.is_some_and(|c| c >= f))
                    && input
                        .filter
                        .to_ms
                        .is_none_or(|t| own.target_cursor_ms.is_some_and(|c| c <= t))
                    && input
                        .filter
                        .source_benchmark
                        .is_none_or(|b| own.target_source_benchmark == Some(b))
                    && input
                        .filter
                        .task_type
                        .as_deref()
                        .is_none_or(|tt| own.target_task_type.as_deref() == Some(tt));
                let valid = bucket_scored
                    && own.self_task_type_is_review
                    && target_in_filter
                    && own
                        .target_ended_epoch
                        .is_some_and(|te| own.self_ended_epoch >= te);
                if !valid {
                    ignored_reviews += 1;
                }
            }

            let reason = if raw_model_null {
                no_model += bucket_n;
                Some("no-model")
            } else if kind.is_empty() {
                no_type += bucket_n;
                Some("no-task-type")
            } else if norm_id.is_empty() || !known_models.contains(norm_id.as_str()) {
                unknown_model += bucket_n;
                *unknown_tally.entry(raw_model_id.to_owned()).or_insert(0) += bucket_n;
                Some("unknown-model")
            } else if !known_types.contains(kind) {
                unknown_type += bucket_n;
                Some("unknown-task-type")
            } else {
                by_type.entry(kind.to_owned()).or_default().push(BucketRef {
                    key: bkey,
                    agg,
                    norm_model: norm_id,
                    norm_effort,
                });
                None
            };
            if let Some(reason) = reason {
                for run in &agg.recent_runs {
                    unscored_examples.push((run, reason));
                }
            }
        }

        negative_quota.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.2.cmp(&b.2)));

        let unreadable = problems
            .iter()
            .filter(|p| {
                let file = s(&p["file"]);
                file.starts_with("writers/")
                    && file.contains("/runs/")
                    && file.ends_with(".json")
                    && !input.read.problem_trace.retained_run_files.contains(file)
            })
            .count();
        let scan_limit = 0usize;

        let missing_types_vec: Vec<(String, usize)> = missing_types.into_iter().collect();
        let missing_models_vec: Vec<(String, usize)> = missing_models.into_iter().collect();
        let mut unknown_counts: Vec<(String, usize)> = unknown_tally.into_iter().collect();
        unknown_counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| ctx.compare(&a.0, &b.0)));

        unscored_examples
            .sort_by(|a, b| newest_cmp(a.0.ended_epoch, &a.0.id, b.0.ended_epoch, &b.0.id));
        let unscored = json!({
            "total": scan_limit + unreadable + no_model + no_type + unknown_model + unknown_type,
            "scanLimit": scan_limit,
            "unreadable": unreadable,
            "noModel": no_model,
            "noTaskType": no_type,
            "unknownModel": unknown_model,
            "unknownTaskType": unknown_type,
            "unknownModels": unknown_counts
                .iter()
                .take(20)
                .map(|(id, n)| json!({"id": id, "runs": n}))
                .collect::<Vec<_>>(),
            "examples": unscored_examples
                .iter()
                .take(10)
                .map(|(run, reason)| json!({
                    "id": run.id,
                    "model": run.model_id,
                    "taskType": run.task_type,
                    "reason": reason,
                    "endedAt": run.ended_at,
                }))
                .collect::<Vec<_>>(),
        });

        let review_source = if input.read.problem_trace.review_source_matched {
            let earliest = input.read.problem_trace.review_source_earliest;
            Some((
                ctx.iso(earliest).ok_or(Decline::Stale)?,
                age(input.now, earliest),
            ))
        } else {
            None
        };

        let populated_types: HashSet<String> = by_type.keys().cloned().collect();
        let mut bases: HashMap<String, Vec<BaseRow>> = HashMap::with_capacity(types.len());
        for task in types {
            let tid = s(&task["id"]);
            let entries = by_type.get(tid).map(Vec::as_slice).unwrap_or(&[]);
            bases.insert(
                tid.to_owned(),
                base_rows(
                    task,
                    entries,
                    input.catalog,
                    &model_labels,
                    input.filter,
                    &known_models,
                    &known_types,
                    &mut norm,
                    &input.read,
                    &review_source,
                    input.now,
                    &ctx,
                )?,
            );
        }

        recent_candidates
            .sort_by(|a, b| newest_cmp(a.0.ended_epoch, &a.0.id, b.0.ended_epoch, &b.0.id));
        let recent_items: Vec<Box<[u8]>> = recent_candidates
            .into_iter()
            .take(20)
            .map(|(r, m, e)| summary_bytes(r, &m, e.as_deref(), &model_labels))
            .collect();

        let unknown_outcomes_vec: Vec<(String, usize)> = unknown_outcomes.into_iter().collect();
        let runs_state = if input.pass_state.is_empty() {
            "ok"
        } else {
            input.pass_state
        };
        let src_runs = runs_source(
            input.root,
            runs_state,
            total_runs,
            total_bench,
            writers.len(),
            no_model + no_type,
            ignored_reviews,
            &unknown_outcomes_vec,
            &negative_quota,
            &problems,
            input.now,
            &ctx,
        )
        .ok_or(Decline::Stale)?;
        let src_catalog = catalog_source(
            input.catalog,
            input.seed_failures,
            &missing_types_vec,
            &missing_models_vec,
            input.now,
            &ctx,
        )
        .ok_or(Decline::Stale)?;

        (
            unscored,
            recent_items,
            bases,
            populated_types,
            src_runs,
            src_catalog,
            unreadable,
        )
    };

    drop(input.read);
    drop(problems);

    let swr_safe = unreadable == 0
        && src_runs["state"] != "unreadable"
        && src_catalog["state"] != "unreadable";
    let generated_at = ctx.iso(Some(input.now)).ok_or(Decline::Stale)?;
    let catalog_health = catalog_verdict_health(input.catalog, input.now, &ctx);

    let catalog_in: CatalogIn = serde_json::from_value(json!({
        "minRuns": native_input(&input.catalog["minRuns"]),
        "models": native_input(&input.catalog["models"]),
        "taskTypes": native_input(&input.catalog["taskTypes"]),
    }))
    .map_err(|_| Decline::Stale)?;
    let sources_in: Vec<SourceIn> =
        serde_json::from_value(json!(
            [native_input(&src_runs), native_input(&src_catalog),]
        ))
        .map_err(|_| Decline::Stale)?;
    let identity_in: Option<IdentityIn> =
        serde_json::from_value(native_input(&identity)).map_err(|_| Decline::Stale)?;

    let mut stream = JsonStream::new();
    let mut root = stream.object();
    root.member("version", |w| w.raw(b"1"));
    root.member("generatedAt", |w| w.value(&generated_at));
    root.member("refresh", |w| w.raw(b"{\"pollSeconds\":60}"));
    root.member("sources", |w| {
        w.raw(b"[");
        w.value(&src_runs);
        w.raw(b",");
        w.value(&src_catalog);
        w.raw(b"]");
    });
    drop(src_runs);
    drop(src_catalog);

    root.member("catalog", |w| {
        let mut cat = w.object();
        cat.member("minRuns", |w| w.value(&input.catalog["minRuns"]));
        cat.member("models", |w| w.value(&input.catalog["models"]));
        cat.member("taskTypes", |w| w.value(&input.catalog["taskTypes"]));
        cat.member("measures", |w| w.value(&input.catalog["measures"]));
        cat.member("uses", |w| w.value(&input.catalog["uses"]));
        cat.member("benchmarks", |w| w.value(&input.catalog["benchmarks"]));
        cat.end();
    });

    let mut uses_in: Vec<UseIn> = Vec::with_capacity(uses_catalog.len());
    let mut uses_err: Option<Decline> = None;
    root.member("uses", |w| {
        w.raw(b"[");
        for (ui, usage) in uses_catalog.iter().enumerate() {
            if uses_err.is_some() {
                break;
            }
            if ui > 0 {
                w.raw(b",");
            }
            let Some(usage_id) = usage["id"].as_str() else {
                uses_err = Some(Decline::Stale);
                break;
            };
            let requested = array(&usage["taskTypes"]);
            let wanted: Vec<&V> = if requested.contains(&json!("*")) {
                types
                    .iter()
                    .filter(|t| populated_types.contains(s(&t["id"])))
                    .collect()
            } else {
                requested
                    .iter()
                    .filter_map(|id| types.iter().find(|t| t["id"] == *id))
                    .collect()
            };
            let mut task_ins: Vec<TaskIn> = Vec::with_capacity(wanted.len());
            let mut uobj = w.object();
            uobj.member("id", |w| w.value(&usage["id"]));
            uobj.member("label", |w| w.value(&usage["label"]));
            uobj.member("description", |w| w.value(&usage["description"]));
            uobj.member("taskTypes", |w| {
                w.raw(b"[");
                for (ti, task) in wanted.iter().enumerate() {
                    if uses_err.is_some() {
                        break;
                    }
                    if ti > 0 {
                        w.raw(b",");
                    }
                    let (Some(tid), Some(tlabel), Some(tunit)) = (
                        task["id"].as_str(),
                        task["label"].as_str(),
                        task["unit"].as_str(),
                    ) else {
                        uses_err = Some(Decline::Stale);
                        break;
                    };
                    let Some(base) = bases.get(tid) else {
                        uses_err = Some(Decline::Stale);
                        break;
                    };
                    let Some(rows) = judged_rows(
                        base,
                        task,
                        usage,
                        input.catalog,
                        &model_labels,
                        &catalog_health,
                        &ctx,
                    ) else {
                        uses_err = Some(Decline::Stale);
                        break;
                    };
                    let mut row_ins: Vec<RowIn> = Vec::with_capacity(rows.len());
                    let mut tobj = w.object();
                    tobj.member("id", |w| w.value(&task["id"]));
                    tobj.member("label", |w| w.value(&task["label"]));
                    tobj.member("description", |w| w.value(&task["description"]));
                    tobj.member("unit", |w| w.value(&task["unit"]));
                    tobj.member("measures", |w| w.value(&task["measures"]));
                    tobj.member("byProcess", |w| w.value(&task["byProcess"]));
                    tobj.member("rows", |w| {
                        w.raw(b"[");
                        for (ri, row) in rows.iter().enumerate() {
                            if ri > 0 {
                                w.raw(b",");
                            }
                            write_row(w, row);
                            if uses_err.is_none() {
                                match row_in(row) {
                                    Ok(r_in) => row_ins.push(r_in),
                                    Err(err) => uses_err = Some(err),
                                }
                            }
                        }
                        w.raw(b"]");
                    });
                    tobj.end();
                    task_ins.push(TaskIn {
                        id: tid.to_owned(),
                        label: tlabel.to_owned(),
                        unit: tunit.to_owned(),
                        rows: row_ins,
                    });
                }
                w.raw(b"]");
            });
            uobj.end();
            uses_in.push(UseIn {
                id: usage_id.to_owned(),
                task_types: task_ins,
            });
        }
        w.raw(b"]");
    });
    if let Some(err) = uses_err {
        return Err(err);
    }
    drop(bases);
    drop(populated_types);

    root.member("recent", |w| {
        w.raw(b"[");
        for (i, item) in recent_items.iter().enumerate() {
            if i > 0 {
                w.raw(b",");
            }
            w.preformatted(item, item);
        }
        w.raw(b"]");
    });
    drop(recent_items);

    root.member("unscored", |w| w.value(&unscored));
    drop(unscored);

    root.member("filters", |w| {
        let mut fobj = w.object();
        fobj.member("from", |w| w.opt_str(input.filter_from));
        fobj.member("to", |w| w.opt_str(input.filter_to));
        fobj.member("source", |w| w.string(input.filter_source));
        fobj.member("taskType", |w| w.opt_str(input.filter_task_type));
        fobj.member("available", |w| w.raw(b"true"));
        fobj.member("taskTypes", |w| {
            w.raw(b"[");
            for (i, row) in types.iter().enumerate() {
                if i > 0 {
                    w.raw(b",");
                }
                let mut item = w.object();
                item.member("id", |w| w.value(&row["id"]));
                item.member("label", |w| w.value(&row["label"]));
                item.end();
            }
            w.raw(b"]");
        });
        fobj.end();
    });

    root.member("identity", |w| w.value(&identity));
    drop(identity);

    root.member("history", |w| {
        let mut hobj = w.object();
        hobj.member("store", |w| w.string("on"));
        hobj.member("runs", |w| w.u64_val(effective_runs_total));
        hobj.member("importing", |w| w.bool_val(input.importing));
        hobj.end();
    });

    let typed = ViewIn {
        catalog: catalog_in,
        uses: uses_in,
        sources: sources_in,
        identity: identity_in,
    };
    if let Ok(by_model) = aac_status::scoreboard::by_model(&typed) {
        let by_model_val = serde_json::to_value(by_model).map_err(|_| Decline::Stale)?;
        root.member("byModel", |w| w.value(&by_model_val));
        drop(by_model_val);
        if let Ok(groups) = aac_status::scoreboard::group_keys(&typed) {
            let groups_val = serde_json::to_value(groups).map_err(|_| Decline::Stale)?;
            root.member("groups", |w| w.value(&groups_val));
            drop(groups_val);
        }
    }
    drop(typed);

    root.member("cached", |w| w.raw(b"true"));
    root.member("cacheAgeSeconds", |w| {
        w.begin_age_slot();
        w.raw(b"0");
        w.end_age_slot();
    });
    root.member("refreshing", |w| w.raw(b"false"));
    root.end();

    let (result, etag) = stream.finish().ok_or(Decline::Internal)?;
    Ok(ComposedEncoded {
        stream: result,
        etag,
        swr_safe,
    })
}

#[cfg(test)]
mod tests {
    use super::{group_surface, row_key};
    use aac_status::scoreboard::surface_label;

    /// scoreboard-acp-word: the Store composer names a row's surface from the run's provider through the same rule the
    /// share reader uses (`aac_status::scoreboard::surface_word`), so both answers carry the same words and rows.
    #[test]
    fn a_row_names_the_surface_its_harness_id_cannot() {
        assert_eq!(
            surface_label(Some("mistral-vibe"), Some("acp")).as_deref(),
            Some("Mistral Vibe")
        );
        assert_eq!(
            surface_label(Some("mistral"), Some("acp")).as_deref(),
            Some("Mistral Vibe")
        );
        assert_eq!(
            surface_label(Some("devin"), Some("acp")).as_deref(),
            Some("Devin")
        );
        assert_eq!(
            surface_label(Some("devin"), Some("devin")).as_deref(),
            Some("Devin")
        );
        assert_eq!(
            surface_label(Some("omp"), Some("acp")).as_deref(),
            Some("OMP")
        );
        assert_eq!(
            surface_label(Some(""), Some("acp")),
            None,
            "no provider, no name"
        );
        assert_eq!(
            surface_label(Some("anthropic"), Some("codex")),
            None,
            "the id names it"
        );
        assert_eq!(
            surface_label(Some("mistral-vibe"), Some("codex")),
            None,
            "a vendor on a named harness"
        );
    }

    #[test]
    fn a_row_reads_one_surface_only_when_every_bucket_agrees() {
        use aac_store::scoreboard_agg::BucketKey;
        let key = |provider: &str| BucketKey {
            task_type: "build".into(),
            source_benchmark: false,
            model_id: "mistral-vibe/mistral-medium-3".into(),
            harness: "acp".into(),
            provider: provider.into(),
            effort: "high".into(),
            proc_id: String::new(),
            proc_ver: String::new(),
            benchmark: String::new(),
        };
        assert_eq!(
            group_surface([key("mistral-vibe")].iter()).as_deref(),
            Some("Mistral Vibe")
        );
        assert_eq!(
            group_surface([key("mistral-vibe"), key("mistral-vibe")].iter()).as_deref(),
            Some("Mistral Vibe")
        );
        assert_eq!(
            group_surface([key("mistral-vibe"), key("devin")].iter()),
            None
        );
        assert_eq!(group_surface([key("mistral-vibe"), key("")].iter()), None);
        assert_eq!(group_surface([key("")].iter()), None);
        let devin = BucketKey {
            harness: "devin".into(),
            provider: "devin".into(),
            model_id: "devin/swe-2-1-max".into(),
            effort: "max".into(),
            ..key("devin")
        };
        assert_eq!(group_surface([devin].iter()).as_deref(), Some("Devin"));
        assert_eq!(
            row_key("openai/gpt-6.1-sol", "acp", "high", false, "", ""),
            "openai/gpt-6.1-sol|acp|high"
        );
        assert_eq!(
            row_key("m", "acp", "high", true, "proc", "1.2"),
            "m|acp|high|proc|1.2"
        );
    }
}
