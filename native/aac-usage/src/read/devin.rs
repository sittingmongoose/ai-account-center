use super::sqlite;
use crate::collector::{Collector, DevinCursor, MAX_MESSAGES};
use crate::discover::{Env, env_dir};
use crate::evidence::{Clock, Record};
use crate::prior::PriorPrint;
use crate::util;
use rusqlite::types::Value as Sql;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

pub const READER_REVISION: u16 = 1;

pub fn database(home: &Path, env: &Env) -> PathBuf {
    let xdg = env_dir(env, "XDG_DATA_HOME", home)
        .unwrap_or_else(|| home.join(".local").join("share"))
        .join("devin")
        .join("cli")
        .join("sessions.db");
    if xdg.exists() {
        return xdg;
    }
    crate::discover::windows_data_dirs(env, "devin")
        .into_iter()
        .map(|dir| dir.join("cli").join("sessions.db"))
        .find(|path| path.exists())
        .unwrap_or(xdg)
}

macro_rules! interrupted_columns {
    () => {
        "CASE WHEN json_extract(m.chat_message, '$.metadata.metrics.input_tokens') IS NULL \
         THEN m.chat_message -> '$.metadata.response_dimensions' END, \
         json_extract(m.chat_message, '$.metadata.finish_reason'), \
         m.chat_message -> '$.metadata.metrics.total_time_ms' "
    };
}

const REPLIES: &str = concat!(
    "SELECT m.session_id, \
     json_extract(m.chat_message, '$.message_id'), json_extract(m.chat_message, '$.metadata.request_id'), \
     json_extract(m.chat_message, '$.metadata.created_at'), m.created_at, \
     devin_node_time(m.created_at), \
     devin_reply_key(m.session_id, json_extract(m.chat_message, '$.message_id'), json_extract(m.chat_message, '$.metadata.request_id')), \
     json_extract(m.chat_message, '$.metadata.generation_model'), \
     json_extract(m.chat_message, '$.metadata.metrics.input_tokens'), \
     json_extract(m.chat_message, '$.metadata.metrics.output_tokens'), \
     json_extract(m.chat_message, '$.metadata.metrics.cache_read_tokens'), \
     json_extract(m.chat_message, '$.metadata.metrics.cache_creation_tokens'), ",
    interrupted_columns!(),
    ", s.working_directory, s.model \
     FROM message_nodes m LEFT JOIN sessions s ON s.id = m.session_id \
     WHERE json_valid(m.chat_message) \
     AND (json_extract(m.chat_message, '$.metadata.metrics.output_tokens') IS NOT NULL \
       OR json_extract(m.chat_message, '$.metadata.metrics.input_tokens') IS NOT NULL \
       OR json_extract(m.chat_message, '$.role') = 'assistant') \
     ORDER BY 6, 7, m.rowid"
);

const NULL_REPLIES: &str = concat!(
    "SELECT m.session_id, \
     json_extract(m.chat_message, '$.message_id'), json_extract(m.chat_message, '$.metadata.request_id'), \
     json_extract(m.chat_message, '$.metadata.created_at'), m.created_at, \
     devin_reply_key(m.session_id, json_extract(m.chat_message, '$.message_id'), json_extract(m.chat_message, '$.metadata.request_id')), \
     json_extract(m.chat_message, '$.metadata.metrics.input_tokens'), \
     json_extract(m.chat_message, '$.metadata.metrics.output_tokens'), \
     json_extract(m.chat_message, '$.metadata.metrics.cache_read_tokens'), \
     json_extract(m.chat_message, '$.metadata.metrics.cache_creation_tokens'), ",
    interrupted_columns!(),
    "FROM message_nodes m \
     WHERE json_valid(m.chat_message) \
     AND devin_node_time(m.created_at) = 0 \
     AND (json_extract(m.chat_message, '$.metadata.metrics.output_tokens') IS NOT NULL \
       OR json_extract(m.chat_message, '$.metadata.metrics.input_tokens') IS NOT NULL \
       OR json_extract(m.chat_message, '$.role') = 'assistant') \
     ORDER BY 6, m.rowid"
);

const MAX_PENDING_MESSAGES: usize = 4096;

pub fn overlap_floor_ms(anchor: u64) -> u64 {
    anchor.saturating_sub(Collector::STORE_RESUME_LOOKBACK_MS as u64)
}

fn valid_hex_key(key: &str) -> bool {
    key.len() == 16 && key.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn digest16(hasher: Sha256) -> String {
    let bytes = hasher.finalize();
    let mut text = String::with_capacity(16);
    for byte in &bytes[..8] {
        text.push_str(&format!("{byte:02x}"));
    }
    text
}

fn node_time_ms(node: &Sql, max_ms: i64) -> i64 {
    let ms = match node {
        Sql::Integer(v) if *v > 1_000_000_000_000 => *v,
        Sql::Integer(v) if *v > 0 => v.saturating_mul(1000),
        _ => return 0,
    };
    if ms <= max_ms { ms } else { 0 }
}

fn reply_key(session: &Sql, message_id: &Sql, request_id: &Sql) -> Option<String> {
    let session = sqlite::text(session)?;
    let id = sqlite::text(message_id).or_else(|| sqlite::text(request_id))?;
    Some(util::sha256_hex(format!("aac-msg-v1:devin:{session}:{id}").as_bytes())[..16].to_string())
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingMessages {
    keys: BTreeMap<String, Option<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    overflow_until_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    overflow_from_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    overflow_node_until_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    overflow_rescan: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    overflow_next_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    overflow_next_key: Option<String>,
}

impl PendingMessages {
    pub fn from_json(raw: &str) -> Self {
        let mut bounded = Self::default();
        if let Ok(source) = serde_json::from_str::<Self>(raw) {
            if source.overflowed() {
                bounded.note_overflow(
                    source.overflow_from_ms.unwrap_or(0),
                    source.overflow_until_ms.unwrap_or(i64::MAX),
                    source.overflow_node_until_ms,
                );
            }
            bounded.overflow_rescan = source.overflow_rescan;
            if let Some(ms) = source.overflow_next_ms {
                bounded.overflow_next_ms = Some(ms);
                bounded.overflow_next_key = source.overflow_next_key.filter(|k| valid_hex_key(k));
            }
            for (key, age) in source.keys {
                bounded.insert(key, age);
            }
        } else if let Ok(legacy) = serde_json::from_str::<Vec<String>>(raw) {
            for key in legacy {
                bounded.insert(key, None);
            }
        }
        bounded
    }

    pub fn merge(&mut self, other: Self) {
        if other.overflowed() {
            self.note_overflow(
                other.overflow_from_ms.unwrap_or(0),
                other.overflow_until_ms.unwrap_or(i64::MAX),
                other.overflow_node_until_ms,
            );
        }
        if let Some(ms) = other.overflow_next_ms {
            self.overflow_next_ms = Some(ms);
            self.overflow_next_key = other.overflow_next_key.filter(|k| valid_hex_key(k));
        } else if self.overflow_next_ms.is_some() {
            self.overflow_next_ms = None;
            self.overflow_next_key = None;
            self.overflow_rescan = true;
        }
        self.overflow_rescan |= other.overflow_rescan;
        for (key, age) in other.keys {
            self.insert(key, age);
        }
    }

    pub(crate) fn insert(&mut self, key: String, at: Option<i64>) {
        self.insert_with_node(key, at, None);
    }

    pub(crate) fn insert_with_node(&mut self, key: String, at: Option<i64>, node_ms: Option<i64>) {
        if !valid_hex_key(&key) {
            return;
        }
        if let Some(age) = self.keys.get_mut(&key) {
            *age = age.zip(at).map(|(old, new)| old.max(new));
        } else if self.keys.len() < MAX_PENDING_MESSAGES {
            self.keys.insert(key, at);
        } else {
            let first = node_ms.or(at).unwrap_or(0);
            let last = at.unwrap_or(i64::MAX);
            self.note_overflow(first, last, node_ms);
        }
    }

    pub(crate) fn retain_unsent(&mut self, key: &str, at: i64, node_ms: Option<u64>) -> bool {
        self.insert_with_node(key.to_owned(), Some(at), node_ms.map(|v| v as i64));
        let retained = self.keys.contains_key(key);
        self.overflow_rescan |= !retained;
        retained
    }

    pub(crate) fn rewind_overflow(&mut self, node_ms: u64, key: String) {
        if !valid_hex_key(&key) {
            return;
        }
        let keep_new = match (&self.overflow_next_ms, &self.overflow_next_key) {
            (Some(ms), Some(existing)) => (node_ms, key.as_str()) < (*ms, existing.as_str()),
            (Some(ms), None) => node_ms <= *ms,
            _ => true,
        };
        if keep_new {
            self.overflow_next_ms = Some(node_ms);
            self.overflow_next_key = Some(key);
        }
    }

    fn note_overflow(&mut self, first: i64, last: i64, node_last: Option<i64>) {
        self.overflow_from_ms = Some(self.overflow_from_ms.map_or(first, |previous| previous.min(first)));
        self.overflow_until_ms = self.overflow_until_ms.max(Some(last));
        if let Some(node) = node_last {
            self.overflow_node_until_ms = self.overflow_node_until_ms.max(Some(node));
        }
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty() && self.overflow_until_ms.is_none()
    }

    pub(crate) fn overflowed(&self) -> bool {
        self.overflow_until_ms.is_some()
    }

    pub(crate) fn needs_replay(&self) -> bool {
        self.overflow_rescan || self.overflow_next_ms.is_some()
    }

    pub fn prune(&mut self, cutoff: i64) {
        self.keys.retain(|_, at| at.is_none_or(|at| at >= cutoff));
        self.overflow_until_ms = self.overflow_until_ms.filter(|at| *at >= cutoff);
        if self.overflow_until_ms.is_none() {
            self.overflow_from_ms = None;
            self.overflow_node_until_ms = None;
            self.overflow_rescan = false;
            self.overflow_next_ms = None;
            self.overflow_next_key = None;
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NullMessages {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    next_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sweep_digest: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    rescan: bool,
}

impl NullMessages {
    pub fn from_json(raw: &str) -> Self {
        let Ok(source) = serde_json::from_str::<Self>(raw) else {
            return Self::default();
        };
        Self {
            digest: source.digest.filter(|k| valid_hex_key(k)),
            next_key: source.next_key.filter(|k| valid_hex_key(k)),
            sweep_digest: source.sweep_digest.filter(|k| valid_hex_key(k)),
            rescan: source.rescan,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.digest.is_none() && self.next_key.is_none() && self.sweep_digest.is_none() && !self.rescan
    }

    pub(crate) fn needs_replay(&self) -> bool {
        self.rescan || self.next_key.is_some()
    }

    pub(crate) fn rewind(&mut self, key: String) {
        if !valid_hex_key(&key) {
            return;
        }
        if self.sweep_digest.is_none() {
            self.sweep_digest = self.digest.take();
        } else {
            self.digest = None;
        }
        match &mut self.next_key {
            Some(existing) if key < *existing => *existing = key,
            None => self.next_key = Some(key),
            _ => {}
        }
    }

    pub(crate) fn note_rescan(&mut self) {
        self.digest = None;
        self.rescan = true;
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CutReplay {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forward_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forward_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub high_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_key: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rescan: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rescan_from_ms: Option<u64>,
}

impl CutReplay {
    pub fn from_json(raw: &str) -> Option<Self> {
        let source = serde_json::from_str::<Self>(raw).ok()?;
        let forward_ms = source.forward_ms;
        let forward_key = forward_ms.and(source.forward_key).filter(|key| valid_hex_key(key));
        let (from_ms, until_ms, until_key, at_ms, at_key) = match (source.from_ms, source.until_ms) {
            (Some(from), Some(until)) => {
                let until_key = source.until_key.filter(|key| valid_hex_key(key));
                let at_ms = source.at_ms;
                let at_key = at_ms.and(source.at_key).filter(|key| valid_hex_key(key));
                (Some(from), Some(until), until_key, at_ms, at_key)
            }
            _ => (None, None, None, None, None),
        };
        let rescan = source.rescan;
        let rescan_from_ms = rescan.then_some(source.rescan_from_ms).flatten();
        let cleaned = Self {
            forward_ms,
            forward_key,
            high_ms: source.high_ms,
            from_ms,
            until_ms,
            until_key,
            at_ms,
            at_key,
            rescan,
            rescan_from_ms,
        };
        (!cleaned.is_empty()).then_some(cleaned)
    }

    pub fn from_r73_cut(anchor_ms: u64, next_ms: u64, next_key: Option<String>) -> Self {
        let valid_key = next_key.filter(|key| valid_hex_key(key));
        Self {
            forward_ms: Some(next_ms),
            forward_key: valid_key.clone(),
            high_ms: Some(anchor_ms),
            from_ms: Some(overlap_floor_ms(anchor_ms)),
            until_ms: Some(next_ms),
            until_key: valid_key,
            at_ms: None,
            at_key: None,
            rescan: false,
            rescan_from_ms: None,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.forward_ms.is_none() && self.from_ms.is_none() && !self.rescan
    }

    pub fn r72_safe_floor_ms(&self) -> u64 {
        let mut floor = overlap_floor_ms(self.high_ms.unwrap_or(0));
        if let Some(ms) = self.forward_ms {
            floor = floor.min(ms);
        }
        if let Some(ms) = self.from_ms {
            floor = floor.min(ms);
        }
        if let Some(ms) = self.rescan_from_ms {
            floor = floor.min(ms);
        }
        floor
    }

    pub fn note_intervening_change(&mut self) {
        let high = self.high_ms.unwrap_or(0);
        let floor = overlap_floor_ms(high);
        let ceiling = match self.forward_ms {
            Some(ms) => (ms, self.forward_key.clone()),
            None => (high.saturating_add(1), None),
        };
        if self.at_ms.is_some() {
            self.rescan = true;
            let rescan_floor = self.from_ms.map_or(floor, |from| from.min(floor));
            self.rescan_from_ms = Some(self.rescan_from_ms.map_or(rescan_floor, |old| old.min(rescan_floor)));
            return;
        }
        let next_from = [Some(floor), self.from_ms, self.rescan_from_ms]
            .into_iter()
            .flatten()
            .min()
            .unwrap_or(floor);
        self.from_ms = Some(next_from);
        let widen_until = match self.until_ms {
            None => true,
            Some(old_ms) => {
                (old_ms, self.until_key.as_deref().unwrap_or("")) < (ceiling.0, ceiling.1.as_deref().unwrap_or(""))
            }
        };
        if widen_until {
            self.until_ms = Some(ceiling.0);
            self.until_key = ceiling.1;
        }
        self.at_ms = None;
        self.at_key = None;
        self.rescan = false;
        self.rescan_from_ms = None;
    }
}

#[derive(Clone, Debug)]
pub struct DevinCutPlan {
    pub filekey: String,
    pub prior_high_ms: u64,
    pub overlap_from_ms: Option<u64>,
    pub overlap_until_ms: Option<u64>,
    pub overlap_until_key: Option<String>,
    pub overlap_was_in_progress: bool,
    pub overlap_rescan_after: bool,
    pub overlap_rescan_from_ms: Option<u64>,
    pub changed: bool,
    pub widened: bool,
}

fn scan_null_digest(
    connection: &rusqlite::Connection,
    min_date_ms: i64,
    now_ms: i64,
) -> rusqlite::Result<Option<String>> {
    let mut statement = connection.prepare(NULL_REPLIES)?;
    let rows = statement.query_map([], |row| {
        let fields = (0..13)
            .map(|i| row.get::<_, Sql>(i))
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(fields)
    })?;
    let mut seen: HashSet<String> = HashSet::new();
    let mut hasher = Sha256::new();
    let mut count = 0usize;
    for row in rows {
        let row = row?;
        let Some(session) = sqlite::text(&row[0]) else {
            continue;
        };
        let at = epoch_ms(&row[3], &row[4]);
        if at.is_some_and(|at| at < min_date_ms) {
            continue;
        }
        if matches!(row[7], Sql::Null) {
            continue;
        }
        let Some(id) = sqlite::text(&row[1]).or_else(|| sqlite::text(&row[2])) else {
            continue;
        };
        let scoped = format!("{session}:{id}");
        if seen.contains(&scoped) {
            continue;
        }
        let (Some(at), ReplyUsage::Counted(_)) = (at, reply_usage(&row[6..13])) else {
            continue;
        };
        if util::hour_label(at, now_ms).is_none() {
            continue;
        }
        let key = sqlite::text(&row[5])
            .unwrap_or_else(|| util::sha256_hex(format!("aac-msg-v1:devin:{scoped}").as_bytes())[..16].to_string());
        seen.insert(scoped);
        hasher.update(key.as_bytes());
        hasher.update([0u8]);
        count += 1;
    }
    Ok((count > 0).then(|| digest16(hasher)))
}

fn epoch_ms(stamp: &Sql, node: &Sql) -> Option<i64> {
    if let Some(text) = sqlite::text(stamp)
        && let Some(ms) = util::iso_ms(&text)
    {
        return Some(ms);
    }
    match node {
        Sql::Integer(v) if *v > 1_000_000_000_000 => Some(*v),
        Sql::Integer(v) if *v > 0 => Some(*v * 1000),
        _ => None,
    }
}

fn cache_count(value: &Sql) -> Option<u64> {
    match value {
        Sql::Null => Some(0),
        other => sqlite::count(other),
    }
}

#[derive(Debug, PartialEq)]
enum ReplyUsage {
    Counted([u64; 4]),
    NoneRecorded,
    Unreadable,
}

fn reply_usage(fields: &[Sql]) -> ReplyUsage {
    let [input, output, raw_read, raw_write, dimensions, finish, total_time] = fields else {
        return ReplyUsage::Unreadable;
    };
    let (Some(read), Some(write)) = (cache_count(raw_read), cache_count(raw_write)) else {
        return ReplyUsage::Unreadable;
    };
    if let (Some(input), Some(output)) = (sqlite::count(input), sqlite::count(output)) {
        return ReplyUsage::Counted([input, output, read, write]);
    }
    let interrupted = matches!(input, Sql::Null) && matches!(finish, Sql::Null) && sqlite::count(output) == Some(0);
    if !interrupted || !finished_generation(total_time) {
        return ReplyUsage::Unreadable;
    }
    let Some(shown) = ShownUsage::of(dimensions) else {
        return ReplyUsage::Unreadable;
    };
    let read = match raw_read {
        Sql::Null => shown.cached_input.unwrap_or(0),
        _ => read,
    };
    match [shown.input.unwrap_or(0), shown.output.unwrap_or(0), read, write] {
        [0, 0, 0, 0] => ReplyUsage::NoneRecorded,
        tokens => ReplyUsage::Counted(tokens),
    }
}

fn finished_generation(total_time: &Sql) -> bool {
    let Sql::Text(raw) = total_time else {
        return false;
    };
    serde_json::from_str::<Value>(raw)
        .ok()
        .and_then(|value| value.as_f64())
        .is_some_and(|ms| ms.is_finite() && ms >= 0.0)
}

#[derive(Default)]
struct ShownUsage {
    input: Option<u64>,
    output: Option<u64>,
    cached_input: Option<u64>,
}

impl ShownUsage {
    fn of(dimensions: &Sql) -> Option<Self> {
        let raw = match dimensions {
            Sql::Null => return Some(Self::default()),
            Sql::Text(raw) => raw,
            _ => return None,
        };
        let items = match serde_json::from_str::<Value>(raw).ok()? {
            Value::Null => return Some(Self::default()),
            Value::Array(items) => items,
            _ => return None,
        };
        let mut shown = Self::default();
        for item in &items {
            let uid = item.as_object()?.get("uid")?.as_str()?;
            let slot = match uid {
                "input_tokens" => &mut shown.input,
                "output_tokens" => &mut shown.output,
                "cached_input_tokens" => &mut shown.cached_input,
                _ => continue,
            };
            if slot.is_some() {
                return None;
            }
            *slot = Some(token_count(item.get("kind")?.get("CumulativeMetric")?.get("value")?)?);
        }
        Some(shown)
    }
}

fn token_count(value: &Value) -> Option<u64> {
    match value {
        Value::Number(number) => number.as_u64().or_else(|| {
            number
                .as_f64()
                .filter(|count| count.is_finite() && *count >= 0.0 && count.fract() == 0.0 && *count < u64::MAX as f64)
                .map(|count| count as u64)
        }),
        _ => None,
    }
}

pub fn collect(collector: &mut Collector, home: &Path, env: &Env) -> &'static str {
    let db = database(home, env);
    let parent = db.parent().unwrap_or(&db).to_path_buf();
    collector.note_root("devin", &parent, "default");
    if collector.gate_files("devin", std::slice::from_ref(&db)).is_empty() {
        if let Some((state, cause)) = collector.root_failures.get(&("devin".to_string(), db.clone())).copied() {
            collector.root_failure("devin", &parent, state, cause);
        }
        return "not_installed";
    }
    collector.count_root(
        "devin",
        &util::realpath(db.parent().unwrap_or(&db)),
        std::slice::from_ref(&db),
    );
    let filekey = util::filekey("devin", &db);
    let prior = collector.prior_print("devin", &filekey);
    let Some(current) = sqlite::print_of(&db, prior) else {
        collector.read_failure("devin", filekey);
        return "error";
    };
    let prior_next_key = prior.and_then(PriorPrint::devin_next_key);
    let prior_cut_overlap_ms = prior.and_then(PriorPrint::devin_cut_overlap_ms);
    let prior_cut_replay = prior.and_then(PriorPrint::devin_cut_replay);
    let legacy_clock = !prior.is_some_and(PriorPrint::devin_clock_ms);
    let changed = !sqlite::same_contents(prior, &current);
    let needs_pending_dates = prior.is_some_and(PriorPrint::has_legacy_devin_pending_messages);
    let mut prior_pending = prior.map(PriorPrint::devin_pending_messages).unwrap_or_default();
    prior_pending.prune(collector.min_date_ms);
    let prior_null = prior.map(PriorPrint::devin_null_messages).unwrap_or_default();
    let prior_covers_window = prior.is_some_and(|print| {
        print
            .sqlite_min_date_ms()
            .is_some_and(|previous| previous <= collector.min_date_ms)
    });
    let prior_wal_unread = prior.is_some_and(PriorPrint::wal_unread);
    let upgrade_messages = legacy_clock && collector.messages_wanted;
    let messages_read = collector.messages_wanted && collector.capture.is_none();
    let overflow_rewind = prior_pending.needs_replay() && messages_read;
    let null_rewind = prior_null.needs_replay() && messages_read;
    let cut_rewind = (prior_cut_replay.is_some() || prior_cut_overlap_ms.is_some()) && messages_read;
    if sqlite::note_db(collector, "devin", &filekey, current)
        && !needs_pending_dates
        && !upgrade_messages
        && !overflow_rewind
        && !null_rewind
        && !cut_rewind
    {
        sqlite::replay(collector, "devin", &filekey);
        collector.carry_store_messages_sent("devin", &filekey);
        save_message_state(
            collector,
            &filekey,
            MessageState {
                pending: prior_pending,
                next_key: prior_next_key,
                cut_overlap_ms: prior_cut_overlap_ms,
                cut_replay: prior_cut_replay,
                nulls: prior_null,
                clock_ms: !legacy_clock,
            },
        );
        collector.confirm_file("devin", &filekey);
        return "ok";
    }
    let Some((connection, immutable)) = sqlite::open(&db, collector.deadline()) else {
        collector.read_failure("devin", filekey);
        return "error";
    };
    let wal_unread = immutable
        && collector
            .pending
            .get("devin")
            .and_then(|prints| prints.get(&filekey))
            .is_some_and(|print| print.wal_size.unwrap_or(0) > 0);
    if wal_unread {
        collector.kind_wal_unread.insert("devin".into());
        collector.set_pending("devin", &filekey, |print| print.wal_unread = Some(true));
    }
    let tables = sqlite::tables(&connection).unwrap_or_default();
    if !tables.iter().any(|t| t == "message_nodes") || !tables.iter().any(|t| t == "sessions") {
        collector.note_store_message_mark("devin", &filekey, 0, true);
        if wal_unread {
            save_message_state(
                collector,
                &filekey,
                MessageState {
                    pending: prior_pending,
                    next_key: prior_next_key,
                    cut_overlap_ms: prior_cut_overlap_ms,
                    cut_replay: prior_cut_replay,
                    nulls: prior_null,
                    clock_ms: !legacy_clock,
                },
            );
        }
        collector.confirm_file("devin", &filekey);
        return "ok";
    }
    let max_node_ms = collector.now_ms.saturating_add(3_600_000);
    if connection
        .create_scalar_function(
            "devin_node_time",
            1,
            rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
            move |context| Ok(node_time_ms(&context.get(0)?, max_node_ms)),
        )
        .is_err()
        || connection
            .create_scalar_function(
                "devin_reply_key",
                3,
                rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
                |context| Ok(reply_key(&context.get(0)?, &context.get(1)?, &context.get(2)?)),
            )
            .is_err()
    {
        collector.read_failure("devin", filekey);
        return "error";
    }
    let emit_messages = messages_read
        && (changed
            || legacy_clock
            || needs_pending_dates
            || prior_wal_unread
            || !prior_covers_window
            || collector.store_messages_unsent("devin", &filekey)
            || overflow_rewind
            || null_rewind
            || cut_rewind);
    let widened = collector.window_widened("devin", &filekey);
    let null_in_progress = prior_null.next_key.is_some();
    let null_pre_check = emit_messages
        && !null_in_progress
        && !prior_null.rescan
        && !legacy_clock
        && !widened
        && prior_null.digest.is_some();
    let null_pre_digest = if null_pre_check {
        match scan_null_digest(&connection, collector.min_date_ms, collector.now_ms) {
            Ok(digest) => Some(digest),
            Err(_) if collector.expired() => {
                collector.truncated = true;
                return "ok";
            }
            Err(_) => None,
        }
    } else {
        None
    };
    let null_active = emit_messages
        && (null_in_progress
            || prior_null.rescan
            || legacy_clock
            || widened
            || prior_null.digest.is_none()
            || null_pre_digest.as_ref().is_none_or(|found| *found != prior_null.digest));
    let null_floor = if widened {
        ""
    } else {
        prior_null.next_key.as_deref().unwrap_or("")
    };
    let null_rescan_after = null_in_progress && (prior_null.rescan || (changed && prior_null.sweep_digest.is_none()));
    let Ok(mut statement) = connection.prepare(REPLIES) else {
        collector.read_failure("devin", filekey);
        return "error";
    };
    let Ok(replies) = statement.query_map([], |row| {
        (0..17)
            .map(|i| row.get::<_, Sql>(i))
            .collect::<rusqlite::Result<Vec<_>>>()
    }) else {
        if collector.expired() {
            collector.truncated = true;
            return "ok";
        }
        collector.read_failure("devin", filekey);
        return "error";
    };
    let mut seen: HashSet<String> = HashSet::new();
    let mut incomplete: HashMap<String, Option<i64>> = HashMap::new();
    let mut unreadable = sqlite::Unreadable::default();
    let (saved_mark, lookback) = collector.store_message_mark("devin", &filekey).unwrap_or((0, false));
    let prior_mark = if legacy_clock && saved_mark < 1_000_000_000_000 {
        saved_mark.saturating_mul(1000)
    } else {
        saved_mark
    };
    let db_changed = changed || prior_wal_unread;
    let overlap_was_in_progress =
        !legacy_clock && !widened && prior_cut_replay.as_ref().is_some_and(|r| r.at_ms.is_some());
    let effective_replay = if legacy_clock || widened {
        None
    } else if let Some(mut replay) = prior_cut_replay.clone() {
        if db_changed || (replay.from_ms.is_none() && replay.rescan) {
            replay.note_intervening_change();
        }
        Some(replay)
    } else if let Some(anchor_ms) = prior_cut_overlap_ms {
        let mut replay = CutReplay::from_r73_cut(anchor_ms, prior_mark, prior_next_key.clone());
        if db_changed {
            replay.note_intervening_change();
        }
        Some(replay)
    } else {
        None
    };
    let forward_active = emit_messages
        && (changed
            || legacy_clock
            || widened
            || prior_wal_unread
            || !prior_covers_window
            || effective_replay.as_ref().is_some_and(|r| r.forward_ms.is_some())
            || (effective_replay.is_none() && collector.store_messages_unsent("devin", &filekey)));
    let (prior_high_ms, forward_floor, overlap_window, overlap_rescan_after, overlap_rescan_from_ms) =
        if legacy_clock || widened {
            (0, (0, String::new()), None, false, None)
        } else if let Some(replay) = &effective_replay {
            let high = replay.high_ms.unwrap_or(prior_mark);
            let floor = match replay.forward_ms {
                Some(ms) => (ms, replay.forward_key.clone().unwrap_or_default()),
                None => (high.saturating_add(1), String::new()),
            };
            let window = replay.from_ms.zip(replay.until_ms).map(|(from_ms, until_ms)| {
                let start = match replay.at_ms {
                    Some(ms) => (ms, replay.at_key.clone().unwrap_or_default()),
                    None => (from_ms, String::new()),
                };
                (from_ms, start, (until_ms, replay.until_key.clone().unwrap_or_default()))
            });
            let rescan_after = replay.rescan || (wal_unread && window.is_some());
            let rescan_from = replay.rescan_from_ms.or_else(|| {
                rescan_after.then(|| {
                    replay
                        .from_ms
                        .unwrap_or_else(|| overlap_floor_ms(high))
                        .min(overlap_floor_ms(high))
                })
            });
            (high, floor, window, rescan_after, rescan_from)
        } else if lookback {
            let window = (prior_mark > 0).then(|| {
                let from_ms = overlap_floor_ms(prior_mark);
                (
                    from_ms,
                    (from_ms, String::new()),
                    (prior_mark.saturating_add(1), String::new()),
                )
            });
            let rescan_after = wal_unread && window.is_some();
            let rescan_from = rescan_after.then(|| overlap_floor_ms(prior_mark));
            (
                prior_mark,
                (prior_mark.saturating_add(1), String::new()),
                window,
                rescan_after,
                rescan_from,
            )
        } else {
            (
                prior_mark,
                (prior_mark, prior_next_key.clone().unwrap_or_default()),
                None,
                false,
                None,
            )
        };
    let overflow_in_progress = prior_pending.overflow_next_ms.is_some();
    let overflow_active = emit_messages
        && prior_pending.overflowed()
        && (overflow_in_progress || prior_pending.overflow_rescan || changed);
    let overflow_floor: Option<(u64, String)> = if overflow_active {
        if let Some(next_ms) = prior_pending.overflow_next_ms {
            Some((next_ms, prior_pending.overflow_next_key.clone().unwrap_or_default()))
        } else {
            Some((prior_pending.overflow_from_ms.unwrap_or(0).max(0) as u64, String::new()))
        }
    } else {
        None
    };
    let overflow_ceil_ms = prior_pending
        .overflow_node_until_ms
        .or(prior_pending.overflow_until_ms)
        .unwrap_or(i64::MAX)
        .max(0) as u64;
    let overflow_rescan_after = (prior_pending.overflow_rescan && overflow_in_progress)
        || (changed && overflow_in_progress)
        || (wal_unread
            && prior_pending.overflowed()
            && (overflow_in_progress || prior_pending.overflow_rescan || changed));
    let remaining_messages = MAX_MESSAGES.saturating_sub(collector.messages.len());
    let replay_budget = if forward_active {
        remaining_messages / 2
    } else {
        remaining_messages
    };
    let mut replay_sent = 0usize;
    let mut overlap_sent = 0usize;
    let mut last_forward_ms = None;
    let mut forward_first_unsent: Option<(u64, String)> = None;
    let mut overlap_first_unsent: Option<(u64, String)> = None;
    let mut overflow_first_unsent: Option<(u64, String)> = None;
    let mut null_first_unsent: Option<String> = None;
    let mut cut_forward = false;
    let mut cut_pending = false;
    let mut null_hasher = Sha256::new();
    let mut null_count = 0usize;
    let mut pending = PendingMessages {
        keys: if wal_unread {
            prior_pending.keys.clone()
        } else {
            BTreeMap::new()
        },
        overflow_until_ms: prior_pending.overflow_until_ms,
        overflow_from_ms: prior_pending.overflow_from_ms,
        overflow_node_until_ms: prior_pending.overflow_node_until_ms,
        overflow_rescan: if !messages_read {
            prior_pending.overflow_rescan || (changed && prior_pending.overflowed())
        } else {
            false
        },
        overflow_next_ms: if !emit_messages {
            prior_pending.overflow_next_ms
        } else {
            None
        },
        overflow_next_key: if !emit_messages {
            prior_pending.overflow_next_key.clone()
        } else {
            None
        },
    };
    for reply in replies {
        let Ok(reply) = reply else {
            if collector.expired() {
                collector.truncated = true;
                return "ok";
            }
            collector.read_failure("devin", filekey);
            return "error";
        };
        let Some(session) = sqlite::text(&reply[0]) else {
            continue;
        };
        let at = epoch_ms(&reply[3], &reply[4]);
        if at.is_some_and(|at| at < collector.min_date_ms) {
            continue;
        }
        let node_ms = match &reply[5] {
            Sql::Integer(v) if *v > 0 => *v as u64,
            _ => 0,
        };
        let node_opt = (node_ms > 0).then_some(node_ms as i64);
        let streaming = matches!(reply[9], Sql::Null);
        let Some(id) = sqlite::text(&reply[1]).or_else(|| sqlite::text(&reply[2])) else {
            if !streaming {
                unreadable.record(at);
            }
            continue;
        };
        let scoped = format!("{session}:{id}");
        if seen.contains(&scoped) {
            continue;
        }
        let key = sqlite::text(&reply[6])
            .unwrap_or_else(|| util::sha256_hex(format!("aac-msg-v1:devin:{scoped}").as_bytes())[..16].to_string());
        collector.saw_records("devin", &filekey, &[key.as_str()]);
        if streaming {
            pending.insert_with_node(key, at, node_opt);
            continue;
        }
        let owed = prior_pending.keys.contains_key(&key);
        let usage = reply_usage(&reply[8..15]);
        if at.is_some() && usage == ReplyUsage::NoneRecorded {
            incomplete.remove(&scoped);
            pending.keys.remove(&key);
            continue;
        }
        let (Some(at), ReplyUsage::Counted(tokens)) = (at, usage) else {
            pending.insert_with_node(key, at, node_opt);
            incomplete
                .entry(scoped)
                .and_modify(|seen| *seen = seen.zip(at).map(|(a, b)| a.max(b)))
                .or_insert(at);
            continue;
        };
        let Some(hour) = util::hour_label(at, collector.now_ms) else {
            if owed {
                pending.insert_with_node(key, Some(at), node_opt);
            }
            continue;
        };
        incomplete.remove(&scoped);
        pending.keys.remove(&key);
        seen.insert(scoped);
        let raw_model = sqlite::text(&reply[7])
            .or_else(|| sqlite::text(&reply[16]))
            .unwrap_or_else(|| "unknown-devin-model".into());
        let model = util::clean_model(Some(&Value::String(raw_model))).unwrap_or_else(|| "unknown-devin-model".into());
        let session_key = util::session_key("devin", Some(&session));
        collector.usage(&Record {
            kind: "devin",
            filekey: &filekey,
            ids: &[key.as_str()],
            at,
            hour: &hour,
            model: &model,
            provider: None,
            session: session_key.as_deref(),
            tokens,
            cost: 0.0,
            clock: Clock::Verified,
            stamped: false,
            events: 1,
        });
        if collector.row_cap {
            return "ok";
        }
        collector.note_session("devin", Some(&filekey), &session, sqlite::text(&reply[15]));
        if node_ms == 0 {
            null_hasher.update(key.as_bytes());
            null_hasher.update([0u8]);
            null_count += 1;
        }
        if !emit_messages {
            if !messages_read && owed {
                pending.retain_unsent(&key, at, (node_ms > 0).then_some(node_ms));
            }
            continue;
        }
        if collector
            .messages_before_ms
            .is_some_and(|end| at < collector.min_date_ms || at >= end)
        {
            continue;
        }
        if node_ms == 0 {
            if null_active && key.as_str() >= null_floor {
                if replay_sent < replay_budget {
                    let before = collector.messages.len();
                    collector.message(
                        "devin",
                        &filekey,
                        key.clone(),
                        at,
                        session_key.as_deref(),
                        &model,
                        None,
                        tokens,
                        0.0,
                        None,
                    );
                    if let Some(message) = collector.messages.get_mut(before) {
                        message.devin_cursor = Some(DevinCursor::NullNode(key));
                        replay_sent += 1;
                        continue;
                    }
                }
                null_first_unsent.get_or_insert_with(|| key.clone());
                if owed {
                    pending.retain_unsent(&key, at, None);
                }
            } else if owed {
                let before = collector.messages.len();
                collector.message(
                    "devin",
                    &filekey,
                    key.clone(),
                    at,
                    session_key.as_deref(),
                    &model,
                    None,
                    tokens,
                    0.0,
                    None,
                );
                if let Some(message) = collector.messages.get_mut(before) {
                    message.devin_cursor = Some(DevinCursor::Pending(None));
                    continue;
                }
                pending.retain_unsent(&key, at, None);
                cut_pending = true;
            }
            continue;
        }
        let is_forward = forward_active && (node_ms, key.as_str()) >= (forward_floor.0, forward_floor.1.as_str());
        if is_forward {
            let before = collector.messages.len();
            collector.message(
                "devin",
                &filekey,
                key.clone(),
                at,
                session_key.as_deref(),
                &model,
                None,
                tokens,
                0.0,
                Some(node_ms),
            );
            if let Some(message) = collector.messages.get_mut(before) {
                message.devin_cursor = Some(DevinCursor::Forward(node_ms, key));
                last_forward_ms = Some(last_forward_ms.map_or(node_ms, |prev: u64| prev.max(node_ms)));
                continue;
            }
            forward_first_unsent.get_or_insert_with(|| (node_ms, key.clone()));
            cut_forward = true;
            if owed {
                pending.retain_unsent(&key, at, Some(node_ms));
            }
            continue;
        }
        if owed {
            let before = collector.messages.len();
            collector.message(
                "devin",
                &filekey,
                key.clone(),
                at,
                session_key.as_deref(),
                &model,
                None,
                tokens,
                0.0,
                None,
            );
            if let Some(message) = collector.messages.get_mut(before) {
                message.devin_cursor = Some(DevinCursor::Pending(Some(node_ms)));
                continue;
            }
            pending.retain_unsent(&key, at, Some(node_ms));
            cut_pending = true;
            continue;
        }
        let in_overlap = overlap_window.as_ref().is_some_and(|(_, start, until)| {
            (node_ms, key.as_str()) >= (start.0, start.1.as_str())
                && (node_ms, key.as_str()) < (until.0, until.1.as_str())
        });
        if in_overlap {
            if replay_sent < replay_budget {
                let before = collector.messages.len();
                collector.message(
                    "devin",
                    &filekey,
                    key.clone(),
                    at,
                    session_key.as_deref(),
                    &model,
                    None,
                    tokens,
                    0.0,
                    Some(node_ms),
                );
                if let Some(message) = collector.messages.get_mut(before) {
                    message.devin_cursor = Some(DevinCursor::OverlapReplay(node_ms, key));
                    replay_sent += 1;
                    overlap_sent += 1;
                    continue;
                }
            }
            overlap_first_unsent.get_or_insert((node_ms, key));
            continue;
        }
        if overflow_active
            && node_ms <= overflow_ceil_ms
            && overflow_floor
                .as_ref()
                .is_some_and(|floor| (node_ms, key.as_str()) >= (floor.0, floor.1.as_str()))
        {
            if replay_sent < replay_budget {
                let before = collector.messages.len();
                collector.message(
                    "devin",
                    &filekey,
                    key.clone(),
                    at,
                    session_key.as_deref(),
                    &model,
                    None,
                    tokens,
                    0.0,
                    None,
                );
                if let Some(message) = collector.messages.get_mut(before) {
                    message.devin_cursor = Some(DevinCursor::OverflowReplay(node_ms, key));
                    replay_sent += 1;
                    continue;
                }
            }
            overflow_first_unsent.get_or_insert((node_ms, key));
        }
    }
    collector.read_whole("devin", &filekey);
    for at in incomplete.into_values() {
        unreadable.record(at);
    }
    unreadable.publish(collector, "devin", &filekey);
    if !emit_messages && messages_read {
        collector.carry_store_messages_sent("devin", &filekey);
        save_message_state(
            collector,
            &filekey,
            MessageState {
                pending: prior_pending,
                next_key: prior_next_key,
                cut_overlap_ms: prior_cut_overlap_ms,
                cut_replay: prior_cut_replay,
                nulls: prior_null,
                clock_ms: !legacy_clock,
            },
        );
        collector.confirm_file("devin", &filekey);
        return "ok";
    }
    if !messages_read {
        let mut saved_replay = if widened { None } else { prior_cut_replay };
        if !widened
            && saved_replay.is_none()
            && let Some(anchor_ms) = prior_cut_overlap_ms
        {
            saved_replay = Some(CutReplay::from_r73_cut(anchor_ms, prior_mark, prior_next_key.clone()));
        }
        if let Some(replay) = &mut saved_replay {
            if db_changed || wal_unread {
                replay.note_intervening_change();
            }
            let floor = replay.r72_safe_floor_ms();
            collector.set_pending("devin", &filekey, |print| {
                print.msg_through = Some(floor);
                print.msg_head = None;
            });
            save_message_state(
                collector,
                &filekey,
                MessageState {
                    pending,
                    next_key: None,
                    cut_overlap_ms: None,
                    cut_replay: saved_replay,
                    nulls: prior_null,
                    clock_ms: !legacy_clock,
                },
            );
        } else {
            collector.note_store_message_mark("devin", &filekey, prior_mark, false);
            let next_key = (!widened).then_some(prior_next_key).flatten();
            save_message_state(
                collector,
                &filekey,
                MessageState {
                    pending,
                    next_key,
                    cut_overlap_ms: None,
                    cut_replay: None,
                    nulls: prior_null,
                    clock_ms: !legacy_clock,
                },
            );
        }
        collector.confirm_file("devin", &filekey);
        return "ok";
    }
    if let Some((next_ms, next_key)) = overflow_first_unsent {
        pending.overflow_next_ms = Some(next_ms);
        pending.overflow_next_key = Some(next_key);
        pending.overflow_rescan = overflow_rescan_after;
        collector.messages_cut = true;
    } else if overflow_rescan_after {
        pending.overflow_rescan = true;
        collector.messages_cut = true;
    }
    let current_null_digest = (null_count > 0).then(|| digest16(null_hasher));
    let next_null = if wal_unread {
        let mut kept = prior_null;
        if let Some(next_key) = null_first_unsent {
            kept.next_key = Some(next_key);
            kept.digest = None;
            kept.rescan = true;
            collector.messages_cut = true;
        }
        kept
    } else if null_count == 0 {
        NullMessages::default()
    } else if !null_active {
        prior_null
    } else if let Some(next_key) = null_first_unsent {
        collector.messages_cut = true;
        NullMessages {
            digest: None,
            next_key: Some(next_key),
            sweep_digest: prior_null.sweep_digest.or(current_null_digest),
            rescan: null_rescan_after,
        }
    } else if null_rescan_after
        || prior_null
            .sweep_digest
            .as_ref()
            .is_some_and(|expected| Some(expected) != current_null_digest.as_ref())
    {
        collector.messages_cut = true;
        NullMessages {
            digest: None,
            next_key: None,
            sweep_digest: None,
            rescan: true,
        }
    } else {
        NullMessages {
            digest: current_null_digest,
            next_key: None,
            sweep_digest: None,
            rescan: false,
        }
    };
    let new_high_ms = prior_high_ms.max(last_forward_ms.unwrap_or(0));
    let forward_next = forward_first_unsent.or_else(|| cut_forward.then(|| (forward_floor.0, forward_floor.1.clone())));
    let overlap_from_opt = overlap_window.as_ref().map(|(from, _, _)| *from);
    let overlap_until_opt = overlap_window
        .as_ref()
        .map(|(_, _, until)| (until.0, (!until.1.is_empty()).then(|| until.1.clone())));
    let (next_from_ms, next_until_ms, next_until_key, next_at_ms, next_at_key, next_rescan, next_rescan_from) =
        if let Some((o_ms, o_key)) = overlap_first_unsent {
            collector.messages_cut = true;
            let (until_ms, until_key) = overlap_until_opt
                .clone()
                .unwrap_or((new_high_ms.saturating_add(1), None));
            if overlap_sent > 0 || overlap_was_in_progress {
                (
                    overlap_from_opt,
                    Some(until_ms),
                    until_key,
                    Some(o_ms),
                    Some(o_key),
                    overlap_rescan_after,
                    overlap_rescan_from_ms,
                )
            } else {
                (overlap_from_opt, Some(until_ms), until_key, None, None, false, None)
            }
        } else if overlap_rescan_after {
            collector.messages_cut = true;
            let from = overlap_rescan_from_ms
                .unwrap_or_else(|| overlap_floor_ms(new_high_ms))
                .min(overlap_floor_ms(new_high_ms));
            let (until_ms, until_key) = match &forward_next {
                Some((ms, key)) => (*ms, (!key.is_empty()).then(|| key.clone())),
                None => (new_high_ms.saturating_add(1), None),
            };
            (Some(from), Some(until_ms), until_key, None, None, false, None)
        } else {
            (None, None, None, None, None, false, None)
        };
    let next_replay = if forward_next.is_some() || next_from_ms.is_some() {
        let (forward_ms, forward_key) = match forward_next {
            Some((ms, key)) => (Some(ms), (!key.is_empty()).then_some(key)),
            None => (None, None),
        };
        Some(CutReplay {
            forward_ms,
            forward_key,
            high_ms: Some(new_high_ms),
            from_ms: next_from_ms,
            until_ms: next_until_ms,
            until_key: next_until_key,
            at_ms: next_at_ms,
            at_key: next_at_key,
            rescan: next_rescan,
            rescan_from_ms: next_rescan_from,
        })
    } else {
        None
    };
    if let Some(replay) = &next_replay {
        collector.note_store_message_mark("devin", &filekey, replay.r72_safe_floor_ms(), false);
        save_message_state(
            collector,
            &filekey,
            MessageState {
                pending,
                next_key: None,
                cut_overlap_ms: None,
                cut_replay: next_replay,
                nulls: next_null,
                clock_ms: true,
            },
        );
    } else if cut_pending {
        collector.note_store_message_mark("devin", &filekey, new_high_ms, false);
        save_message_state(
            collector,
            &filekey,
            MessageState {
                pending,
                next_key: None,
                cut_overlap_ms: None,
                cut_replay: None,
                nulls: next_null,
                clock_ms: true,
            },
        );
    } else {
        collector.note_store_message_mark("devin", &filekey, new_high_ms, true);
        save_message_state(
            collector,
            &filekey,
            MessageState {
                pending,
                next_key: None,
                cut_overlap_ms: None,
                cut_replay: None,
                nulls: next_null,
                clock_ms: true,
            },
        );
    }
    collector.devin_cut_plan = Some(DevinCutPlan {
        filekey: filekey.clone(),
        prior_high_ms,
        overlap_from_ms: overlap_from_opt,
        overlap_until_ms: overlap_until_opt.as_ref().map(|(ms, _)| *ms),
        overlap_until_key: overlap_until_opt.and_then(|(_, key)| key),
        overlap_was_in_progress,
        overlap_rescan_after,
        overlap_rescan_from_ms,
        changed: db_changed || wal_unread,
        widened,
    });
    collector.confirm_file("devin", &filekey);
    "ok"
}

struct MessageState {
    pending: PendingMessages,
    next_key: Option<String>,
    cut_overlap_ms: Option<u64>,
    cut_replay: Option<CutReplay>,
    nulls: NullMessages,
    clock_ms: bool,
}

fn save_message_state(collector: &mut Collector, filekey: &str, state: MessageState) {
    if state.pending.overflowed() {
        collector.usage_partial.insert("devin".into());
    }
    collector.set_pending("devin", filekey, |print| {
        print.devin_next_key = state.next_key;
        print.devin_cut_overlap_ms = state.cut_overlap_ms;
        print.devin_cut_replay = state.cut_replay.filter(|replay| !replay.is_empty()).map(Box::new);
        print.devin_clock_ms = state.clock_ms;
        if !state.pending.is_empty() {
            print.devin_pending_messages = Some(Box::new(state.pending));
        }
        if !state.nulls.is_empty() {
            print.devin_null_messages = Some(Box::new(state.nulls));
        }
    });
}
