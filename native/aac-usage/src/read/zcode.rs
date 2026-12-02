//! zcode's SQLite database (`~/.zcode/cli/db/db.sqlite`): `model_usage` grouped by hour and by
//! session. Model names and integers only. The Python helper's `_scan_zcode_db`.

use crate::collector::{Collector, MAX_SROWS};
use crate::discover::Env;
use crate::util::{self, Print};
use rusqlite::{Connection, OpenFlags, types::Value as Sql};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn print_of(db: &Path) -> Option<Print> {
    let meta = fs::metadata(db).ok()?;
    let mut print = Print::plain(meta.len(), util::mtime_ms(&meta), String::new(), String::new());
    print.wal_size = Some(0);
    print.wal_mtime_ms = Some(0);
    if let Ok(wal) = fs::metadata(format!("{}-wal", util::path_text(db))) {
        print.wal_size = Some(wal.len());
        print.wal_mtime_ms = Some(util::mtime_ms(&wal));
    }
    Some(print)
}

fn same(prior: Option<&crate::prior::PriorPrint>, current: &Print) -> bool {
    let Some(prior) = prior else {
        return false;
    };
    prior.size().unwrap_or(0) == current.size
        && prior.has_newest_usage_key()
        && prior.wal_unread() == current.wal_unread.unwrap_or(false)
        && prior.mtime_ms().unwrap_or(0) == current.mtime_ms
        && prior.wal_size().unwrap_or(0) == current.wal_size.unwrap_or(0)
        && prior.wal_mtime_ms().unwrap_or(0) == current.wal_mtime_ms.unwrap_or(0)
}

fn open(db: &Path, immutable: bool, deadline: Instant) -> rusqlite::Result<Connection> {
    // The shared builder encodes `%` too (FIX-ROUND-BIG 11): `account%20one` is that folder, never
    // `account one`.
    let connection = Connection::open_with_flags(
        super::sqlite::uri(db, immutable),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    connection.busy_timeout(Duration::from_secs(5))?;
    // A long query is interrupted at the scan's deadline instead of holding the scan (Wonder L6).
    connection.progress_handler(20_000, Some(move || Instant::now() >= deadline));
    Ok(connection)
}

fn int(value: &Sql) -> Option<i64> {
    match value {
        Sql::Integer(v) => Some(*v),
        _ => None,
    }
}

fn number(value: &Sql) -> Option<f64> {
    // Python: _non_negative_number(value or 0): NULL reads 0; text is no number.
    match value {
        Sql::Null => Some(0.0),
        Sql::Integer(v) if *v >= 0 => Some(*v as f64),
        Sql::Real(v) if v.is_finite() && *v >= 0.0 => Some(*v),
        Sql::Real(v) if *v == 0.0 => Some(0.0),
        _ => None,
    }
}

fn text(value: &Sql) -> Option<Value> {
    match value {
        Sql::Text(text) => Some(Value::String(text.clone())),
        _ => None,
    }
}

/// A message resume mark packs the last sent row's `started_at` (milliseconds) above a count of
/// the rows already sent at that same millisecond. The count breaks the tie a bare timestamp
/// cannot: with more rows in one millisecond than the answer cap, an inclusive timestamp resume
/// would repeat the capped page forever. A release-66 mark holds only the timestamp (its shifted
/// value stays below `1_000_000_000`), so it decodes as itself with no tie.
const MSG_TIE_BITS: u32 = 22;
const MSG_TIE_MASK: u64 = (1 << MSG_TIE_BITS) - 1;

fn mark_of(started: i64, tie: u64) -> u64 {
    ((started.max(0) as u64) << MSG_TIE_BITS) | tie.min(MSG_TIE_MASK)
}

fn mark_split(mark: u64) -> (i64, u64) {
    let started = mark >> MSG_TIE_BITS;
    if started >= 1_000_000_000 {
        (started as i64, mark & MSG_TIE_MASK)
    } else {
        (mark as i64, 0)
    }
}

fn scan_db(collector: &mut Collector, db: &Path, immutable: bool) -> &'static str {
    let filekey = util::filekey("zcode", db);
    // Only probed databases reach here, so a print that cannot be taken is a named read
    // failure, never an absence (RECHECK-BIG-1 M3).
    let Some(mut current) = print_of(db) else {
        collector.read_failure("zcode", filekey);
        return "error";
    };
    if immutable && current.wal_size.unwrap_or(0) > 0 {
        // An immutable open never reads the write-ahead log.
        collector.wal_unread = true;
        current.wal_unread = Some(true);
    }
    let unchanged =
        same(collector.prior_print("zcode", &filekey), &current) && !collector.store_messages_unsent("zcode", &filekey);
    collector
        .pending
        .entry("zcode".into())
        .or_default()
        .insert(filekey.clone(), current);
    if unchanged {
        collector.carry_store_messages_sent("zcode", &filekey);
        collector.confirm_file("zcode", &filekey);
        return "ok";
    }
    let Ok(connection) = open(db, immutable, collector.deadline()) else {
        collector.read_failure("zcode", filekey);
        return "error";
    };
    let hourly: rusqlite::Result<Vec<Vec<Sql>>> = (|| {
        let mut statement = connection.prepare(
            "SELECT model_id, provider_id, CAST(started_at / 3600000 AS INTEGER) * 3600, \
             SUM(input_tokens), SUM(output_tokens), SUM(cache_read_input_tokens), \
             SUM(cache_creation_input_tokens), COUNT(*) FROM model_usage WHERE started_at >= ? \
             GROUP BY model_id, provider_id, CAST(started_at / 3600000 AS INTEGER)",
        )?;
        let rows = statement.query_map([collector.min_date_ms], |row| {
            (0..8)
                .map(|i| row.get::<_, Sql>(i))
                .collect::<rusqlite::Result<Vec<Sql>>>()
        })?;
        rows.collect()
    })();
    let Ok(groups) = hourly else {
        collector.read_failure("zcode", filekey);
        return "error";
    };
    for group in groups {
        if collector.expired() {
            collector.truncated = true;
            return "ok";
        }
        let Some(model) = text(&group[0]).and_then(|t| util::clean_model(Some(&t))) else {
            continue;
        };
        let provider = text(&group[1]).and_then(|t| util::clean_provider(Some(&t)));
        let Some(hour_seconds) = int(&group[2]) else {
            continue;
        };
        let epoch_ms = hour_seconds * 1000;
        if epoch_ms < collector.min_date_ms {
            continue;
        }
        let sums: Vec<Option<f64>> = group[3..7].iter().map(number).collect();
        if sums.iter().any(Option::is_none) {
            continue;
        }
        let sums: Vec<u64> = sums.into_iter().map(|v| util::int_of(v.unwrap_or(0.0))).collect();
        let Some(count) = int(&group[7]).filter(|c| *c > 0) else {
            continue;
        };
        let tokens = [sums[0].saturating_sub(sums[2]), sums[1], sums[2], sums[3]];
        let Some(hour) = util::hour_label(epoch_ms, collector.now_ms) else {
            continue;
        };
        if !collector.add_many(
            "zcode",
            &filekey,
            &model,
            provider.as_deref(),
            &hour,
            tokens,
            count as u64,
        ) {
            return "ok";
        }
    }
    // Sessions: the same integers by the log's own session id, with first and last event.
    let sessions: Vec<Vec<Sql>> = (|| -> rusqlite::Result<Vec<Vec<Sql>>> {
        let connection = open(db, immutable, collector.deadline())?;
        let mut statement = connection.prepare(
            "SELECT session_id, model_id, provider_id, MIN(started_at), MAX(started_at), \
             SUM(input_tokens), SUM(output_tokens), SUM(cache_read_input_tokens), \
             SUM(cache_creation_input_tokens), COUNT(*) FROM model_usage WHERE started_at >= ? \
             GROUP BY session_id, model_id, provider_id",
        )?;
        let rows = statement.query_map([collector.min_date_ms], |row| {
            (0..10)
                .map(|i| row.get::<_, Sql>(i))
                .collect::<rusqlite::Result<Vec<Sql>>>()
        })?;
        rows.collect()
    })()
    .unwrap_or_default();
    for group in sessions {
        if collector.expired() {
            collector.truncated = true;
            return "ok";
        }
        let raw = match &group[0] {
            Sql::Text(text) => Some(text.clone()),
            _ => None,
        };
        let session = util::session_key("zcode", raw.as_deref());
        let model = text(&group[1]).and_then(|t| util::clean_model(Some(&t)));
        let (Some(session), Some(model)) = (session, model) else {
            continue;
        };
        let provider = text(&group[2]).and_then(|t| util::clean_provider(Some(&t)));
        let (Some(first), Some(last)) = (int(&group[3]), int(&group[4])) else {
            continue;
        };
        if first < collector.min_date_ms || last < first {
            continue;
        }
        let sums: Vec<Option<f64>> = group[5..9].iter().map(number).collect();
        if sums.iter().any(Option::is_none) {
            continue;
        }
        let sums: Vec<u64> = sums.into_iter().map(|v| util::int_of(v.unwrap_or(0.0))).collect();
        let Some(count) = int(&group[9]).filter(|c| *c > 0) else {
            continue;
        };
        let tokens = [sums[0].saturating_sub(sums[2]), sums[1], sums[2], sums[3]];
        if let Some(raw) = raw.as_deref() {
            collector.note_session("zcode", raw, None);
        }
        if collector.srow_list.len() >= MAX_SROWS {
            collector.truncated = true;
            break;
        }
        if !collector.sadd_range(
            "zcode",
            &filekey,
            Some(&session),
            &model,
            provider.as_deref(),
            (first, last),
            tokens,
            0.0,
            count as u64,
        ) {
            break;
        }
    }
    // Per-message records: the same rows ungrouped, in a fixed order, from the resume mark.
    // The table names no row id, so an event's identity is its full tuple plus how many
    // identical tuples came before it; identical tuples share a started_at, so starting the
    // query at the mark keeps every tuple's ordinal (and key) the same. The window binds to
    // the cells' rule: the boundary hour the hour rows drop whole sends no messages either.
    if collector.messages_wanted && collector.capture.is_none() {
        let window = (collector.min_date_ms + 3_599_999).div_euclid(3_600_000) * 3_600_000;
        let (prior_mark, prior_tie, lookback) = match collector.store_message_mark("zcode", &filekey) {
            Some((mark, complete)) => {
                let (started, tie) = mark_split(mark);
                (started, tie, complete)
            }
            None => (i64::MIN, 0, false),
        };
        // Completed changed-store resumes look back 30 minutes so slower overlapping turns
        // stamped before the shared watermark still emit (Store key dedupe absorbs repeats).
        // Cap-cut resumes stay exact and inclusive at the mark, and count how many rows at that
        // millisecond were already sent so a tie larger than the answer cap still advances.
        let floor = if lookback {
            prior_mark.saturating_sub(Collector::STORE_RESUME_LOOKBACK_MS)
        } else {
            prior_mark
        };
        let bound = floor.max(window);
        let mut skip = if !lookback && bound == floor { prior_tie } else { 0 };
        // The last position sent, as (timestamp, rows sent at that timestamp).
        let mut mark = (bound, 0u64);
        // Streamed like Devin's replies: an ungrouped history is never held whole.
        let sent = (|| -> rusqlite::Result<bool> {
            let connection = open(db, immutable, collector.deadline())?;
            let mut statement = connection.prepare(
                "SELECT session_id, model_id, provider_id, started_at, input_tokens, \
                 output_tokens, cache_read_input_tokens, cache_creation_input_tokens \
                 FROM model_usage WHERE started_at >= ? \
                 ORDER BY started_at, session_id, model_id, provider_id, input_tokens, \
                 output_tokens, cache_read_input_tokens, cache_creation_input_tokens",
            )?;
            let mut rows = statement.query_map([bound], |row| {
                (0..8)
                    .map(|i| row.get::<_, Sql>(i))
                    .collect::<rusqlite::Result<Vec<Sql>>>()
            })?;
            let mut seen: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
            for event in &mut rows {
                let event = event?;
                if collector.expired() {
                    return Ok(false);
                }
                let raw = match &event[0] {
                    Sql::Text(text) => Some(text.clone()),
                    _ => None,
                };
                let Some(model) = text(&event[1]).and_then(|t| util::clean_model(Some(&t))) else {
                    continue;
                };
                let provider = text(&event[2]).and_then(|t| util::clean_provider(Some(&t)));
                let Some(started) = int(&event[3]) else {
                    continue;
                };
                if util::hour_label(started, collector.now_ms).is_none() {
                    continue;
                }
                let counts: Vec<Option<f64>> = event[4..8].iter().map(number).collect();
                if counts.iter().any(Option::is_none) {
                    continue;
                }
                let counts: Vec<u64> = counts.into_iter().map(|v| util::int_of(v.unwrap_or(0.0))).collect();
                let tokens = [counts[0].saturating_sub(counts[2]), counts[1], counts[2], counts[3]];
                let session = util::session_key("zcode", raw.as_deref());
                let unit = format!(
                    "z:{}|{started}|{model}|{}|[{}, {}, {}, {}]",
                    raw.as_deref().unwrap_or(""),
                    provider.as_deref().unwrap_or(""),
                    tokens[0],
                    tokens[1],
                    tokens[2],
                    tokens[3]
                );
                if started != mark.0 {
                    mark = (started, 0);
                }
                let ordinal = seen.entry(unit.clone()).or_default();
                let nth = *ordinal;
                *ordinal += 1;
                if skip > 0 && started == bound {
                    // Sent by an earlier cap-cut scan; the key's ordinal still advanced above.
                    skip -= 1;
                    mark.1 += 1;
                    continue;
                }
                let key = util::sha256_hex(format!("aac-msg-v1:zcode:{unit}|{nth}").as_bytes())[..16].to_string();
                let before = collector.messages.len();
                collector.message(
                    "zcode",
                    &filekey,
                    key,
                    started,
                    session.as_deref(),
                    &model,
                    provider.as_deref(),
                    tokens,
                    0.0,
                    u64::try_from(started).ok(),
                );
                if collector.messages.len() == before {
                    // The answer cap took this row: stop here; the mark below resumes at it.
                    return Ok(false);
                }
                mark.1 += 1;
            }
            Ok(true)
        })();
        match sent {
            Ok(complete) => {
                if collector.expired() {
                    collector.truncated = true;
                }
                // A complete send resumes by timestamp alone (with its lookback); only a cap-cut
                // mark needs the tie count.
                let next_mark = if complete {
                    mark_of(mark.0.max(prior_mark), 0)
                } else {
                    mark_of(mark.0, mark.1)
                };
                collector.note_store_message_mark("zcode", &filekey, next_mark, complete);
            }
            Err(_) => {
                // The grouped reads above already answered; a failed record read never
                // confirms the database, so it is read (and can send) again next scan.
                if collector.expired() {
                    collector.truncated = true;
                }
                return "ok";
            }
        }
    } else if !collector.messages_wanted {
        collector.carry_store_messages_dirty("zcode", &filekey);
    }
    collector.confirm_file("zcode", &filekey);
    "ok"
}

/// Python's `_collect_zcode`.
pub fn collect(collector: &mut Collector, home: &Path, env: &Env, immutable: bool, extra: &[PathBuf]) -> &'static str {
    let override_path = env
        .get("ZCODE_DB_PATH")
        .map(|v| v.trim())
        .filter(|v| crate::fsx::absolute_text(v));
    let db = match override_path {
        Some(path) => PathBuf::from(path),
        None => home.join(".zcode").join("cli").join("db").join("db.sqlite"),
    };
    let mut seen = std::collections::HashSet::new();
    let mut dbs = Vec::new();
    for (index, candidate) in std::iter::once(&db).chain(extra.iter()).enumerate() {
        let absolute = util::abspath(candidate);
        if seen.insert(absolute.clone()) {
            let origin = if index > 0 {
                "extra"
            } else if override_path.is_some() {
                "env"
            } else {
                "default"
            };
            collector.note_root("zcode", &absolute, origin);
            dbs.push(absolute);
        }
    }
    let mut states = Vec::new();
    // Each database is probed first (FIX-ROUND-BIG 9): one that does not answer, or is there but
    // cannot be read, is named on its root.
    // The probe is the first touch: even a link test would follow a linked folder above it.
    let answered = collector.gate_files("zcode", &dbs);
    for candidate in answered.into_iter().filter(|db| !crate::fsx::is_link(db)) {
        collector.count_root("zcode", &util::realpath(&candidate), std::slice::from_ref(&candidate));
        states.push(scan_db(collector, &candidate, immutable));
    }
    if states.is_empty() || states.iter().all(|s| *s == "not_installed") {
        "not_installed"
    } else if states.contains(&"error") {
        "error"
    } else {
        "ok"
    }
}
