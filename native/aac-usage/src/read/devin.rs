//! Devin CLI (DESIGN 16.3): `$XDG_DATA_HOME/devin/cli/sessions.db`, else
//! `~/.local/share/devin/cli/sessions.db`. One query over `message_nodes` selects, through
//! `json_extract` only, each reply's message and request ids, time, model and its four token counts
//! (`metadata.metrics`), with the session's working folder; message text, tool calls and extensions
//! stay inside SQLite. A reply is stored up to five times (copies when a conversation is
//! compacted): each counts once, by its message id (else its request id).

use super::sqlite;
use crate::collector::Collector;
use crate::discover::{Env, env_dir};
use crate::util;
use rusqlite::types::Value as Sql;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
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
    // A Windows install keeps the database under the profile folders instead (Argon L3).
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
     s.working_directory, s.model \
     FROM message_nodes m LEFT JOIN sessions s ON s.id = m.session_id \
     WHERE json_valid(m.chat_message) \
     AND json_extract(m.chat_message, '$.metadata.metrics.output_tokens') IS NOT NULL \
     ORDER BY m.created_at";

/// A reply's time: its own ISO stamp, else the node's epoch seconds (or milliseconds).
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

/// Devin's cache counters: the format leaves them out when there were none (on the VM, cache
/// creation is never logged and cache reads are missing on 168 of 3,584 replies), so a missing one
/// reads 0. Input and output are required: a reply without them is unreadable (FIX-ROUND-BIG 5).
fn cache_count(value: &Sql) -> Option<u64> {
    match value {
        Sql::Null => Some(0),
        other => sqlite::count(other),
    }
}

/// "not_installed" without the database, else "ok" (or "error" when it cannot be read).
pub fn collect(collector: &mut Collector, home: &Path, env: &Env) -> &'static str {
    let db = database(home, env);
    let parent = db.parent().unwrap_or(&db).to_path_buf();
    // Noted before its probe, so a probe failure is reported on this root (RECHECK-BIG-1 M3).
    collector.note_root("devin", &parent, "default");
    // Probed first (FIX-ROUND-BIG 9): a database that does not answer is named, never read.
    if collector.gate_files("devin", std::slice::from_ref(&db)).is_empty() {
        // The probe names the database; the report names its folder. Carry the cause over.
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
        // Probed readable above, so this is a read failure to name, not an absence (M3).
        collector.read_failure("devin", filekey);
        return "error";
    };
    if sqlite::note_db(collector, "devin", &filekey, current) {
        sqlite::replay(collector, "devin", &filekey);
        collector.carry_store_messages_sent("devin", &filekey);
        collector.confirm_file("devin", &filekey);
        return "ok";
    }
    let Some((connection, immutable)) = sqlite::open(&db, collector.deadline()) else {
        collector.read_failure("devin", filekey);
        return "error";
    };
    if immutable
        && collector
            .pending
            .get("devin")
            .and_then(|m| m.get(&filekey))
            .is_some_and(|p| p.wal_size.unwrap_or(0) > 0)
    {
        collector.kind_wal_unread.insert("devin".into());
        collector.set_pending("devin", &filekey, |print| print.wal_unread = Some(true));
    }
    let tables = sqlite::tables(&connection).unwrap_or_default();
    if !tables.iter().any(|t| t == "message_nodes") || !tables.iter().any(|t| t == "sessions") {
        collector.note_store_message_mark("devin", &filekey, 0, true);
        collector.confirm_file("devin", &filekey);
        return "ok";
    }
    // The rows are counted as they stream: a database with many replies is never collected into
    // one result set first (Astra L5). The shared open's progress handler stops the query at the
    // scan's deadline.
    let Ok(mut statement) = connection.prepare(REPLIES) else {
        collector.read_failure("devin", filekey);
        return "error";
    };
    let Ok(replies) = statement.query_map([], |row| -> rusqlite::Result<Vec<Sql>> {
        (0..12).map(|i| row.get::<_, Sql>(i)).collect()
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
    // Per-message sends resume from the last sent node's created_at (the query's order; the
    // message time itself may come from the reply's own stamp). Completed changed-store
    // resumes look back 30 minutes (matching seconds vs milliseconds) so streaming replies and
    // overlapping sessions still emit; cap-cut resumes stay exact and inclusive at the mark.
    // A window that moved earlier than the one the mark was chosen for re-reads every row in
    // the new window: the later mark must not gate replies it never covered.
    let widened = sqlite::window_widened(collector, "devin", &filekey);
    let (prior_mark, lookback) = collector
        .store_message_mark("devin", &filekey)
        .map(|(mark, complete)| (mark as i64, complete))
        .unwrap_or((i64::MIN, false));
    let floor = if widened {
        i64::MIN
    } else if lookback {
        let window = if prior_mark > 1_000_000_000_000 {
            Collector::STORE_RESUME_LOOKBACK_MS
        } else {
            Collector::STORE_RESUME_LOOKBACK_SECS
        };
        prior_mark.saturating_sub(window)
    } else {
        prior_mark
    };
    let mut mark = floor;
    let mut cut = false;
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
        // A record outside the requested window cannot make that window incomplete. An undated
        // record stays unreadable below because its window is unknown.
        let at = epoch_ms(&reply[3], &reply[4]);
        if at.is_some_and(|at| at < collector.min_date_ms) {
            continue;
        }
        let Some(id) = sqlite::text(&reply[1]).or_else(|| sqlite::text(&reply[2])) else {
            unreadable.record(at);
            continue;
        };
        // Fable L13: a reply is identified by its session and its id. Two sessions that reuse an
        // id are two replies, and a compaction copy inside one session is still one.
        let scoped = format!("{session}:{id}");
        if seen.contains(&scoped) {
            continue;
        }
        let (Some(at), Some(input), Some(output), Some(read), Some(write)) = (
            at,
            sqlite::count(&reply[6]),
            sqlite::count(&reply[7]),
            cache_count(&reply[8]),
            cache_count(&reply[9]),
        ) else {
            // Incomplete copies stay pending. A dated reply remains in range until its last
            // copy ages out, and an undated copy has no known expiry.
            incomplete
                .entry(scoped)
                .and_modify(|seen| *seen = seen.zip(at).map(|(a, b)| a.max(b)))
                .or_insert(at);
            continue;
        };
        let Some(hour) = util::hour_label(at, collector.now_ms) else {
            continue;
        };
        incomplete.remove(&scoped);
        seen.insert(scoped);
        let raw_model = sqlite::text(&reply[5])
            .or_else(|| sqlite::text(&reply[11]))
            .unwrap_or_else(|| "unknown-devin-model".into());
        let model = util::clean_model(Some(&Value::String(raw_model))).unwrap_or_else(|| "unknown-devin-model".into());
        // Devin's input_tokens holds no cache traffic (VM, deduplicated: 11.7M input, 181M cache reads).
        let tokens = [input, output, read, write];
        collector.add("devin", &filekey, &model, None, &hour, tokens, 0.0);
        // A row cap that drops a reply leaves the database unconfirmed (FIX-ROUND-BIG 5).
        if collector.row_cap {
            return "ok";
        }
        let session_key = util::session_key("devin", Some(&session));
        collector.sadd("devin", &filekey, session_key.as_deref(), &model, None, at, tokens, 0.0);
        collector.note_session("devin", &session, sqlite::text(&reply[10]));
        // Fable L13: the key carries the session as well as the message, so two sessions that
        // reuse a message id never collapse into one message.
        let node = match &reply[4] {
            Sql::Integer(value) => Some(*value),
            _ => None,
        };
        if collector.messages_wanted && collector.capture.is_none() && node.is_none_or(|value| value >= floor) {
            let key = util::sha256_hex(format!("aac-msg-v1:devin:{session}:{id}").as_bytes())[..16].to_string();
            let before = collector.messages.len();
            collector.message(
                "devin",
                &filekey,
                key,
                at,
                session_key.as_deref(),
                &model,
                None,
                tokens,
                0.0,
                node.and_then(|value| u64::try_from(value).ok()),
            );
            if collector.messages.len() > before {
                if let Some(value) = node {
                    mark = mark.max(value);
                }
            } else {
                cut = true;
            }
        }
    }
    for at in incomplete.into_values() {
        unreadable.record(at);
    }
    unreadable.publish(collector, "devin", &filekey);
    let next_mark = if !cut { mark.max(prior_mark) } else { mark };
    collector.note_store_message_mark("devin", &filekey, next_mark.max(0) as u64, !cut);
    collector.confirm_file("devin", &filekey);
    "ok"
}
