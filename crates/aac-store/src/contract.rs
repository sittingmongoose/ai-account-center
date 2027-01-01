use crate::error::Result;
use crate::fail;
use serde::{Deserialize, Serialize};

pub const REPORT_SCHEMA: &str = "aac.usage-report.v1";
pub const STATES: [&str; 10] = [
    "ok",
    "no_usage",
    "partial",
    "cached",
    "scanning",
    "not_installed",
    "installed_no_logs",
    "unreadable",
    "no_reader",
    "scan_failed",
];
pub const STATES_WITH_CELLS: [&str; 2] = ["ok", "partial"];
pub const STATES_COMPLETE: [&str; 2] = ["ok", "no_usage"];
pub const ORIGINS: [&str; 8] = [
    "default",
    "env",
    "tool_config",
    "t3_instance",
    "ccs_instance",
    "extra",
    "signature",
    "experiment",
];
pub const ROOT_LINK_STATES: [&str; 2] = ["link_unreadable", "link_unreachable"];
pub const MAX_CWD_PATH: usize = 1024;
const MAX_MTIME_MS: u64 = 32_503_680_000_000;
pub const KINDS: [&str; 3] = ["live", "backfill", "import"];
pub const MAX_CELLS: usize = 200_000;
pub const MAX_MESSAGES: usize = 200_000;
pub const MAX_SESSIONS: usize = 20_000;
pub const MAX_ROOTS: usize = 64;
pub const MAX_PARTS: usize = 32;
pub const HOUR_MS: u64 = 3_600_000;
pub const EARLIEST_MS: u64 = 946_684_800_000;
pub const FUTURE_SLACK_MS: u64 = 5 * 60_000;
pub const QUALITY_FLAGS: [&str; 1] = ["outputIncludesReasoningTwice"];
pub const Q_OUTPUT_INCLUDES_REASONING_TWICE: u32 = 1;
pub const MAX_FILE_COUNT: u64 = 100_000_000;
pub const MAX_TOKENS: u64 = 1_000_000_000_000_000;
pub const MAX_USD: f64 = 1.0e9;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    #[serde(default)]
    pub roots: Option<u64>,
    #[serde(default)]
    pub files_found: Option<u64>,
    #[serde(default)]
    pub files_read: Option<u64>,
    #[serde(default)]
    pub files_failed: Option<u64>,
    #[serde(default)]
    pub newest_mtime: Option<Mtime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub future_dated: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unusable_messages: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unmeasured_files: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unread_usage: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_clock: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unreadable_records: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub freshness: Option<Freshness>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Freshness {
    pub state: FreshnessState,
    pub newest_data_ms: Option<u64>,
    pub newest_activity_ms: Option<u64>,
    pub activity_complete: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum FreshnessState {
    Current,
    Stale,
    Unknown,
}

impl Freshness {
    pub fn valid_clocks(&self) -> bool {
        [self.newest_data_ms, self.newest_activity_ms]
            .into_iter()
            .flatten()
            .all(|ms| ms <= MAX_MTIME_MS)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(untagged)]
pub enum Mtime {
    Ms(u64),
    Iso(String),
}

impl Mtime {
    pub fn ms(&self) -> Option<u64> {
        match self {
            Mtime::Ms(ms) => Some(*ms),
            Mtime::Iso(text) => parse_iso(text),
        }
        .filter(|ms| *ms <= MAX_MTIME_MS)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Root {
    pub root: String,
    pub origin: String,
    pub state: String,
    #[serde(default)]
    pub cause: Option<String>,
    #[serde(default)]
    pub counts: Option<Counts>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Cell {
    pub hour: String,
    #[serde(default)]
    pub session_key: Option<String>,
    #[serde(default)]
    pub session_hash: Option<String>,
    #[serde(default)]
    pub route: String,
    pub model_raw: String,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub effort_source: Option<String>,
    #[serde(default)]
    pub account_key: Option<String>,
    #[serde(default)]
    pub account_source: Option<String>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cache_read_tokens: u64,
    #[serde(default)]
    pub reasoning_output_tokens: Option<u64>,
    #[serde(default)]
    pub logged_cost_usd: Option<f64>,
    #[serde(default)]
    pub cost_usd: Option<f64>,
    #[serde(default)]
    pub fallback_cost_usd: Option<f64>,
    #[serde(default)]
    pub events: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quality: Vec<String>,
}

impl Cell {
    pub fn quality_bits(&self) -> Option<u32> {
        let mut bits = 0;
        for flag in &self.quality {
            let i = QUALITY_FLAGS.iter().position(|f| f == flag)?;
            bits |= 1 << i;
        }
        Some(bits)
    }
}

pub fn quality_words(bits: u32) -> Vec<String> {
    QUALITY_FLAGS
        .iter()
        .enumerate()
        .filter(|(i, _)| bits & (1 << i) != 0)
        .map(|(_, f)| f.to_string())
        .collect()
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Cwd {
    pub key: String,
    pub path: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SessionPart {
    #[serde(default)]
    pub route: String,
    pub model_raw: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cache_read_tokens: u64,
    #[serde(default)]
    pub logged_cost_usd: Option<f64>,
    #[serde(default)]
    pub cost_usd: Option<f64>,
    #[serde(default)]
    pub fallback_cost_usd: Option<f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub session_key: String,
    #[serde(default)]
    pub session_hash: Option<String>,
    pub first: String,
    pub last: String,
    #[serde(default)]
    pub parts: Vec<SessionPart>,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub cwd: Option<Cwd>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quality: Vec<String>,
}

impl Session {
    pub fn quality_bits(&self) -> Option<u32> {
        let mut bits = 0;
        for flag in &self.quality {
            bits |= 1 << QUALITY_FLAGS.iter().position(|f| f == flag)?;
        }
        Some(bits)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub at: String,
    pub key: String,
    #[serde(default)]
    pub session_key: Option<String>,
    #[serde(default)]
    pub thread: Option<String>,
    #[serde(default)]
    pub route: String,
    pub model_raw: String,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub effort_source: Option<String>,
    #[serde(default)]
    pub account_key: Option<String>,
    #[serde(default)]
    pub account_source: Option<String>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cache_read_tokens: u64,
    #[serde(default)]
    pub reasoning_output_tokens: Option<u64>,
    #[serde(default)]
    pub logged_cost_usd: Option<f64>,
    #[serde(default)]
    pub cost_usd: Option<f64>,
    #[serde(default)]
    pub fallback_cost_usd: Option<f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub schema: String,
    pub computer: String,
    pub tool: String,
    pub read_at: String,
    pub state: String,
    #[serde(default)]
    pub complete: bool,
    #[serde(default)]
    pub cover_from: Option<String>,
    #[serde(default)]
    pub cause: Option<String>,
    #[serde(default)]
    pub computer_answered: Option<bool>,
    #[serde(default)]
    pub counts: Option<Counts>,
    #[serde(default)]
    pub roots: Vec<Root>,
    #[serde(default)]
    pub cells: Vec<Cell>,
    #[serde(default)]
    pub sessions: Vec<Session>,
    #[serde(default)]
    pub messages: Vec<Message>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub same_days: Vec<u32>,
}

pub fn parse_iso(text: &str) -> Option<u64> {
    let b = text.as_bytes();
    if b.len() < 20 || *b.last()? != b'Z' {
        return None;
    }
    let num = |from: usize, len: usize| -> Option<u64> {
        let s = b.get(from..from + len)?;
        if !s.iter().all(|c| c.is_ascii_digit()) {
            return None;
        }
        std::str::from_utf8(s).ok()?.parse().ok()
    };
    if b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let (y, mo, d, h, mi, s) = (
        num(0, 4)?,
        num(5, 2)?,
        num(8, 2)?,
        num(11, 2)?,
        num(14, 2)?,
        num(17, 2)?,
    );
    let mut ms = 0;
    let rest = &b[19..b.len() - 1];
    if !rest.is_empty() {
        if rest[0] != b'.' || rest.len() < 2 || rest.len() > 10 || !rest[1..].iter().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let frac = std::str::from_utf8(&rest[1..]).ok()?;
        let padded = format!("{frac:0<3}");
        ms = padded[..3].parse().ok()?;
    }
    if !(1..=12).contains(&mo) || d == 0 || d > days_in_month(y, mo) || h > 23 || mi > 59 || s > 59 {
        return None;
    }
    let days = days_from_civil(y as i64, mo as u32, d as u32);
    if days < 0 {
        return None;
    }
    Some(days as u64 * 86_400_000 + h * HOUR_MS + mi * 60_000 + s * 1000 + ms)
}

fn days_in_month(y: u64, m: u64) -> u64 {
    match m {
        2 if (y.is_multiple_of(4) && !y.is_multiple_of(100)) || y.is_multiple_of(400) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

pub fn ident_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_')
}

pub fn cause_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_:.-".contains(&c))
}

pub fn hex16_ok(s: &str) -> bool {
    s.len() == 16 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

pub fn hex64_ok(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

pub fn label_ok(s: &str, max: usize) -> bool {
    !s.is_empty()
        && s.len() <= max
        && !s.chars().any(|c| c.is_control())
        && crate::secret_policy::find_secret(s).is_none()
}

fn route_ok(s: &str) -> bool {
    s.is_empty() || (s.len() <= 64 && label_ok(s, 64) && s == s.to_lowercase())
}

fn cwd_path_ok(s: &str) -> bool {
    (s == "~" || s.starts_with("~/") || s.starts_with("~\\")) && !s.split(['/', '\\']).any(|segment| segment == "..")
}

fn usd_ok(v: f64) -> bool {
    v.is_finite() && (0.0..=MAX_USD).contains(&v)
}

fn opt_usd_ok(v: Option<f64>) -> bool {
    v.map(usd_ok).unwrap_or(true)
}

pub fn nano(usd: f64) -> u64 {
    (usd * 1e9).round().max(0.0) as u64
}

fn counts_ok(c: &Counts) -> bool {
    [
        c.roots,
        c.files_found,
        c.files_read,
        c.files_failed,
        c.future_dated,
        c.unusable_messages,
        c.unmeasured_files,
        c.unreadable_records,
    ]
    .into_iter()
    .flatten()
    .all(|n| n <= MAX_FILE_COUNT)
        && c.newest_mtime.as_ref().map(|t| t.ms().is_some()).unwrap_or(true)
        && c.freshness.as_ref().is_none_or(Freshness::valid_clocks)
}

#[derive(Clone, Copy)]
pub(crate) struct MessageClock {
    limit: u64,
    sent_at_ms: u64,
}

impl MessageClock {
    pub(crate) fn message_at(&self, at: &str) -> Result<Option<u64>> {
        let Some(at) = parse_iso(at) else {
            fail!("invalid", "a message time is not an ISO UTC time");
        };
        if at < EARLIEST_MS || (at <= self.limit && at > self.sent_at_ms + HOUR_MS) {
            fail!("invalid", "a message time is outside the read");
        }
        Ok((at <= self.limit).then_some(at))
    }
}

pub struct Checked<'a> {
    pub report: &'a Report,
    pub(crate) clock: MessageClock,
    pub read_at_ms: u64,
    pub cover_from_ms: Option<u64>,
    pub kind: &'static str,
    pub cell_hours: Vec<Option<u64>>,
    pub cell_quality: Vec<u32>,
    pub session_spans: Vec<Option<(u64, u64)>>,
    pub message_ats: Vec<Option<u64>>,
    pub future_dated: u64,
}

impl Report {
    pub fn check(&self) -> Result<Checked<'_>> {
        self.check_at(crate::engine::now_ms())
    }

    pub fn check_at(&self, now_ms: u64) -> Result<Checked<'_>> {
        let limit = now_ms.saturating_add(FUTURE_SLACK_MS);
        if self.schema != REPORT_SCHEMA {
            fail!("invalid", "the report schema is not {REPORT_SCHEMA}");
        }
        if !ident_ok(&self.computer) || !ident_ok(&self.tool) {
            fail!("invalid", "computer and tool are lower-case identifiers");
        }
        let Some(sent_at_ms) = parse_iso(&self.read_at) else {
            fail!("invalid", "readAt is not an ISO UTC time");
        };
        let read_at_ms = sent_at_ms.min(now_ms);
        let clock = MessageClock { limit, sent_at_ms };
        if read_at_ms < EARLIEST_MS {
            fail!("invalid", "readAt is too old");
        }
        if !STATES.contains(&self.state.as_str()) {
            fail!("invalid", "unknown state {}", self.state);
        }
        if self.complete && !STATES_COMPLETE.contains(&self.state.as_str()) {
            fail!("invalid", "only an ok or no_usage read can be complete");
        }
        let kind = match self.kind.as_deref().unwrap_or("live") {
            "live" => "live",
            "backfill" => "backfill",
            "import" => "import",
            _ => fail!("invalid", "unknown report kind"),
        };
        if self.cause.as_deref().map(|c| !cause_ok(c)).unwrap_or(false) {
            fail!("invalid", "cause is a fixed word");
        }
        if self.counts.as_ref().map(|c| !counts_ok(c)).unwrap_or(false) {
            fail!("invalid", "counts are out of range");
        }
        if self.roots.len() > MAX_ROOTS {
            fail!("invalid", "too many roots");
        }
        for r in &self.roots {
            if !hex16_ok(&r.root)
                || !ORIGINS.contains(&r.origin.as_str())
                || !(STATES.contains(&r.state.as_str()) || ROOT_LINK_STATES.contains(&r.state.as_str()))
                || r.cause.as_deref().map(|c| !cause_ok(c)).unwrap_or(false)
                || r.counts.as_ref().map(|c| !counts_ok(c)).unwrap_or(false)
            {
                fail!("invalid", "a root entry is malformed");
            }
        }
        if !self.cells.is_empty() && !STATES_WITH_CELLS.contains(&self.state.as_str()) {
            fail!("invalid", "a {} read carries no cells", self.state);
        }
        if !self.messages.is_empty() && !STATES_WITH_CELLS.contains(&self.state.as_str()) {
            fail!("invalid", "a {} read carries no messages", self.state);
        }
        if self.cells.len() > MAX_CELLS || self.messages.len() > MAX_MESSAGES || self.sessions.len() > MAX_SESSIONS {
            fail!(
                "too_large",
                "a report holds at most {MAX_CELLS} cells, {MAX_MESSAGES} messages and {MAX_SESSIONS} sessions"
            );
        }
        let cover_from_ms = match &self.cover_from {
            Some(t) => match parse_iso(t) {
                Some(ms) if ms % HOUR_MS == 0 && ms <= sent_at_ms => Some(ms.min(read_at_ms - read_at_ms % HOUR_MS)),
                _ => fail!("invalid", "coverFrom is not an hour start at or before readAt"),
            },
            None => None,
        };
        if self.complete && cover_from_ms.is_none() {
            fail!("invalid", "a complete read names the hours it covers (coverFrom)");
        }
        let mut future_dated = self.counts.as_ref().and_then(|c| c.future_dated).unwrap_or(0);
        let mut cell_hours = Vec::with_capacity(self.cells.len());
        let mut cell_quality = Vec::with_capacity(self.cells.len());
        for c in &self.cells {
            let Some(h) = parse_iso(&c.hour).filter(|h| h % HOUR_MS == 0) else {
                fail!("invalid", "a cell hour is not a UTC hour start");
            };
            if h < EARLIEST_MS || (h <= limit && h > sent_at_ms + HOUR_MS) {
                fail!("invalid", "a cell hour is outside the read");
            }
            let Some(quality) = c.quality_bits().filter(|_| c.quality.len() <= QUALITY_FLAGS.len()) else {
                fail!("invalid", "a cell names an unknown quality flag");
            };
            if quality & Q_OUTPUT_INCLUDES_REASONING_TWICE != 0 && c.reasoning_output_tokens.is_some() {
                fail!("invalid", "output that counts reasoning twice has no reasoning split");
            }
            if c.session_key.as_deref().map(|s| !hex16_ok(s)).unwrap_or(false)
                || c.session_hash
                    .as_deref()
                    .map(|h| !hex64_ok(h) || Some(&h[..16]) != c.session_key.as_deref())
                    .unwrap_or(false)
                || !route_ok(&c.route)
                || !label_ok(&c.model_raw, 200)
                || c.effort.as_deref().map(|e| !ident_ok(e)).unwrap_or(false)
                || c.effort_source.as_deref().map(|e| !ident_ok(e)).unwrap_or(false)
                || c.account_key.as_deref().map(|a| !label_ok(a, 128)).unwrap_or(false)
                || c.account_source.as_deref().map(|e| !ident_ok(e)).unwrap_or(false)
            {
                fail!(
                    "invalid",
                    "a cell names a malformed session, route, model, effort or account"
                );
            }
            let tokens = [
                c.input_tokens,
                c.output_tokens,
                c.cache_creation_tokens,
                c.cache_read_tokens,
            ];
            if tokens.iter().any(|t| *t > MAX_TOKENS)
                || !opt_usd_ok(c.cost_usd)
                || !opt_usd_ok(c.fallback_cost_usd)
                || !opt_usd_ok(c.logged_cost_usd)
                || c.fallback_cost_usd.unwrap_or(0.0) > c.cost_usd.unwrap_or(f64::MAX) + 1e-9
                || c.reasoning_output_tokens.map(|r| r > c.output_tokens).unwrap_or(false)
                || c.events.map(|e| e > MAX_TOKENS).unwrap_or(false)
            {
                fail!("invalid", "a cell's counts or costs are out of range");
            }
            cell_quality.push(quality);
            if h > limit {
                future_dated = future_dated.saturating_add(c.events.unwrap_or(1).max(1));
                cell_hours.push(None);
            } else {
                cell_hours.push(Some(h));
            }
        }
        let mut session_spans = Vec::with_capacity(self.sessions.len());
        for s in &self.sessions {
            let (Some(first), Some(last)) = (parse_iso(&s.first), parse_iso(&s.last)) else {
                fail!("invalid", "a session's first and last are ISO UTC times");
            };
            if !hex16_ok(&s.session_key)
                || s.session_hash
                    .as_deref()
                    .map(|h| !hex64_ok(h) || h[..16] != s.session_key)
                    .unwrap_or(false)
                || first > last
                || first < EARLIEST_MS
                || s.parts.len() > MAX_PARTS
                || s.quality.len() > QUALITY_FLAGS.len()
                || s.quality_bits().is_none()
            {
                fail!("invalid", "a session is malformed");
            }
            for p in &s.parts {
                if !route_ok(&p.route)
                    || !label_ok(&p.model_raw, 200)
                    || [
                        p.input_tokens,
                        p.output_tokens,
                        p.cache_creation_tokens,
                        p.cache_read_tokens,
                    ]
                    .iter()
                    .any(|t| *t > MAX_TOKENS)
                    || !opt_usd_ok(p.cost_usd)
                    || !opt_usd_ok(p.fallback_cost_usd)
                    || !opt_usd_ok(p.logged_cost_usd)
                {
                    fail!("invalid", "a session part is malformed");
                }
            }
            if s.target.as_deref().map(|t| !label_ok(t, 32)).unwrap_or(false)
                || s.cwd
                    .as_ref()
                    .map(|c| !hex16_ok(&c.key) || !label_ok(&c.path, MAX_CWD_PATH) || !cwd_path_ok(&c.path))
                    .unwrap_or(false)
            {
                fail!("invalid", "a session's target or folder is malformed");
            }
            session_spans.push(if first > limit {
                None
            } else {
                Some((first, last.min(limit)))
            });
        }
        let mut message_ats = Vec::with_capacity(self.messages.len());
        for m in &self.messages {
            let at = clock.message_at(&m.at)?;
            if !hex16_ok(&m.key)
                || m.session_key.as_deref().map(|s| !hex16_ok(s)).unwrap_or(false)
                || m.thread.as_deref().map(|t| !label_ok(t, 128)).unwrap_or(false)
                || !route_ok(&m.route)
                || !label_ok(&m.model_raw, 200)
                || m.effort.as_deref().map(|e| !ident_ok(e)).unwrap_or(false)
                || m.effort_source.as_deref().map(|e| !ident_ok(e)).unwrap_or(false)
                || m.account_key.as_deref().map(|a| !label_ok(a, 128)).unwrap_or(false)
                || m.account_source.as_deref().map(|e| !ident_ok(e)).unwrap_or(false)
            {
                fail!(
                    "invalid",
                    "a message names a malformed key, session, thread, route, model, effort or account"
                );
            }
            if [
                m.input_tokens,
                m.output_tokens,
                m.cache_creation_tokens,
                m.cache_read_tokens,
            ]
            .iter()
            .any(|t| *t > MAX_TOKENS)
                || !opt_usd_ok(m.cost_usd)
                || !opt_usd_ok(m.fallback_cost_usd)
                || !opt_usd_ok(m.logged_cost_usd)
                || m.fallback_cost_usd.unwrap_or(0.0) > m.cost_usd.unwrap_or(f64::MAX) + 1e-9
                || m.reasoning_output_tokens.map(|r| r > m.output_tokens).unwrap_or(false)
            {
                fail!("invalid", "a message's counts or costs are out of range");
            }
            if at.is_none() {
                future_dated = future_dated.saturating_add(1);
            }
            message_ats.push(at);
        }
        if self.same_days.len() > 4000 {
            fail!("invalid", "too many unchanged days");
        }
        Ok(Checked {
            report: self,
            clock,
            read_at_ms,
            cover_from_ms,
            kind,
            cell_hours,
            cell_quality,
            session_spans,
            message_ats,
            future_dated,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scanner_report(edit: impl FnOnce(&mut serde_json::Value)) -> Result<()> {
        let mut v = serde_json::json!({
            "schema": REPORT_SCHEMA, "computer": "ubuntu", "tool": "codex", "readAt": "2026-11-13T14:00:00Z",
            "state": "ok", "complete": true, "coverFrom": "2026-10-13T14:00:00Z",
            "counts": { "roots": 3, "filesFound": 2, "filesRead": 2, "newestMtime": 1_794_578_000_000u64 },
            "roots": [
                { "root": "0123456789abcdef", "origin": "signature", "state": "ok",
                  "counts": { "filesFound": 1, "newestMtime": "2026-11-13T13:00:00Z" } },
                { "root": "1123456789abcdef", "origin": "experiment", "state": "ok", "counts": { "filesFound": 1, "newestMtime": null } },
                { "root": "2123456789abcdef", "origin": "default", "state": "link_unreachable" },
                { "root": "3123456789abcdef", "origin": "extra", "state": "link_unreadable" }
            ],
            "sessions": [{ "sessionKey": "0123456789abcdef", "first": "2026-11-13T12:00:00Z", "last": "2026-11-13T13:00:00Z",
                           "cwd": { "key": "fedcba9876543210", "path": format!("~/{}", "a".repeat(MAX_CWD_PATH - 2)) } }],
        });
        edit(&mut v);
        let report: Report =
            serde_json::from_value(v).map_err(|e| crate::error::Error::new("invalid", e.to_string()))?;
        report.check_at(1_794_578_400_000).map(|_| ())
    }

    #[test]
    fn a_scanner_report_is_accepted_with_its_origins_link_states_file_times_and_deep_folders() {
        scanner_report(|_| ()).unwrap();
        assert!(scanner_report(|v| v["roots"][0]["origin"] = "guess".into()).is_err());
        assert!(scanner_report(|v| v["state"] = "link_unreadable".into()).is_err());
        assert!(
            scanner_report(|v| v["sessions"][0]["cwd"]["path"] = format!("~/{}", "a".repeat(MAX_CWD_PATH)).into())
                .is_err()
        );
        assert!(scanner_report(|v| v["counts"]["newestMtime"] = "yesterday".into()).is_err());
        assert!(scanner_report(|v| v["counts"]["newestMtime"] = 99_999_999_999_999u64.into()).is_err());
        assert_eq!(Mtime::Ms(5).ms(), Some(5));
        assert_eq!(Mtime::Iso("1970-01-01T00:00:01Z".into()).ms(), Some(1000));
    }

    #[test]
    fn a_cwd_path_must_write_the_home_as_tilde() {
        assert!(scanner_report(|v| v["sessions"][0]["cwd"]["path"] = "/home/alice/projects/x".into()).is_err());
        assert!(scanner_report(|v| v["sessions"][0]["cwd"]["path"] = "C:\\Users\\alice\\projects\\x".into()).is_err());
        assert!(scanner_report(|v| v["sessions"][0]["cwd"]["path"] = "~".into()).is_ok());
        assert!(scanner_report(|v| v["sessions"][0]["cwd"]["path"] = "~/projects/aac".into()).is_ok());
        assert!(scanner_report(|v| v["sessions"][0]["cwd"] = serde_json::Value::Null).is_ok());
    }

    #[test]
    fn a_cwd_path_may_use_the_windows_tilde_and_never_climbs_out_of_the_home() {
        for ok in ["~", "~\\", "~\\AppData\\Local\\Temp\\x", "~/projects/aac", "~/a.b/c..d"] {
            assert!(
                scanner_report(|v| v["sessions"][0]["cwd"]["path"] = ok.into()).is_ok(),
                "{ok:?} names the home"
            );
        }
        for refused in ["~/../etc", "~\\..\\Windows", "~/a/../../b", "~/..", "~\\.."] {
            assert!(
                scanner_report(|v| v["sessions"][0]["cwd"]["path"] = refused.into()).is_err(),
                "{refused:?} climbs out of the home"
            );
        }
    }

    #[test]
    fn labels_follow_the_shared_secret_policy() {
        for ok in [
            "claude-opus-5-5",
            "gpt-5.6-sol",
            "claude-3-5-sonnet-v2@20241022",
            "anthropic/claude-sonnet-4.5",
            "codex",
            "~/projects/aac",
        ] {
            assert!(label_ok(ok, 200), "{ok}");
        }
        for bad in [
            "sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789",
            "ghp_abcdefghijklmnopqrstuvwxyz0123456789",
            "someone@example.com",
            "https://user:hunter2@internal/api",
        ] {
            assert!(!label_ok(bad, 200), "{bad}");
            assert!(crate::secret_policy::find_secret(bad).is_some(), "{bad}");
        }
        assert!(!label_ok("", 10) && !label_ok("a\nb", 10) && !label_ok("abcdef", 5));
    }

    #[test]
    fn a_report_may_carry_messages_with_their_correlation_keys() {
        let with = |edit: &dyn Fn(&mut serde_json::Value)| {
            scanner_report(|v| {
                v["messages"] = serde_json::json!([{
                    "at": "2026-11-13T13:00:00.500Z", "key": "0123456789abcdef",
                    "sessionKey": "0123456789abcdef", "thread": "8a4a1848-6fd0-46c4-b738-1179bd002b58",
                    "route": "", "modelRaw": "gpt-6",
                    "inputTokens": 10, "outputTokens": 5, "cacheCreationTokens": 0, "cacheReadTokens": 3,
                    "costUsd": 0.001,
                }]);
                edit(v);
            })
        };
        with(&|_| ()).unwrap();
        with(&|v| {
            v["messages"][0].as_object_mut().unwrap().remove("thread");
            v["messages"][0].as_object_mut().unwrap().remove("costUsd");
        })
        .unwrap();
        assert!(with(&|v| v["messages"][0]["key"] = "xyz".into()).is_err());
        assert!(with(&|v| v["messages"][0]["at"] = "soon".into()).is_err());
        assert!(with(&|v| v["messages"][0]["modelRaw"] = "someone@example.com".into()).is_err());
        assert!(
            with(&|v| v["state"] = "unreadable".into()).is_err(),
            "a failed read carries no messages"
        );
    }

    #[test]
    fn iso_round_trip() {
        assert_eq!(parse_iso("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso("2026-11-13T14:00:00Z"), Some(1_794_578_400_000));
        assert_eq!(parse_iso("2026-11-13T14:00:00.250Z"), Some(1_794_578_400_250));
        assert_eq!(parse_iso("2026-02-29T00:00:00Z"), None);
        assert!(parse_iso("2024-02-29T00:00:00Z").is_some());
        assert_eq!(parse_iso("2026-11-13 14:00"), None);
        assert_eq!(parse_iso("2026-11-13T14:00:00+01:00"), None);
    }
}
