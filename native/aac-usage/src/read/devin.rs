use super::sqlite;
use crate::collector::Collector;
use crate::discover::{Env, env_dir};
use crate::prior::PriorPrint;
use crate::util;
use rusqlite::types::Value as Sql;
use serde::{Deserialize, Serialize};
use serde_json::Value;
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
     json_extract(m.chat_message, '$.metadata.generation_model'), \
     json_extract(m.chat_message, '$.metadata.metrics.input_tokens'), \
     json_extract(m.chat_message, '$.metadata.metrics.output_tokens'), \
     json_extract(m.chat_message, '$.metadata.metrics.cache_read_tokens'), \
     json_extract(m.chat_message, '$.metadata.metrics.cache_creation_tokens'), \
     s.working_directory, s.model, \
     CASE WHEN typeof(m.created_at) = 'integer' AND m.created_at > 0 THEN m.created_at ELSE 0 END, m.rowid \
     FROM message_nodes m LEFT JOIN sessions s ON s.id = m.session_id \
     WHERE json_valid(m.chat_message) \
     AND (json_extract(m.chat_message, '$.metadata.metrics.output_tokens') IS NOT NULL \
       OR json_extract(m.chat_message, '$.metadata.metrics.input_tokens') IS NOT NULL \
       OR json_extract(m.chat_message, '$.role') = 'assistant') \
     ORDER BY 13, m.rowid";

const MAX_PENDING_MESSAGES: usize = 4096;

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingMessages {
    keys: BTreeMap<String, Option<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    overflow_until_ms: Option<i64>,
}

impl PendingMessages {
    pub fn from_json(raw: &str) -> Self {
        let mut bounded = Self::default();
        if let Ok(source) = serde_json::from_str::<Self>(raw) {
            bounded.merge(source);
        } else if let Ok(legacy) = serde_json::from_str::<Vec<String>>(raw) {
            for key in legacy {
                bounded.insert(key, None);
            }
        }
        bounded
    }

    pub fn merge(&mut self, other: Self) {
        self.overflow_until_ms = self.overflow_until_ms.max(other.overflow_until_ms);
        for (key, age) in other.keys {
            self.insert(key, age);
        }
    }

    pub(crate) fn insert(&mut self, key: String, at: Option<i64>) {
        if key.len() != 16 || !key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return;
        }
        if let Some(age) = self.keys.get_mut(&key) {
            *age = age.zip(at).map(|(old, new)| old.max(new));
        } else if self.keys.len() < MAX_PENDING_MESSAGES {
            self.keys.insert(key, at);
        } else {
            self.overflow_until_ms = self.overflow_until_ms.max(Some(at.unwrap_or(i64::MAX)));
        }
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty() && self.overflow_until_ms.is_none()
    }

    pub(crate) fn overflowed(&self) -> bool {
        self.overflow_until_ms.is_some()
    }

    pub fn prune(&mut self, cutoff: i64) {
        self.keys.retain(|_, at| at.is_none_or(|at| at >= cutoff));
        self.overflow_until_ms = self.overflow_until_ms.filter(|at| *at >= cutoff);
    }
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
    let prior_row = prior.and_then(PriorPrint::devin_next_row);
    let needs_pending_dates = prior.is_some_and(PriorPrint::has_legacy_devin_pending_messages);
    let mut prior_pending = prior.map(PriorPrint::devin_pending_messages).unwrap_or_default();
    prior_pending.prune(collector.min_date_ms);
    if sqlite::note_db(collector, "devin", &filekey, current) && !needs_pending_dates {
        sqlite::replay(collector, "devin", &filekey);
        collector.carry_store_messages_sent("devin", &filekey);
        save_message_state(collector, &filekey, prior_pending, prior_row);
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
            save_message_state(collector, &filekey, prior_pending, prior_row);
        }
        collector.confirm_file("devin", &filekey);
        return "ok";
    }
    let Ok(mut statement) = connection.prepare(REPLIES) else {
        collector.read_failure("devin", filekey);
        return "error";
    };
    let Ok(replies) = statement.query_map([], |row| -> rusqlite::Result<(Vec<Sql>, (u64, i64))> {
        let fields = (0..12).map(|i| row.get::<_, Sql>(i)).collect::<rusqlite::Result<_>>()?;
        Ok((fields, (row.get(12)?, row.get(13)?)))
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
    let widened = collector.window_widened("devin", &filekey);
    let (prior_mark, lookback) = collector.store_message_mark("devin", &filekey).unwrap_or((0, false));
    let floor = if widened {
        (0, i64::MIN)
    } else if lookback {
        let window = if prior_mark > 1_000_000_000_000 {
            Collector::STORE_RESUME_LOOKBACK_MS
        } else {
            Collector::STORE_RESUME_LOOKBACK_SECS
        };
        (prior_mark.saturating_sub(window as u64), i64::MIN)
    } else {
        (prior_mark, prior_row.unwrap_or(i64::MIN))
    };
    let mut mark = prior_mark;
    let mut first_unsent = None;
    let mut cut = false;
    let mut pending = PendingMessages {
        keys: if wal_unread {
            prior_pending.keys.clone()
        } else {
            BTreeMap::new()
        },
        overflow_until_ms: prior_pending.overflow_until_ms,
    };
    for reply in replies {
        let Ok((reply, position)) = reply else {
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
        let streaming = matches!(reply[7], Sql::Null);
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
        let key = util::sha256_hex(format!("aac-msg-v1:devin:{scoped}").as_bytes())[..16].to_string();
        if streaming {
            pending.insert(key, at);
            continue;
        }
        let owed = prior_pending.keys.contains_key(&key);
        let (Some(at), Some(input), Some(output), Some(read), Some(write)) = (
            at,
            sqlite::count(&reply[6]),
            sqlite::count(&reply[7]),
            cache_count(&reply[8]),
            cache_count(&reply[9]),
        ) else {
            // Incomplete copies stay pending. A dated reply remains in range until its last
            // copy ages out, and an undated copy has no known expiry.
            pending.insert(key, at);
            incomplete
                .entry(scoped)
                .and_modify(|seen| *seen = seen.zip(at).map(|(a, b)| a.max(b)))
                .or_insert(at);
            continue;
        };
        let Some(hour) = util::hour_label(at, collector.now_ms) else {
            if owed {
                pending.insert(key, Some(at));
            }
            continue;
        };
        incomplete.remove(&scoped);
        pending.keys.remove(&key);
        seen.insert(scoped);
        let raw_model = sqlite::text(&reply[5])
            .or_else(|| sqlite::text(&reply[11]))
            .unwrap_or_else(|| "unknown-devin-model".into());
        let model = util::clean_model(Some(&Value::String(raw_model))).unwrap_or_else(|| "unknown-devin-model".into());
        let tokens = [input, output, read, write];
        collector.add("devin", &filekey, &model, None, &hour, tokens, 0.0);
        if collector.row_cap {
            return "ok";
        }
        let session_key = util::session_key("devin", Some(&session));
        collector.sadd("devin", &filekey, session_key.as_deref(), &model, None, at, tokens, 0.0);
        collector.note_session("devin", &session, sqlite::text(&reply[10]));
        let forward = position >= floor;
        if collector.messages_wanted && collector.capture.is_none() && (forward || owed) {
            let offset = forward.then_some(position.0);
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
                offset,
            );
            if let Some(message) = collector.messages.get_mut(before) {
                message.offset_tie = forward.then_some(position.1);
                if forward {
                    mark = mark.max(position.0);
                }
                continue;
            }
            if forward {
                first_unsent.get_or_insert(position);
            }
            cut = true;
        }
        if owed {
            pending.insert(key, Some(at));
        }
    }
    for at in incomplete.into_values() {
        unreadable.record(at);
    }
    unreadable.publish(collector, "devin", &filekey);
    let (through, next_row) = if let Some((through, row)) = first_unsent {
        (through, Some(row))
    } else if cut || !collector.messages_wanted {
        (prior_mark, prior_row)
    } else {
        (mark, None)
    };
    collector.note_store_message_mark("devin", &filekey, through, !cut);
    save_message_state(collector, &filekey, pending, next_row);
    collector.confirm_file("devin", &filekey);
    "ok"
}

fn save_message_state(collector: &mut Collector, filekey: &str, pending: PendingMessages, next_row: Option<i64>) {
    if pending.overflowed() {
        collector.usage_partial.insert("devin".into());
    }
    collector.set_pending("devin", filekey, |print| {
        print.devin_next_row = next_row;
        if !pending.is_empty() {
            print.devin_pending_messages = Some(Box::new(pending));
        }
    });
}
