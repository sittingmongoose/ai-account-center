use super::sqlite;
use crate::collector::{Collector, DevinCursor, MAX_MESSAGES};
use crate::discover::{Env, env_dir};
use crate::prior::PriorPrint;
use crate::util;
use rusqlite::types::Value as Sql;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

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

const REPLIES: &str = "SELECT m.session_id, \
     json_extract(m.chat_message, '$.message_id'), json_extract(m.chat_message, '$.metadata.request_id'), \
     json_extract(m.chat_message, '$.metadata.created_at'), m.created_at, \
     devin_node_time(m.created_at), \
     devin_reply_key(m.session_id, json_extract(m.chat_message, '$.message_id'), json_extract(m.chat_message, '$.metadata.request_id')), \
     json_extract(m.chat_message, '$.metadata.generation_model'), \
     json_extract(m.chat_message, '$.metadata.metrics.input_tokens'), \
     json_extract(m.chat_message, '$.metadata.metrics.output_tokens'), \
     json_extract(m.chat_message, '$.metadata.metrics.cache_read_tokens'), \
     json_extract(m.chat_message, '$.metadata.metrics.cache_creation_tokens'), \
     s.working_directory, s.model \
     FROM message_nodes m LEFT JOIN sessions s ON s.id = m.session_id \
     WHERE json_valid(m.chat_message) \
     AND (json_extract(m.chat_message, '$.metadata.metrics.output_tokens') IS NOT NULL \
       OR json_extract(m.chat_message, '$.metadata.metrics.input_tokens') IS NOT NULL \
       OR json_extract(m.chat_message, '$.role') = 'assistant') \
     ORDER BY 6, 7, m.rowid";

const NULL_REPLIES: &str = "SELECT m.session_id, \
     json_extract(m.chat_message, '$.message_id'), json_extract(m.chat_message, '$.metadata.request_id'), \
     json_extract(m.chat_message, '$.metadata.created_at'), m.created_at, \
     devin_reply_key(m.session_id, json_extract(m.chat_message, '$.message_id'), json_extract(m.chat_message, '$.metadata.request_id')), \
     json_extract(m.chat_message, '$.metadata.metrics.input_tokens'), \
     json_extract(m.chat_message, '$.metadata.metrics.output_tokens'), \
     json_extract(m.chat_message, '$.metadata.metrics.cache_read_tokens'), \
     json_extract(m.chat_message, '$.metadata.metrics.cache_creation_tokens') \
     FROM message_nodes m \
     WHERE json_valid(m.chat_message) \
     AND devin_node_time(m.created_at) = 0 \
     AND (json_extract(m.chat_message, '$.metadata.metrics.output_tokens') IS NOT NULL \
       OR json_extract(m.chat_message, '$.metadata.metrics.input_tokens') IS NOT NULL \
       OR json_extract(m.chat_message, '$.role') = 'assistant') \
     ORDER BY 6, m.rowid";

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

fn scan_null_digest(
    connection: &rusqlite::Connection,
    min_date_ms: i64,
    now_ms: i64,
) -> rusqlite::Result<Option<String>> {
    let mut statement = connection.prepare(NULL_REPLIES)?;
    let rows = statement.query_map([], |row| {
        let fields = (0..10)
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
        let (Some(at), Some(_), Some(_), Some(_), Some(_)) = (
            at,
            sqlite::count(&row[6]),
            sqlite::count(&row[7]),
            cache_count(&row[8]),
            cache_count(&row[9]),
        ) else {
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
    let Some(current) = sqlite::print_of(&db) else {
        collector.read_failure("devin", filekey);
        return "error";
    };
    let prior = collector.prior_print("devin", &filekey);
    let prior_next_key = prior.and_then(PriorPrint::devin_next_key);
    let prior_cut_overlap_ms = prior.and_then(PriorPrint::devin_cut_overlap_ms);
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
    if sqlite::note_db(collector, "devin", &filekey, current)
        && !needs_pending_dates
        && !upgrade_messages
        && !overflow_rewind
        && !null_rewind
    {
        sqlite::replay(collector, "devin", &filekey);
        collector.carry_store_messages_sent("devin", &filekey);
        save_message_state(
            collector,
            &filekey,
            prior_pending,
            prior_next_key,
            prior_cut_overlap_ms,
            prior_null,
            !legacy_clock,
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
                prior_pending,
                prior_next_key,
                prior_cut_overlap_ms,
                prior_null,
                !legacy_clock,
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
            || null_rewind);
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
        (0..14)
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
    let forward_active = emit_messages
        && (changed
            || legacy_clock
            || widened
            || prior_wal_unread
            || !prior_covers_window
            || collector.store_messages_unsent("devin", &filekey));
    let saved_floor = (prior_mark, prior_next_key.as_deref().unwrap_or(""));
    let forward_floor = if legacy_clock || widened {
        (0, "")
    } else if lookback {
        (overlap_floor_ms(prior_mark), "")
    } else if let Some(ms) = prior_cut_overlap_ms.filter(|_| changed || prior_wal_unread) {
        saved_floor.min((overlap_floor_ms(ms), ""))
    } else {
        saved_floor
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
    let mut last_forward_ms = None;
    let mut forward_first_unsent: Option<(u64, String)> = None;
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
        if streaming {
            pending.insert_with_node(key, at, node_opt);
            continue;
        }
        let owed = prior_pending.keys.contains_key(&key);
        let (Some(at), Some(input), Some(output), Some(read), Some(write)) = (
            at,
            sqlite::count(&reply[8]),
            sqlite::count(&reply[9]),
            cache_count(&reply[10]),
            cache_count(&reply[11]),
        ) else {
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
            .or_else(|| sqlite::text(&reply[13]))
            .unwrap_or_else(|| "unknown-devin-model".into());
        let model = util::clean_model(Some(&Value::String(raw_model))).unwrap_or_else(|| "unknown-devin-model".into());
        let tokens = [input, output, read, write];
        collector.add("devin", &filekey, &model, None, &hour, tokens, 0.0);
        if collector.row_cap {
            return "ok";
        }
        let session_key = util::session_key("devin", Some(&session));
        collector.sadd("devin", &filekey, session_key.as_deref(), &model, None, at, tokens, 0.0);
        collector.note_session("devin", &session, sqlite::text(&reply[12]));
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
        let is_forward = forward_active && (node_ms, key.as_str()) >= forward_floor;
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
                last_forward_ms = Some(node_ms);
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
    for at in incomplete.into_values() {
        unreadable.record(at);
    }
    unreadable.publish(collector, "devin", &filekey);
    if !emit_messages && messages_read {
        collector.carry_store_messages_sent("devin", &filekey);
        save_message_state(
            collector,
            &filekey,
            prior_pending,
            prior_next_key,
            prior_cut_overlap_ms,
            prior_null,
            !legacy_clock,
        );
        collector.confirm_file("devin", &filekey);
        return "ok";
    }
    if !messages_read {
        collector.note_store_message_mark("devin", &filekey, prior_mark, false);
        let overlap_ms = prior_cut_overlap_ms.filter(|_| !widened);
        let next_key = if overlap_ms.is_some() && forward_floor < saved_floor {
            collector.set_pending("devin", &filekey, |print| {
                print.msg_through = Some(forward_floor.0);
                print.msg_head = None;
            });
            None
        } else {
            prior_next_key
        };
        save_message_state(
            collector,
            &filekey,
            pending,
            next_key,
            overlap_ms,
            prior_null,
            !legacy_clock,
        );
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
    let (through, next_key, forward_complete) = if let Some((through, key)) = forward_first_unsent {
        (through, Some(key), false)
    } else if cut_forward || cut_pending {
        (prior_mark, prior_next_key, false)
    } else {
        (prior_mark.max(last_forward_ms.unwrap_or(0)), None, true)
    };
    collector.note_store_message_mark("devin", &filekey, through, forward_complete);
    let overlap_ms = prior_cut_overlap_ms
        .filter(|_| !forward_complete && !widened)
        .map(|ms| ms.max(last_forward_ms.unwrap_or(ms)));
    save_message_state(collector, &filekey, pending, next_key, overlap_ms, next_null, true);
    collector.confirm_file("devin", &filekey);
    "ok"
}

fn save_message_state(
    collector: &mut Collector,
    filekey: &str,
    pending: PendingMessages,
    next_key: Option<String>,
    cut_overlap_ms: Option<u64>,
    nulls: NullMessages,
    clock_ms: bool,
) {
    if pending.overflowed() {
        collector.usage_partial.insert("devin".into());
    }
    collector.set_pending("devin", filekey, |print| {
        print.devin_next_key = next_key;
        print.devin_cut_overlap_ms = cut_overlap_ms;
        print.devin_clock_ms = clock_ms;
        if !pending.is_empty() {
            print.devin_pending_messages = Some(Box::new(pending));
        }
        if !nulls.is_empty() {
            print.devin_null_messages = Some(Box::new(nulls));
        }
    });
}
