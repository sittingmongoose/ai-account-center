use aac_num::ecma::{parse_instant, to_iso_string};
use serde_json::{Map, Value, json};
use sha1::{Digest, Sha1};
use std::collections::{HashMap, HashSet};

const HOUR: i64 = 3_600_000;
const DAY: i64 = 86_400_000;
pub const FUTURE_SLACK_MS: i64 = 5 * 60_000;
pub const USAGE_REPORT_SCHEMA: &str = "aac.usage-report.v1";
const SCANNER_ONLY_TOOLS: [&str; 2] = ["cursor", "devin"];

fn iso(ms: i64) -> String {
    to_iso_string(ms).expect("report time within the ISO domain")
}

fn hour_of(text: &str) -> Option<i64> {
    parse_instant(&format!("{}:00Z", text.replace(' ', "T")))
}

fn as_f64(value: &Value) -> f64 {
    value.as_f64().unwrap_or(0.0)
}

fn count(value: &Value) -> u64 {
    let n = as_f64(value);
    if n.is_finite() && n > 0.0 { n.floor() as u64 } else { 0 }
}

fn route(value: &Value) -> String {
    value.as_str().unwrap_or("").to_lowercase().chars().take(64).collect()
}

fn model_raw(value: &Value) -> String {
    let text = value.as_str().unwrap_or("");
    let text = if text.is_empty() { "unknown" } else { text };
    text.chars().take(200).collect()
}

fn is_hex16(text: &str) -> bool {
    text.len() == 16 && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_target(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 32
        && text
            .bytes()
            .all(|b: u8| b.is_ascii_digit() || b.is_ascii_lowercase() || b == b'-')
}

fn is_fixed_cause(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 64
        && text.bytes().all(|b: u8| {
            b.is_ascii_digit() || b.is_ascii_lowercase() || b == b'_' || b == b':' || b == b'.' || b == b'-'
        })
}

pub fn cells_from_hourly(hourly: &[Value]) -> Vec<Value> {
    let mut cells = Vec::new();
    for hour in hourly {
        let Some(at) = hour["hour"].as_str().and_then(hour_of) else {
            continue;
        };
        let empty = Vec::new();
        let breakdowns = hour["modelBreakdowns"].as_array().unwrap_or(&empty);
        for b in breakdowns {
            let tokens = as_f64(&b["inputTokens"])
                + as_f64(&b["outputTokens"])
                + as_f64(&b["cacheCreationTokens"])
                + as_f64(&b["cacheReadTokens"]);
            let cost = as_f64(&b["cost"]);
            if ![tokens, cost].into_iter().any(|value| value > 0.0) {
                continue;
            }
            let events = if b["requestCount"].is_number() {
                b["requestCount"].clone()
            } else if breakdowns.len() == 1 && hour["requestCount"].is_number() {
                hour["requestCount"].clone()
            } else {
                Value::Null
            };
            cells.push(json!({
                "hour": iso(at),
                "sessionKey": Value::Null,
                "route": route(&b["provider"]),
                "modelRaw": model_raw(&b["modelName"]),
                "inputTokens": count(&b["inputTokens"]),
                "outputTokens": count(&b["outputTokens"]),
                "cacheCreationTokens": count(&b["cacheCreationTokens"]),
                "cacheReadTokens": count(&b["cacheReadTokens"]),
                "costUsd": cost.max(0.0),
                "fallbackCostUsd": as_f64(&b["fallbackCost"]).max(0.0),
                "events": events,
            }));
        }
    }
    cells
}

pub fn past_cells(cells: Vec<Value>, limit: i64) -> (Vec<Value>, u64) {
    let mut kept = Vec::new();
    let mut future = 0u64;
    for cell in cells {
        let at = cell["hour"].as_str().and_then(parse_instant);
        match at {
            Some(at) if at > limit => {
                let events = as_f64(&cell["events"]).floor().max(0.0) as u64;
                future += events.max(1);
            }
            _ => kept.push(cell),
        }
    }
    (kept, future)
}

fn session_tokens(session: &Value) -> u64 {
    session["parts"]
        .as_array()
        .map(|parts| {
            parts
                .iter()
                .map(|p| {
                    count(&p["inputTokens"])
                        + count(&p["outputTokens"])
                        + count(&p["cacheCreationTokens"])
                        + count(&p["cacheReadTokens"])
                })
                .sum()
        })
        .unwrap_or(0)
}

pub fn sessions_of(rows: &[Value], limit: i64) -> Vec<Value> {
    let mut sessions = SessionsOf::new(limit);
    for row in rows {
        sessions.push(row);
    }
    sessions.finish()
}

pub struct SessionsOf<T = Value> {
    limit: i64,
    order: Vec<String>,
    out: HashMap<String, (u64, T)>,
}

impl<T> SessionsOf<T> {
    pub fn new(limit: i64) -> Self {
        SessionsOf {
            limit,
            order: Vec::new(),
            out: HashMap::new(),
        }
    }

    fn push_ranked(&mut self, key: String, session: T, tokens: u64) {
        let replace = match self.out.get(&key) {
            Some((prior, _)) => tokens > *prior,
            None => {
                self.order.push(key.clone());
                true
            }
        };
        if replace {
            self.out.insert(key, (tokens, session));
        }
    }

    pub fn finish(mut self) -> Vec<T> {
        self.order
            .into_iter()
            .filter_map(|k| self.out.remove(&k).map(|(_, session)| session))
            .collect()
    }
}

impl SessionsOf {
    pub fn push(&mut self, row: &Value) {
        if let Some((key, session)) = contract_session(row, self.limit) {
            self.push_session(key, session);
        }
    }

    pub fn push_session(&mut self, key: String, session: Value) {
        let tokens = session_tokens(&session);
        self.push_ranked(key, session, tokens);
    }
}

impl SessionsOf<crate::contract::Session> {
    pub fn push_typed(&mut self, row: &Value) -> Result<(), serde_json::Error> {
        if let Some((key, session)) = contract_session(row, self.limit) {
            let tokens = session_tokens(&session);
            self.push_ranked(key, serde_json::from_value(session)?, tokens);
        }
        Ok(())
    }
}

fn contract_session(row: &Value, limit: i64) -> Option<(String, Value)> {
    let key = row["sessionId"].as_str()?;
    if !is_hex16(key) {
        return None;
    }
    let last_raw = row["lastActivity"].as_str().and_then(parse_instant)?;
    let last = last_raw.min(limit);
    let first_text = row["firstActivity"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| row["lastActivity"].as_str().unwrap_or(""));
    let first = parse_instant(first_text)?;
    if first > last {
        return None;
    }
    let empty = Vec::new();
    let parts: Vec<Value> = row["modelBreakdowns"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .take(32)
        .map(|b| {
            json!({
                "route": route(&b["provider"]),
                "modelRaw": model_raw(&b["modelName"]),
                "inputTokens": count(&b["inputTokens"]),
                "outputTokens": count(&b["outputTokens"]),
                "cacheCreationTokens": count(&b["cacheCreationTokens"]),
                "cacheReadTokens": count(&b["cacheReadTokens"]),
                "costUsd": as_f64(&b["cost"]).max(0.0),
                "fallbackCostUsd": as_f64(&b["fallbackCost"]).max(0.0),
            })
        })
        .collect();
    let target = row["target"]
        .as_str()
        .filter(|t| is_target(t))
        .map(Value::from)
        .unwrap_or(Value::Null);
    let session = json!({
        "sessionKey": key,
        "first": iso(first),
        "last": iso(last),
        "parts": parts,
        "target": target,
    });
    Some((key.to_string(), session))
}

pub fn report_state(source: &Value, has_cells: bool) -> (String, Option<String>) {
    let detail = source["detail"].as_str().unwrap_or("");
    let fixed = source["cause"]
        .as_str()
        .filter(|c| is_fixed_cause(c))
        .map(str::to_string);
    let state = source["state"].as_str().unwrap_or("");
    let unreadable_records = source["counts"]["unreadableRecords"]
        .as_u64()
        .is_some_and(|count| count > 0);
    if !has_cells && unreadable_records && matches!(state, "scanning" | "cached") {
        return ("unreadable".into(), Some("read_failed".into()));
    }
    let owned = |s: &str| (s.to_string(), fixed.clone());
    match state {
        "scan_failed" | "unreadable" | "installed_no_logs" | "no_reader" => {
            (if has_cells { "partial".into() } else { state.into() }, fixed)
        }
        "ok" | "no_usage" => (if has_cells { "ok".into() } else { "no_usage".into() }, None),
        "cached" => (if has_cells { "partial".into() } else { "cached".into() }, fixed),
        "scanning" => (if has_cells { "partial".into() } else { "scanning".into() }, fixed),
        "not_installed" => ("not_installed".into(), None),
        "unavailable" => {
            if detail.to_lowercase().contains("no local usage log") {
                return ("no_reader".into(), Some("no_local_usage_records".into()));
            }
            if has_cells {
                return ("partial".into(), None);
            }
            let state = if source["host"].as_str() == Some("ubuntu") {
                "scan_failed"
            } else {
                "unreadable"
            };
            let cause = fixed.or_else(|| {
                detail
                    .to_lowercase()
                    .contains("timed out")
                    .then(|| "timeout".to_string())
            });
            (state.into(), cause)
        }
        _ => owned("scan_failed"),
    }
}

pub struct ReportArgs<'a> {
    pub local: &'a HashMap<String, Vec<Value>>,
    pub remote: &'a [Value],
    pub states: &'a [Value],
    pub window_from_ms: i64,
    pub now: i64,
    pub local_complete: &'a HashSet<String>,
    pub scanner_owned: &'a HashSet<String>,
}

fn host_of(entry: &Value) -> Option<&str> {
    entry["host"].as_str().or_else(|| entry["data"]["host"].as_str())
}

pub fn build_activity_reports(args: &ReportArgs<'_>) -> Vec<Value> {
    build_activity_reports_owned(OwnedReportArgs {
        local: args.local.clone(),
        remote: args.remote.to_vec(),
        states: args.states,
        window_from_ms: args.window_from_ms,
        now: args.now,
        local_complete: args.local_complete,
        scanner_owned: args.scanner_owned,
    })
}

pub struct OwnedReportArgs<'a> {
    pub local: HashMap<String, Vec<Value>>,
    pub remote: Vec<Value>,
    pub states: &'a [Value],
    pub window_from_ms: i64,
    pub now: i64,
    pub local_complete: &'a HashSet<String>,
    pub scanner_owned: &'a HashSet<String>,
}

enum ReportData {
    Remote(Vec<usize>),
    Local,
}

fn read_worker(
    entry: &mut Value,
    last: bool,
    read: &mut Vec<Value>,
    sessions: &mut SessionsOf,
    messages: &mut Vec<Value>,
    derived: &mut bool,
) -> u64 {
    if let Some(cells) = entry.get_mut("cells").and_then(Value::as_array_mut) {
        if last {
            read.append(cells);
        } else {
            read.extend(cells.iter().cloned());
        }
    } else if let Some(hourly) = entry["hourly"].as_array()
        && !hourly.is_empty()
    {
        *derived = true;
        read.extend(cells_from_hourly(hourly));
    }
    if let Some(rows) = entry.get_mut("session").and_then(Value::as_array_mut) {
        if last {
            for row in std::mem::take(rows) {
                sessions.push(&row);
            }
        } else {
            for row in rows.iter() {
                sessions.push(row);
            }
        }
    }
    debug_assert!(
        entry["reportSessions"].is_null() || entry["reportSessionsLimit"].as_i64() == Some(sessions.limit),
        "a worker's report sessions are cut at the report's limit"
    );
    if let Some(ready) = entry.get_mut("reportSessions").and_then(Value::as_array_mut) {
        let ready: Vec<Value> = if last { std::mem::take(ready) } else { ready.clone() };
        for session in ready {
            if let Some(key) = session["sessionKey"].as_str().map(str::to_owned) {
                sessions.push_session(key, session);
            }
        }
    }
    if let Some(list) = entry.get_mut("reportMessages").and_then(Value::as_array_mut) {
        if last {
            messages.append(list);
        } else {
            messages.extend(list.iter().cloned());
        }
    }
    count(&entry["futureDated"])
}

pub fn build_activity_reports_owned(args: OwnedReportArgs<'_>) -> Vec<Value> {
    let OwnedReportArgs {
        mut local,
        mut remote,
        states,
        window_from_ms,
        now,
        local_complete,
        scanner_owned,
    } = args;
    let mut reports = Vec::new();
    let cover_from = div_ceil(window_from_ms, HOUR) * HOUR;
    let limit = now + FUTURE_SLACK_MS;
    let mut remote_reads = vec![0usize; remote.len()];
    let mut local_reads: HashMap<&str, usize> = HashMap::new();
    let plans: Vec<(ReportData, bool)> = states
        .iter()
        .map(|source| {
            let tool = source["tool"].as_str().unwrap_or("");
            let host = source["host"].as_str().unwrap_or("");
            let scanner_rows: Vec<usize> = remote
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry["tool"].as_str() == Some(tool) && host_of(entry) == Some(host))
                .map(|(index, _)| index)
                .collect();
            let scanner_here = host == "ubuntu"
                && (SCANNER_ONLY_TOOLS.contains(&tool) || !scanner_rows.is_empty() || scanner_owned.contains(tool));
            if host != "ubuntu" || scanner_here {
                for index in &scanner_rows {
                    remote_reads[*index] += 1;
                }
                (ReportData::Remote(scanner_rows), scanner_here)
            } else {
                *local_reads.entry(tool).or_default() += 1;
                (ReportData::Local, scanner_here)
            }
        })
        .collect();
    for (source, (plan, scanner_here)) in states.iter().zip(plans) {
        let tool = source["tool"].as_str().unwrap_or("");
        let host = source["host"].as_str().unwrap_or("");
        let mut derived = false;
        let mut read: Vec<Value> = Vec::new();
        let mut sessions = SessionsOf::new(limit);
        let mut messages: Vec<Value> = Vec::new();
        let mut future_dated = 0u64;
        match plan {
            ReportData::Remote(indexes) => {
                for index in indexes {
                    remote_reads[index] -= 1;
                    let last = remote_reads[index] == 0;
                    let mut missing = Value::Null;
                    let entry = remote[index].get_mut("data").unwrap_or(&mut missing);
                    future_dated += read_worker(entry, last, &mut read, &mut sessions, &mut messages, &mut derived);
                }
            }
            ReportData::Local => {
                let reads = local_reads.get_mut(tool).expect("planned local read");
                *reads -= 1;
                let last = *reads == 0;
                if let Some(entries) = local.get_mut(tool) {
                    for entry in entries.iter_mut() {
                        future_dated += read_worker(entry, last, &mut read, &mut sessions, &mut messages, &mut derived);
                    }
                }
            }
        }
        let (cells, future) = past_cells(read, limit);
        future_dated += future;
        let newest_cell = cells
            .iter()
            .filter_map(|c| c["hour"].as_str().and_then(parse_instant))
            .fold(0i64, i64::max);
        let complete_source = !derived && (host != "ubuntu" || scanner_here || local_complete.contains(tool));
        let (mut report, publishes) = report_header(
            source,
            (now, cover_from),
            (!cells.is_empty(), newest_cell, future_dated),
            complete_source,
        );
        report.insert("cells".into(), if publishes { Value::Array(cells) } else { json!([]) });
        report.insert("sessions".into(), Value::Array(sessions.finish()));
        if !messages.is_empty() {
            messages.truncate(crate::contract::MAX_MESSAGES);
            report.insert(
                "messages".into(),
                if publishes { Value::Array(messages) } else { json!([]) },
            );
        }
        reports.push(Value::Object(report));
    }
    reports
}

fn report_header(
    source: &Value,
    (now, cover_from): (i64, i64),
    (has_cells, newest_cell, future_dated): (bool, i64, u64),
    complete_source: bool,
) -> (Map<String, Value>, bool) {
    let tool = source["tool"].as_str().unwrap_or("");
    let host = source["host"].as_str().unwrap_or("");
    let (mut state, mut cause) = report_state(source, has_cells);
    let mut counts = source["counts"].as_object().cloned().unwrap_or_default();
    let freshness = &source["counts"]["freshness"];
    if cause.is_none() && matches!(state.as_str(), "ok" | "no_usage") {
        cause = match freshness["state"].as_str() {
            Some("stale") => Some("newer_activity".into()),
            Some("unknown") if source["state"] == "ok" || freshness["activityComplete"] == false => {
                Some("freshness_unverified".into())
            }
            _ => None,
        };
        if cause.is_some() {
            state = "partial".into();
        }
    }
    let scanned = source["lastScanAt"].as_str().and_then(parse_instant);
    let read_at = now.min(scanned.unwrap_or(now).max(newest_cell));
    let complete = (state == "ok" || state == "no_usage") && complete_source;
    let report_state_word = if complete {
        state.clone()
    } else if state == "ok" {
        "partial".to_string()
    } else {
        state.clone()
    };
    let mut report = Map::new();
    report.insert("schema".into(), json!(USAGE_REPORT_SCHEMA));
    report.insert("computer".into(), json!(host));
    report.insert("tool".into(), json!(tool));
    report.insert("readAt".into(), json!(iso(read_at)));
    report.insert("state".into(), json!(report_state_word));
    report.insert("complete".into(), json!(complete));
    report.insert(
        "coverFrom".into(),
        if complete || tool == "grok" && source["verifiedGrokWindow"] == true {
            json!(iso(cover_from.min(read_at.div_euclid(HOUR) * HOUR)))
        } else {
            Value::Null
        },
    );
    report.insert("cause".into(), json!(cause));
    if future_dated > 0 {
        let existing = counts.get("futureDated").map(count).unwrap_or(0);
        counts.insert("futureDated".into(), json!(existing.saturating_add(future_dated)));
    }
    if !counts.is_empty() {
        report.insert("counts".into(), Value::Object(counts));
    }
    (report, matches!(state.as_str(), "ok" | "partial"))
}

pub struct ScannerReportRows {
    pub(crate) cells: Vec<crate::contract::Cell>,
    pub(crate) sessions: Result<Vec<crate::contract::Session>, serde_json::Error>,
    pub(crate) future_dated: u64,
}

pub fn build_scanner_report(
    source: &Value,
    window_from_ms: i64,
    now: i64,
    rows: ScannerReportRows,
) -> Result<crate::contract::Report, serde_json::Error> {
    let ScannerReportRows {
        cells,
        sessions,
        future_dated,
    } = rows;
    let newest_cell = cells
        .iter()
        .filter_map(|cell| parse_instant(&cell.hour))
        .max()
        .unwrap_or(0);
    let (header, publishes) = report_header(
        source,
        (now, div_ceil(window_from_ms, HOUR) * HOUR),
        (!cells.is_empty(), newest_cell, future_dated),
        true,
    );
    let mut report: crate::contract::Report = serde_json::from_value(Value::Object(header))?;
    report.sessions = sessions?;
    if publishes {
        report.cells = cells;
    }
    Ok(report)
}

pub struct RowsReportArgs<'a> {
    pub computer: &'a str,
    pub tool: &'a str,
    pub data: &'a [Value],
    pub kind: &'a str,
    pub read_at: i64,
    pub complete: bool,
    pub unreadable_records: Option<u64>,
    pub cause: Option<&'a str>,
    pub now: i64,
}

pub fn rows_report(args: &RowsReportArgs<'_>) -> Value {
    let limit = args.now + FUTURE_SLACK_MS;
    let mut read: Vec<Value> = Vec::new();
    let mut sessions: Vec<Value> = Vec::new();
    let mut messages: Vec<Value> = Vec::new();
    let mut future_dated = 0u64;
    for entry in args.data {
        if let Some(cells) = entry["cells"].as_array() {
            read.extend(cells.iter().cloned());
        } else if let Some(hourly) = entry["hourly"].as_array() {
            read.extend(cells_from_hourly(hourly));
        }
        if let Some(session) = entry["session"].as_array() {
            sessions.extend(session.iter().cloned());
        }
        if let Some(list) = entry["reportMessages"].as_array() {
            messages.extend(list.iter().cloned());
        }
        future_dated += count(&entry["futureDated"]);
    }
    let (cells, future) = past_cells(read, limit);
    future_dated += future;
    let newest = cells
        .iter()
        .filter_map(|c| c["hour"].as_str().and_then(parse_instant))
        .fold(0i64, i64::max);
    let read_at = args.now.min(args.read_at.max(newest));
    let oldest = cells
        .iter()
        .filter_map(|c| c["hour"].as_str().and_then(parse_instant))
        .fold(read_at, i64::min);
    let complete = args.complete && args.kind == "backfill";
    let state = if !cells.is_empty() || !messages.is_empty() {
        if complete { "ok" } else { "partial" }
    } else if complete {
        "no_usage"
    } else {
        "scanning"
    };
    let mut report = Map::new();
    report.insert("schema".into(), json!(USAGE_REPORT_SCHEMA));
    report.insert("computer".into(), json!(args.computer));
    report.insert("tool".into(), json!(args.tool));
    report.insert("readAt".into(), json!(iso(read_at)));
    report.insert("state".into(), json!(state));
    report.insert("complete".into(), json!(complete));
    report.insert(
        "coverFrom".into(),
        if complete {
            json!(iso(oldest.div_euclid(HOUR) * HOUR))
        } else {
            Value::Null
        },
    );
    report.insert("cause".into(), json!(args.cause));
    if future_dated > 0 || args.unreadable_records.is_some() {
        let mut counts = Map::new();
        if future_dated > 0 {
            counts.insert("futureDated".into(), json!(future_dated));
        }
        if let Some(unreadable_records) = args.unreadable_records {
            counts.insert("unreadableRecords".into(), json!(unreadable_records));
        }
        report.insert("counts".into(), Value::Object(counts));
    }
    report.insert("cells".into(), Value::Array(cells));
    report.insert("sessions".into(), Value::Array(sessions_of(&sessions, limit)));
    if !messages.is_empty() && (state == "ok" || state == "partial") {
        messages.truncate(crate::contract::MAX_MESSAGES);
        report.insert("messages".into(), Value::Array(messages));
    }
    report.insert("kind".into(), json!(args.kind));
    Value::Object(report)
}

fn div_ceil(a: i64, b: i64) -> i64 {
    a.div_euclid(b) + i64::from(a.rem_euclid(b) != 0)
}

type PartDigest = [u8; 20];

fn digest<T: serde::Serialize + ?Sized>(value: &T) -> PartDigest {
    struct Hash<'a>(&'a mut Sha1);
    impl std::io::Write for Hash<'_> {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.update(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut hasher = Sha1::new();
    serde_json::to_writer(Hash(&mut hasher), value).expect("report JSON");
    hasher.finalize().into()
}

fn cell_day(hour: Option<&str>) -> i64 {
    hour.and_then(parse_instant).map(|at| at.div_euclid(DAY)).unwrap_or(0)
}

struct DayTrim {
    same: Vec<i64>,
    same_set: HashSet<i64>,
    digests: HashMap<i64, PartDigest>,
    skipped_same: HashMap<i64, i64>,
}

#[derive(Default)]
pub struct Ingestor {
    days: HashMap<String, HashMap<i64, PartDigest>>,
    sessions: HashMap<String, HashMap<String, PartDigest>>,
    skipped: HashMap<String, HashMap<i64, (PartDigest, i64)>>,
}

impl Ingestor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn trim(&self, reports: &[Value]) -> (Vec<Value>, Vec<Remember>) {
        let mut trimmed = Vec::new();
        let mut remember = Vec::new();
        for report in reports {
            let kind = report["kind"].as_str().unwrap_or("live");
            let key = format!(
                "{}\u{0}{}\u{0}{kind}",
                report["computer"].as_str().unwrap_or(""),
                report["tool"].as_str().unwrap_or(""),
            );
            let cells = report["cells"].as_array().map(Vec::as_slice).unwrap_or_default();
            let day = |cell: &Value| cell_day(cell["hour"].as_str());
            let read_at = report["readAt"].as_str().and_then(parse_instant);
            let DayTrim {
                same,
                same_set,
                digests: day_digests,
                skipped_same,
            } = self.trim_days(&key, cells, day, read_at);
            let empty = Vec::new();
            let session_digests: HashMap<String, PartDigest> = report["sessions"]
                .as_array()
                .unwrap_or(&empty)
                .iter()
                .filter_map(|s| s["sessionKey"].as_str().map(|k| (k.to_string(), digest(s))))
                .collect();
            let before_sessions = self.sessions.get(&key);
            let mut out: Map<String, Value> = report
                .as_object()
                .map(|fields| {
                    fields
                        .iter()
                        .map(|(name, value)| match name.as_str() {
                            "cells" | "sessions" => (name.clone(), Value::Null),
                            _ => (name.clone(), value.clone()),
                        })
                        .collect()
                })
                .unwrap_or_default();
            out.insert(
                "cells".into(),
                Value::Array(
                    cells
                        .iter()
                        .filter(|cell| !same_set.contains(&day(cell)))
                        .cloned()
                        .collect(),
                ),
            );
            out.insert(
                "sessions".into(),
                Value::Array(
                    report["sessions"]
                        .as_array()
                        .unwrap_or(&empty)
                        .iter()
                        .filter(|s| {
                            let k = s["sessionKey"].as_str().unwrap_or("");
                            before_sessions.and_then(|b| b.get(k)) != session_digests.get(k)
                        })
                        .cloned()
                        .collect(),
                ),
            );
            if !same.is_empty() {
                out.insert("sameDays".into(), Value::Array(same.iter().map(|d| json!(d)).collect()));
            }
            trimmed.push(Value::Object(out));
            remember.push(Remember {
                key,
                days: if kind == "live" && report["complete"] != true {
                    HashMap::new()
                } else {
                    day_digests
                },
                sessions: session_digests,
                skipped_same,
            });
        }
        (trimmed, remember)
    }

    fn trim_days<T: serde::Serialize>(
        &self,
        key: &str,
        cells: &[T],
        day: impl Fn(&T) -> i64,
        read_at: Option<i64>,
    ) -> DayTrim {
        let mut by_day: HashMap<i64, Vec<&T>> = HashMap::new();
        let mut order = Vec::new();
        for cell in cells {
            let day = day(cell);
            by_day
                .entry(day)
                .or_insert_with(|| {
                    order.push(day);
                    Vec::new()
                })
                .push(cell);
        }
        let digests: HashMap<i64, PartDigest> = by_day.into_iter().map(|(day, cells)| (day, digest(&cells))).collect();
        let before = self.days.get(key);
        let before_skipped = self.skipped.get(key);
        let mut skipped_same = HashMap::new();
        let same: Vec<i64> = order
            .into_iter()
            .filter(|day| {
                if before.and_then(|b| b.get(day)) == digests.get(day) {
                    return true;
                }
                if let (Some((digest, watermark)), Some(at)) = (before_skipped.and_then(|s| s.get(day)), read_at)
                    && Some(digest) == digests.get(day)
                    && at < *watermark
                {
                    skipped_same.insert(*day, *watermark);
                    return true;
                }
                false
            })
            .collect();
        DayTrim {
            same_set: same.iter().copied().collect(),
            same,
            digests,
            skipped_same,
        }
    }

    pub fn trim_scanner_report(&self, mut report: crate::contract::Report) -> (crate::contract::Report, Remember) {
        let kind = report.kind.as_deref().unwrap_or("live");
        let key = format!("{}\u{0}{}\u{0}{kind}", report.computer, report.tool);
        let day = |cell: &crate::contract::Cell| cell_day(Some(&cell.hour));
        let DayTrim {
            same,
            same_set,
            digests,
            skipped_same,
        } = self.trim_days(&key, &report.cells, day, parse_instant(&report.read_at));
        report.cells.retain(|cell| !same_set.contains(&day(cell)));
        if !same.is_empty() {
            report.same_days = same.into_iter().map(|day| day as u32).collect();
        }
        let session_digests: HashMap<_, _> = report
            .sessions
            .iter()
            .map(|session| (session.session_key.clone(), digest(session)))
            .collect();
        let before_sessions = self.sessions.get(&key);
        report.sessions.retain(|session| {
            before_sessions.and_then(|before| before.get(&session.session_key))
                != session_digests.get(&session.session_key)
        });
        let remember = Remember {
            key,
            days: if kind == "live" && !report.complete {
                HashMap::new()
            } else {
                digests
            },
            sessions: session_digests,
            skipped_same,
        };
        (report, remember)
    }

    pub fn accept(&mut self, remember: Vec<Remember>, result: &crate::activity::IngestResult) {
        let refused = result.refused_indices();
        for (index, mut item) in remember.into_iter().enumerate() {
            if refused.contains(&index) {
                self.days.remove(&item.key);
                self.sessions.remove(&item.key);
                self.skipped.remove(&item.key);
            } else {
                let mut skipped = self.skipped.remove(&item.key).unwrap_or_default();
                if let Some(first_day) = item.days.keys().min().copied() {
                    skipped.retain(|day, _| *day >= first_day);
                }
                for day in item.days.keys() {
                    skipped.remove(day);
                }
                if let Some(hours) = result.skipped_cell_hours.get(&index) {
                    let watermark = result
                        .skipped_observed_at_ms
                        .get(&index)
                        .copied()
                        .unwrap_or(0)
                        .min(i64::MAX as u64) as i64;
                    for hour in hours {
                        let day = i64::from(hour / 24);
                        if let Some(digest) = item.days.remove(&day)
                            && watermark > 0
                        {
                            skipped.insert(day, (digest, watermark));
                        }
                    }
                }
                for (day, watermark) in &item.skipped_same {
                    if let Some(digest) = item.days.remove(day) {
                        skipped.insert(*day, (digest, *watermark));
                    }
                }
                if skipped.is_empty() {
                    self.skipped.remove(&item.key);
                } else {
                    self.skipped.insert(item.key.clone(), skipped);
                }
                self.days.insert(item.key.clone(), item.days);
                self.sessions.insert(item.key, item.sessions);
            }
        }
    }

    pub fn forget(&mut self, remember: &[Remember]) {
        for item in remember {
            self.days.remove(&item.key);
            self.sessions.remove(&item.key);
            self.skipped.remove(&item.key);
        }
    }
}

pub struct Remember {
    key: String,
    days: HashMap<i64, PartDigest>,
    sessions: HashMap<String, PartDigest>,
    skipped_same: HashMap<i64, i64>,
}

pub fn contract_reports(reports: &[Value]) -> Result<Vec<crate::contract::Report>, serde_json::Error> {
    use serde::Deserialize;
    reports.iter().map(crate::contract::Report::deserialize).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn future_dated_counts_from_messages_and_cells_combine() {
        let now = 1_795_000_000_000i64;
        let states = vec![json!({
            "tool": "codex",
            "host": "ubuntu",
            "state": "ok",
            "lastScanAt": iso(now),
            "counts": {"futureDated": 2},
        })];
        let remote = vec![json!({
            "tool": "codex",
            "host": "ubuntu",
            "data": {
                "cells": [],
                "session": [],
                "futureDated": 3,
            }
        })];
        let scanner_owned = HashSet::from(["codex".to_owned()]);
        let local_complete = HashSet::new();
        let reports = build_activity_reports_owned(OwnedReportArgs {
            local: HashMap::new(),
            remote,
            states: &states,
            window_from_ms: now - 31 * DAY,
            now,
            local_complete: &local_complete,
            scanner_owned: &scanner_owned,
        });
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0]["counts"]["futureDated"], json!(5));
    }
}
