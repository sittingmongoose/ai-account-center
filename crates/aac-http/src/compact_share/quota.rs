//! Compact quota-report reader (`v1/quota/report.json`, `quota-report@1`).
//!
//! Stores the projected quota document as compact `js_text` UTF-8 bytes plus `[u8; 32]`
//! digest and numeric `StatStamp` instead of retaining a `serde_json::Value` DOM tree
//! inside the reader.

use super::primitives::{CompactSha, CompactTransientMisses, StatStamp};
use aac_status::share::quota::QUOTA_REPORT_CAP;
use aac_status::share::{
    MISSING_GRACE_MS, PERSISTENT_SHARE_ERROR, ReadError, ShareFs, is_transient, js_text, sha256_hex,
};
use aac_status::validate::{
    self, Invalid, Valid, count, fail, is_writer_name, iso, list, obj, one_of, opt_iso, opt_text,
    text,
};
use serde_json::{Map, Value as Json, json};
use std::path::PathBuf;

const REPORT: &str = "quota/report.json";
const QUOTA_REPORT_SCHEMA: &str = "quota-report@1";

fn num(value: Option<&Json>, field: &str) -> Valid<Option<f64>> {
    match value {
        None | Some(Json::Null) => Ok(None),
        Some(Json::Number(number)) => Ok(number.as_f64()),
        _ => Err(fail(field)),
    }
}

fn share(value: Option<&Json>, field: &str) -> Valid<Option<f64>> {
    let n = num(value, field)?;
    if let Some(n) = n
        && !(0.0..=1.0).contains(&n)
    {
        return Err(fail(field));
    }
    Ok(n)
}

fn unit(value: Option<&Json>, field: &str) -> Valid<String> {
    one_of(value, field, &["credits", "percent"])
}

fn estimate(value: Option<&Json>) -> bool {
    value != Some(&Json::Bool(false))
}

/// Validate a row array container strictly (type + max length), but skip and count individual
/// malformed rows rather than rejecting the whole report.
fn list_resilient<T>(
    value: Option<&Json>,
    field: &str,
    max: usize,
    skipped: &mut u64,
    each: impl Fn(&Json, &str) -> Valid<T>,
) -> Valid<Vec<T>> {
    match value {
        None | Some(Json::Null) => Ok(Vec::new()),
        Some(Json::Array(items)) if items.len() <= max => {
            let mut out = Vec::with_capacity(items.len());
            for (index, item) in items.iter().enumerate() {
                match each(item, &format!("{field}[{index}]")) {
                    Ok(row) => out.push(row),
                    Err(_) => *skipped += 1,
                }
            }
            Ok(out)
        }
        _ => Err(fail(field)),
    }
}

fn period_resilient(value: Option<&Json>, field: &str, skipped: &mut u64) -> Valid<Json> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(Json::Null);
    };
    let p = obj(Some(value), field)?;
    Ok(json!({
        "period": opt_text(p.get("period"), &format!("{field}.period"), 80)?,
        "start": opt_iso(p.get("start"), &format!("{field}.start"))?,
        "end": opt_iso(p.get("end"), &format!("{field}.end"))?,
        "coverage": share(p.get("coverage"), &format!("{field}.coverage"))?,
        "rows": list_resilient(p.get("rows"), &format!("{field}.rows"), 2000, skipped, |row, at| {
            let r = obj(Some(row), at)?;
            Ok(json!({
                "stream": text(r.get("stream"), &format!("{at}.stream"), 120)?,
                "account": text(r.get("account"), &format!("{at}.account"), 120)?,
                "meter": text(r.get("meter"), &format!("{at}.meter"), 80)?,
                "unit": unit(r.get("unit"), &format!("{at}.unit"))?,
                "value": num(r.get("value"), &format!("{at}.value"))?,
                "estimate": estimate(r.get("estimate")),
            }))
        })?,
    }))
}

fn project_resilient(raw: &Json) -> Valid<(Json, u64)> {
    let doc = obj(Some(raw), "document")?;
    if doc.get("schema").and_then(Json::as_str) != Some(QUOTA_REPORT_SCHEMA) {
        return Err(fail("schema"));
    }
    let writer = doc.get("writer").and_then(Json::as_str).unwrap_or_default();
    if !is_writer_name(writer) {
        return Err(fail("writer"));
    }
    if doc.get("estimate") != Some(&Json::Bool(true)) {
        return Err(fail("estimate"));
    }
    let stream_estimates = match doc.get("streamEstimates") {
        None | Some(Json::Null) => Map::new(),
        other => obj(other, "streamEstimates")?.clone(),
    };
    let mut skipped = 0_u64;
    let projected = json!({
        "writer": writer,
        "seq": count(doc.get("seq"), "seq")?,
        "writtenAt": iso(doc.get("writtenAt"), "writtenAt")?,
        "generatedAt": opt_iso(doc.get("generatedAt"), "generatedAt")?,
        "methodId": opt_text(doc.get("methodId"), "methodId", 80)?,
        "method": opt_text(doc.get("method"), "method", 2000)?,
        "periods": {
            "day": period_resilient(stream_estimates.get("day"), "streamEstimates.day", &mut skipped)?,
            "week": period_resilient(stream_estimates.get("week"), "streamEstimates.week", &mut skipped)?,
            "window": period_resilient(stream_estimates.get("window"), "streamEstimates.window", &mut skipped)?,
        },
        "budgets": list_resilient(doc.get("budgetRows"), "budgetRows", 500, &mut skipped, |row, at| {
            let r = obj(Some(row), at)?;
            let known = match r.get("known") {
                Some(Json::Bool(known)) => *known,
                _ => return Err(fail(&format!("{at}.known"))),
            };
            Ok(json!({
                "stream": text(r.get("stream"), &format!("{at}.stream"), 120)?,
                "desc": opt_text(r.get("desc"), &format!("{at}.desc"), 200)?,
                "accounts": list(r.get("accounts"), &format!("{at}.accounts"), 50, |a, w| {
                    text(Some(a), w, 120)
                })?,
                "unit": unit(r.get("unit"), &format!("{at}.unit"))?,
                "meter": text(r.get("meter"), &format!("{at}.meter"), 80)?,
                "per": opt_text(r.get("per"), &format!("{at}.per"), 40)?,
                "limit": num(r.get("limit"), &format!("{at}.limit"))?,
                "use": num(r.get("use"), &format!("{at}.use"))?,
                "known": known,
                "percent": num(r.get("percent"), &format!("{at}.percent"))?,
                "period": opt_text(r.get("period"), &format!("{at}.period"), 80)?,
                "coverage": share(r.get("coverage"), &format!("{at}.coverage"))?,
                "estimate": estimate(r.get("estimate")),
            }))
        })?,
        "unattributed": list_resilient(doc.get("unattributedRows"), "unattributedRows", 500, &mut skipped, |row, at| {
            let r = obj(Some(row), at)?;
            Ok(json!({
                "account": text(r.get("account"), &format!("{at}.account"), 120)?,
                "meter": text(r.get("meter"), &format!("{at}.meter"), 80)?,
                "unit": match r.get("unit") {
                    None | Some(Json::Null) => Json::Null,
                    other => json!(unit(other, &format!("{at}.unit"))?),
                },
                "amount": num(r.get("amount"), &format!("{at}.amount"))?,
                "reason": text(r.get("reason"), &format!("{at}.reason"), 120)?,
                "why": opt_text(r.get("why"), &format!("{at}.why"), 500)?,
                "estimate": estimate(r.get("estimate")),
            }))
        })?,
        "machinesNotScanned": list_resilient(doc.get("machinesNotScanned"), "machinesNotScanned", 20, &mut skipped, |row, at| {
            let r = obj(Some(row), at)?;
            Ok(json!({
                "name": text(r.get("name"), &format!("{at}.name"), 80)?,
                "thisPass": match r.get("thisPass") {
                    Some(Json::Bool(this_pass)) => json!(this_pass),
                    _ => Json::Null,
                },
                "error": opt_text(r.get("error"), &format!("{at}.error"), 500)?,
                "runsMissed": match r.get("runsMissed") {
                    None | Some(Json::Null) => Json::Null,
                    other => json!(count(other, &format!("{at}.runsMissed"))?),
                },
                "runsInWindow": match r.get("runsInWindow") {
                    None | Some(Json::Null) => Json::Null,
                    other => json!(count(other, &format!("{at}.runsInWindow"))?),
                },
            }))
        })?,
    });
    Ok((projected, skipped))
}

fn parse_quota_report_resilient(bytes: &[u8]) -> Result<(Json, String, u64), String> {
    let raw = validate::share_json_from_bytes(bytes, QUOTA_REPORT_CAP)?;
    match project_resilient(&raw) {
        Ok((doc, skipped)) => Ok((doc, sha256_hex(bytes), skipped)),
        Err(Invalid(reason)) => Err(reason),
    }
}

#[derive(Clone, Debug)]
struct CompactQuotaGood {
    doc_json: Box<[u8]>,
    seq: u64,
    sha256: CompactSha,
    first_seen_at: u64,
    written_at_ms: i64,
    skipped_rows: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CompactQuotaProblem {
    reason: Box<str>,
    since: u64,
}

pub(crate) struct CompactQuotaReader {
    root: PathBuf,
    good: Option<CompactQuotaGood>,
    problem: Option<CompactQuotaProblem>,
    state: &'static str,
    scanned_at: Option<u64>,
    stamp: Option<StatStamp>,
    missing_since: Option<u64>,
    misses: CompactTransientMisses,
}

impl CompactQuotaReader {
    pub(crate) fn new(root: PathBuf) -> Self {
        Self {
            root,
            good: None,
            problem: None,
            state: "missing",
            scanned_at: None,
            stamp: None,
            missing_since: None,
            misses: CompactTransientMisses::default(),
        }
    }

    fn set_problem(&mut self, reason: &str, since: u64) {
        if self.problem.as_ref().map(|p| p.reason.as_ref()) != Some(reason) {
            self.problem = Some(CompactQuotaProblem {
                reason: reason.into(),
                since,
            });
        }
    }

    fn absent(&mut self, now: u64) {
        self.misses.clear(REPORT);
        let missing_since = *self.missing_since.get_or_insert(now);
        if self.good.is_none() || now.saturating_sub(missing_since) >= MISSING_GRACE_MS {
            self.good = None;
            self.problem = None;
            self.stamp = None;
            self.state = "missing";
        }
    }

    fn failed_read(&mut self, error: &std::io::Error, now: u64) {
        if !is_transient(error) {
            self.misses.clear(REPORT);
            self.set_problem("could not be read", now);
            return;
        }
        if let Some(since) = self.misses.miss(REPORT, now) {
            self.stamp = None;
            self.set_problem(PERSISTENT_SHARE_ERROR, since);
        }
    }

    pub(crate) fn scan(&mut self, fs: &dyn ShareFs, now: u64) -> bool {
        let before = (
            self.state,
            self.good.as_ref().map(|g| g.sha256.clone()),
            self.problem.as_ref().map(|p| p.reason.clone()),
        );
        let folder = self.root.join("v1").join("quota");
        let file = folder.join("report.json");
        let names = match fs.list(&folder) {
            Ok(entries) => entries
                .into_iter()
                .map(|entry| entry.name)
                .collect::<Vec<_>>(),
            Err(error) => {
                if error.kind() == std::io::ErrorKind::NotFound {
                    self.absent(now);
                } else if is_transient(&error) {
                    // Stale handle: keep everything and retry next scan.
                } else {
                    self.state = "error";
                }
                self.scanned_at = Some(now);
                return self.changed_since(before);
            }
        };
        if !names.iter().any(|name| name == "report.json") {
            self.absent(now);
            self.scanned_at = Some(now);
            return self.changed_since(before);
        }
        self.missing_since = None;
        self.state = "ok";
        let stat = match fs.stat(&file) {
            Ok(stat) => stat,
            Err(error) => {
                self.failed_read(&error, now);
                self.scanned_at = Some(now);
                return self.changed_since(before);
            }
        };
        if !stat.file {
            self.misses.clear(REPORT);
            self.stamp = None;
            self.set_problem("is not a regular file", now);
            self.scanned_at = Some(now);
            return self.changed_since(before);
        }
        let stamp = StatStamp::from_stat(&stat);
        if self.stamp == Some(stamp) {
            self.misses.clear(REPORT);
            self.scanned_at = Some(now);
            return self.changed_since(before);
        }
        if stat.size > QUOTA_REPORT_CAP as u64 {
            self.stamp = Some(stamp);
            self.set_problem("larger than the 512 KB cap", now);
            self.scanned_at = Some(now);
            return self.changed_since(before);
        }
        let bytes = match fs.read(&file, QUOTA_REPORT_CAP) {
            Ok(bytes) => bytes,
            Err(ReadError::OverCap) => {
                self.misses.clear(REPORT);
                self.stamp = Some(stamp);
                self.set_problem("larger than the 512 KB cap", now);
                self.scanned_at = Some(now);
                return self.changed_since(before);
            }
            Err(ReadError::Io(error)) => {
                self.failed_read(&error, now);
                self.scanned_at = Some(now);
                return self.changed_since(before);
            }
        };
        self.misses.clear(REPORT);
        self.stamp = Some(stamp);
        let (doc, sha_hex, skipped_rows) = match parse_quota_report_resilient(&bytes) {
            Ok(parsed) => parsed,
            Err(reason) => {
                self.set_problem(&reason, now);
                self.scanned_at = Some(now);
                return self.changed_since(before);
            }
        };
        self.problem = None;
        let seq = doc["seq"].as_u64().unwrap_or(0);
        if let Some(good) = &self.good
            && seq < good.seq
        {
            self.scanned_at = Some(now);
            return self.changed_since(before);
        }
        let sha = CompactSha::from_hex_or_str(&sha_hex);
        if self.good.as_ref().map(|g| &g.sha256) != Some(&sha) {
            let written_at_ms =
                aac_num::ecma::parse_instant(doc["writtenAt"].as_str().unwrap_or_default())
                    .unwrap_or(0);
            let doc_json = js_text(&doc).into_bytes().into_boxed_slice();
            self.good = Some(CompactQuotaGood {
                doc_json,
                seq,
                sha256: sha,
                first_seen_at: now,
                written_at_ms,
                skipped_rows,
            });
        }
        self.scanned_at = Some(now);
        self.changed_since(before)
    }

    fn changed_since(&self, before: (&'static str, Option<CompactSha>, Option<Box<str>>)) -> bool {
        (
            self.state,
            self.good.as_ref().map(|g| g.sha256.clone()),
            self.problem.as_ref().map(|p| p.reason.clone()),
        ) != before
    }

    pub(crate) fn state_json(&self) -> Json {
        let good = match &self.good {
            None => Json::Null,
            Some(good) => {
                let doc: Json = serde_json::from_slice(&good.doc_json).unwrap_or(Json::Null);
                let mut obj = json!({
                    "doc": doc,
                    "sha256": good.sha256.to_hex_string(),
                    "firstSeenAt": good.first_seen_at,
                    "writtenAtMs": good.written_at_ms,
                });
                if good.skipped_rows > 0 {
                    obj["skippedRows"] = json!(good.skipped_rows);
                }
                obj
            }
        };
        let problem = match &self.problem {
            None => Json::Null,
            Some(problem) => json!({"reason": problem.reason.as_ref(), "since": problem.since}),
        };
        json!({
            "state": self.state,
            "scannedAt": self.scanned_at,
            "good": good,
            "problem": problem,
        })
    }
}
