//! The usage record contract, `aac.usage-report.v1` (docs/store.md section 12): what a reader of one
//! tool's logs on one computer hands the store. Shared by the store and the log readers, so the
//! types are plain serde structs with camelCase names on the wire.
//!
//! A report is sent for every read, also a failed one: a failed read is a state and no cells, never
//! zero rows. A cell is the absolute totals of one UTC hour for one session, route, model, effort and
//! account, as the reader counts them now; the store replaces cells, it never adds a report to what
//! it holds, so reading the same logs again never double counts.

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
/// States a report may carry cells with.
pub const STATES_WITH_CELLS: [&str; 2] = ["ok", "partial"];
/// States a complete report may have.
pub const STATES_COMPLETE: [&str; 2] = ["ok", "no_usage"];
/// Where a root was found: a tool's default folder, an environment variable, the tool's own config,
/// a T3 or CCS instance home, an extra root the user named, a folder found by its files' shape
/// (`signature`), or an experiment folder (`experiment`, the background walk's PM-Experiments roots).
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
/// A root's own state may also say that it is a link the reader could not follow: its target is
/// there but cannot be read (`link_unreadable`), or is gone (`link_unreachable`). Root entries only;
/// a report's state stays one of `STATES`.
pub const ROOT_LINK_STATES: [&str; 2] = ["link_unreadable", "link_unreachable"];
/// The longest working folder a session may name (home as `~`), as the scanner bounds it.
pub const MAX_CWD_PATH: usize = 1024;
/// 3000-01-01T00:00:00Z: a newest-file time past it is not a time.
const MAX_MTIME_MS: u64 = 32_503_680_000_000;
pub const KINDS: [&str; 3] = ["live", "backfill", "import"];
pub const MAX_CELLS: usize = 200_000;
pub const MAX_MESSAGES: usize = 200_000;
pub const MAX_SESSIONS: usize = 20_000;
pub const MAX_ROOTS: usize = 64;
pub const MAX_PARTS: usize = 32;
pub const HOUR_MS: u64 = 3_600_000;
/// 2000-01-01T00:00:00Z: nothing older is a usage log of these tools.
pub const EARLIEST_MS: u64 = 946_684_800_000;
/// A record dated more than this after the store's clock is not written: a clock running ahead or a
/// bad log line would otherwise move the 72-hour settle line past now and freeze every live write.
pub const FUTURE_SLACK_MS: u64 = 5 * 60_000;
/// Cell quality flags (`quality` on the wire), kept with the cell for good.
pub const QUALITY_FLAGS: [&str; 1] = ["outputIncludesReasoningTwice"];
/// Bit of `QUALITY_FLAGS[0]`: the output count holds the reasoning tokens twice (the retired Codex
/// cache, docs/store.md 12.8). An upper bound, never split; input and cached input are exact.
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
    /// The newest log file's modification time: an ISO UTC time or epoch milliseconds.
    #[serde(default)]
    pub newest_mtime: Option<Mtime>,
    /// Records the reader left out because they were dated more than `FUTURE_SLACK_MS` after the
    /// time it read them. The store adds the cells it leaves out for the same reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub future_dated: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unmeasured_files: Option<u64>,
    /// A usage-shaped record the reader could not decode: the measured numbers stand, coverage is
    /// unverified (wave 82's `unreadUsage`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unread_usage: Option<bool>,
    /// The numbers include a date the reader estimated from a file time, never a logged event
    /// (wave 82's `estimatedClock`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_clock: Option<bool>,
    /// Records the reader could not read in a scan that still returned readable usage: the
    /// readable numbers stand, the source is partial, and the page names the count.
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

/// A file time as readers send it: an ISO UTC string (`2026-11-13T14:00:00Z`) or epoch milliseconds.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(untagged)]
pub enum Mtime {
    Ms(u64),
    Iso(String),
}

impl Mtime {
    /// Epoch milliseconds, or None for a string that is not an ISO UTC time or a time past 3000.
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
    /// First 16 hex of sha256("aac-root-v1:" + tool + ":" + origin + ":" + path with home as ~).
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
    /// UTC hour start, `2026-11-13T14:00:00Z`.
    pub hour: String,
    /// `sha256("aac-session-v1:" + tool + ":" + raw session id)`, first 16 hex; null when the reader
    /// cannot tie the row to a session.
    #[serde(default)]
    pub session_key: Option<String>,
    /// The full 64-hex hash of the same string, when the reader still had the raw id.
    #[serde(default)]
    pub session_hash: Option<String>,
    /// The logged route, lower case; empty when the log names none.
    #[serde(default)]
    pub route: String,
    /// The model as logged. Canonical id, family and catalog hash are resolved at query time.
    pub model_raw: String,
    /// Reserved: reasoning effort and how it is known (DATA-ARCHITECTURE identitySource words).
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub effort_source: Option<String>,
    /// The dashboard account identity (`accountAnalyticsIdentity`); never guessed.
    #[serde(default)]
    pub account_key: Option<String>,
    #[serde(default)]
    pub account_source: Option<String>,
    pub input_tokens: u64,
    /// Includes reasoning output.
    pub output_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cache_read_tokens: u64,
    /// Reserved: the reasoning part of `output_tokens` when the log reports it.
    #[serde(default)]
    pub reasoning_output_tokens: Option<u64>,
    /// The cost the tool itself logged for these events (OMP `usage.cost.total`); null when the log
    /// records none. Reported, never estimated.
    #[serde(default)]
    pub logged_cost_usd: Option<f64>,
    /// Computed by the server, not the reader: the API-equivalent estimate (the logged cost where
    /// there is one, the rest at list price) and its part priced at the unknown-model fallback
    /// rate. Null when not computed; the store prices such cells when it answers.
    #[serde(default)]
    pub cost_usd: Option<f64>,
    #[serde(default)]
    pub fallback_cost_usd: Option<f64>,
    /// Usage events in the cell; null when the reader cannot split its count.
    #[serde(default)]
    pub events: Option<u64>,
    /// Known flaws of the counts, from `QUALITY_FLAGS`; kept with the cell for good.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quality: Vec<String>,
}

impl Cell {
    /// The cell's quality flags as bits; None when one is unknown.
    pub fn quality_bits(&self) -> Option<u32> {
        let mut bits = 0;
        for flag in &self.quality {
            let i = QUALITY_FLAGS.iter().position(|f| f == flag)?;
            bits |= 1 << i;
        }
        Some(bits)
    }
}

/// Quality bits back to their flag words.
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
    /// Home written as `~` or `~/...`; a path in any other form is refused.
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
    /// The session's totals per route and model (at most 32).
    #[serde(default)]
    pub parts: Vec<SessionPart>,
    #[serde(default)]
    pub target: Option<String>,
    /// Reserved evidence: the working folder (an inferred join only). Threads, tasks, runs,
    /// projects and streams arrive as `aac.session-binding.v1` records, never on a session row.
    #[serde(default)]
    pub cwd: Option<Cwd>,
    /// Known flaws of the parts' counts, from `QUALITY_FLAGS`; kept with the session for good.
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

/// One usage event (section 1.4a of the design): the per-message record behind a cell. The
/// report's computer and tool plus `key` are its identity: `key` is the first 16 hex of
/// `sha256("aac-msg-v1:" + tool + ":" + message id)`, or of the source unit and byte offset
/// when the log has no message id, so the same event re-read is the same record and never
/// counts twice. A field the log does not carry is null, never invented.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    /// When the event happened, ISO UTC with milliseconds.
    pub at: String,
    pub key: String,
    #[serde(default)]
    pub session_key: Option<String>,
    /// The T3 thread the event belongs to, when the reader knows it.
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
    /// The cost the tool itself logged for this event; null when the log records none.
    #[serde(default)]
    pub logged_cost_usd: Option<f64>,
    /// The API-equivalent estimate, computed by the collector; null when not computed.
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
    pub counts: Option<Counts>,
    #[serde(default)]
    pub roots: Vec<Root>,
    #[serde(default)]
    pub cells: Vec<Cell>,
    #[serde(default)]
    pub sessions: Vec<Session>,
    #[serde(default)]
    pub messages: Vec<Message>,
    /// How the store treats it: `live` (default), `backfill` (a deep read: insert and raise only)
    /// or `import` (an old cache file: insert and raise only).
    #[serde(default)]
    pub kind: Option<String>,
    /// Sender's optimisation: UTC day numbers whose cells it left out because they did not change
    /// since its last accepted report. The store leaves those days alone.
    #[serde(default)]
    pub same_days: Vec<u32>,
}

/// `YYYY-MM-DDTHH:MM:SS[.fff]Z` to epoch milliseconds; anything else is None.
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

/// Days since 1970-01-01 of a civil date (Howard Hinnant's algorithm).
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Lower-case identifier: `[a-z0-9][a-z0-9_-]{0,31}`.
pub fn ident_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_')
}

/// A fixed cause word: `[a-z0-9_:.-]{1,64}`.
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

/// A persisted label: bounded, no control characters, nothing shaped like a credential.
pub fn label_ok(s: &str, max: usize) -> bool {
    // the shared AAC secret policy (docs/secret-policy.md): no credential and no email address
    !s.is_empty()
        && s.len() <= max
        && !s.chars().any(|c| c.is_control())
        && crate::secret_policy::find_secret(s).is_none()
}

fn route_ok(s: &str) -> bool {
    s.is_empty() || (s.len() <= 64 && label_ok(s, 64) && s == s.to_lowercase())
}

/// A cwd path names the reader's home: `~`, `~/...` (POSIX) or `~\...` (the Windows reader's own
/// tilde, as `discover::tilde` writes it). The contract carries no home pattern, so a bare
/// absolute path cannot be attributed to the reader's home; it is refused, never rewritten into a
/// different one. A `..` segment is refused for the same reason: a folder written under the home
/// cannot climb back out of it.
fn cwd_path_ok(s: &str) -> bool {
    (s == "~" || s.starts_with("~/") || s.starts_with("~\\")) && !s.split(['/', '\\']).any(|segment| segment == "..")
}

fn usd_ok(v: f64) -> bool {
    v.is_finite() && (0.0..=MAX_USD).contains(&v)
}

fn opt_usd_ok(v: Option<f64>) -> bool {
    v.map(usd_ok).unwrap_or(true)
}

/// USD to whole nano-dollars (exact comparisons, no float noise in the store).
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
        c.unmeasured_files,
        c.unreadable_records,
    ]
    .into_iter()
    .flatten()
    .all(|n| n <= MAX_FILE_COUNT)
        && c.newest_mtime.as_ref().map(|t| t.ms().is_some()).unwrap_or(true)
        && c.freshness.as_ref().is_none_or(Freshness::valid_clocks)
}

/// A report checked whole, with its times as milliseconds.
pub struct Checked<'a> {
    pub report: &'a Report,
    /// The read time, never later than the store's clock.
    pub read_at_ms: u64,
    pub cover_from_ms: Option<u64>,
    pub kind: &'static str,
    /// Each cell's hour start in ms, in the order of `report.cells`; None for a cell dated more
    /// than `FUTURE_SLACK_MS` after the store's clock, which is not written.
    pub cell_hours: Vec<Option<u64>>,
    /// Each cell's quality bits, in the same order.
    pub cell_quality: Vec<u32>,
    /// Each session's first and last ms, the last no later than the clock plus the slack; None
    /// for a session that starts after that.
    pub session_spans: Vec<Option<(u64, u64)>>,
    /// Each message's time in ms, in the order of `report.messages`; None for a message dated
    /// more than `FUTURE_SLACK_MS` after the store's clock, which is not written.
    pub message_ats: Vec<Option<u64>>,
    /// The reader's future-dated count plus the records of the cells left out here.
    pub future_dated: u64,
}

impl Report {
    /// Checks the whole report against the store's clock; any failure refuses all of it.
    pub fn check(&self) -> Result<Checked<'_>> {
        self.check_at(crate::engine::now_ms())
    }

    /// Checks the whole report against `now_ms`: the read time is clamped to it, and cells and
    /// sessions dated more than `FUTURE_SLACK_MS` after it are left out and counted.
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
                // a read time clamped to now pulls a later coverFrom back to its hour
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
            // a cell after the store's clock is left out below; one after its own read is refused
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
                // every record of the cell is dated after the slack: left out, and counted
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
            let Some(at) = parse_iso(&m.at) else {
                fail!("invalid", "a message time is not an ISO UTC time");
            };
            // a message after the store's clock is left out below; one after its own read
            // (past the hour its read started in) is refused, as a cell's hour is
            if at < EARLIEST_MS || (at <= limit && at > sent_at_ms + HOUR_MS) {
                fail!("invalid", "a message time is outside the read");
            }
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
            if at > limit {
                future_dated = future_dated.saturating_add(1);
                message_ats.push(None);
            } else {
                message_ats.push(Some(at));
            }
        }
        if self.same_days.len() > 4000 {
            fail!("invalid", "too many unchanged days");
        }
        Ok(Checked {
            report: self,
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

    /// A scanner's report (aac-usage-scan): roots by origin, link states, numeric file times, deep folders.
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
        // what stays refused: an unknown origin, a link state for a whole report, a folder past the
        // bound, a file time that is not a time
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
        // The contract carries no home pattern, so a bare absolute path cannot be attributed to
        // the reader's home; it is refused, never rewritten.
        assert!(scanner_report(|v| v["sessions"][0]["cwd"]["path"] = "/home/alice/projects/x".into()).is_err());
        assert!(scanner_report(|v| v["sessions"][0]["cwd"]["path"] = "C:\\Users\\alice\\projects\\x".into()).is_err());
        assert!(scanner_report(|v| v["sessions"][0]["cwd"]["path"] = "~".into()).is_ok());
        assert!(scanner_report(|v| v["sessions"][0]["cwd"]["path"] = "~/projects/aac".into()).is_ok());
        assert!(scanner_report(|v| v["sessions"][0]["cwd"] = serde_json::Value::Null).is_ok());
    }

    /// The Windows reader writes its own home as `~\...` (`discover::tilde` keeps the platform
    /// separator), so that form names the home too; and no folder climbs back out of the home with
    /// a `..` segment. Both halves were wrong: every Windows session's folder refused the whole
    /// report, while `~/../etc` was accepted and read as if it were inside the home.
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
        // a field the log does not carry stays out entirely (null), never invented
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
