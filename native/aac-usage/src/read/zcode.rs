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

fn same_contents(prior: Option<&crate::prior::PriorPrint>, current: &Print) -> bool {
    let Some(prior) = prior else {
        return false;
    };
    prior.size().unwrap_or(0) == current.size
        && prior.wal_unread() == current.wal_unread.unwrap_or(false)
        && prior.mtime_ms().unwrap_or(0) == current.mtime_ms
        && prior.wal_size().unwrap_or(0) == current.wal_size.unwrap_or(0)
        && prior.wal_mtime_ms().unwrap_or(0) == current.wal_mtime_ms.unwrap_or(0)
}

fn covers_window(prior: Option<&crate::prior::PriorPrint>, current: &Print) -> bool {
    prior.is_some_and(|prior| {
        prior
            .sqlite_min_date_ms()
            .zip(current.sqlite_min_date_ms)
            .is_some_and(|(previous, cutoff)| previous <= cutoff)
    })
}

fn same(prior: Option<&crate::prior::PriorPrint>, current: &Print) -> bool {
    same_contents(prior, current)
        && covers_window(prior, current)
        && prior.is_some_and(crate::prior::PriorPrint::has_newest_usage_key)
        && !prior.is_some_and(crate::prior::PriorPrint::has_read_through_key)
}

fn open(db: &Path, immutable: bool, deadline: Instant) -> rusqlite::Result<Connection> {
    let connection = Connection::open_with_flags(
        super::sqlite::uri(db, immutable),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    connection.busy_timeout(Duration::from_secs(5))?;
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

fn prior_started_ms(mark: u64) -> i64 {
    let started = mark >> 22;
    if started >= 1_000_000_000 {
        started as i64
    } else {
        mark as i64
    }
}

fn scan_db(collector: &mut Collector, db: &Path, immutable: bool) -> &'static str {
    let filekey = util::filekey("zcode", db);
    let Some(mut current) = print_of(db) else {
        collector.read_failure("zcode", filekey);
        return "error";
    };
    if immutable && current.wal_size.unwrap_or(0) > 0 {
        collector.wal_unread = true;
        current.wal_unread = Some(true);
    }
    current.sqlite_min_date_ms = Some(collector.min_date_ms);
    let prior = collector.prior_print("zcode", &filekey);
    let contents_match = same_contents(prior, &current) && covers_window(prior, &current);
    let unchanged = same(prior, &current) && !collector.store_messages_unsent("zcode", &filekey);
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
             SUM(cache_creation_input_tokens), COUNT(*), session_id FROM model_usage WHERE started_at >= ? \
             GROUP BY model_id, provider_id, CAST(started_at / 3600000 AS INTEGER), session_id",
        )?;
        let rows = statement.query_map([collector.min_date_ms], |row| {
            (0..9)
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
        let raw_session = match &group[8] {
            Sql::Text(session) => Some(session.as_str()),
            _ => None,
        };
        let session = util::session_key("zcode", raw_session).unwrap_or_default();
        if !collector.add_many(
            "zcode",
            &filekey,
            &model,
            provider.as_deref(),
            &hour,
            &session,
            tokens,
            count as u64,
        ) {
            return "ok";
        }
    }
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
    if collector.messages_wanted && collector.capture.is_none() {
        if contents_match && !collector.store_messages_unsent("zcode", &filekey) {
            collector.carry_store_messages_sent("zcode", &filekey);
        } else {
            let window = (collector.min_date_ms + 3_599_999).div_euclid(3_600_000) * 3_600_000;
            let widened = collector.window_widened("zcode", &filekey);
            let prior_mark_raw = (!widened)
                .then(|| collector.store_message_mark("zcode", &filekey))
                .flatten();
            let prior_rowid = (!widened)
                .then(|| {
                    collector
                        .prior_print("zcode", &filekey)
                        .and_then(|prior| prior.zcode_msg_rowid())
                })
                .flatten();
            let (prior_mark, lookback) = match prior_mark_raw {
                Some((mark, complete)) => (prior_started_ms(mark), complete),
                None => (i64::MIN, false),
            };
            let floor = if lookback {
                prior_mark.saturating_sub(Collector::STORE_RESUME_LOOKBACK_MS)
            } else {
                prior_mark
            };
            let bound = floor.max(window);
            let resume_after_rowid = (!lookback && bound == floor).then_some(prior_rowid).flatten();
            let mut last_sent: Option<(i64, Option<i64>)> = None;
            let sent = (|| -> rusqlite::Result<bool> {
                let connection = open(db, immutable, collector.deadline())?;
                let has_rowid = connection.prepare("SELECT _rowid_ FROM model_usage LIMIT 0").is_ok();
                let sql = if has_rowid {
                    "SELECT session_id, model_id, provider_id, started_at, input_tokens, \
                     output_tokens, cache_read_input_tokens, cache_creation_input_tokens, _rowid_ \
                     FROM model_usage WHERE started_at >= ? \
                     ORDER BY started_at, _rowid_"
                } else {
                    "SELECT session_id, model_id, provider_id, started_at, input_tokens, \
                     output_tokens, cache_read_input_tokens, cache_creation_input_tokens, NULL \
                     FROM model_usage WHERE started_at >= ? \
                     ORDER BY started_at, session_id, model_id, provider_id, input_tokens, \
                     output_tokens, cache_read_input_tokens, cache_creation_input_tokens"
                };
                let mut statement = connection.prepare(sql)?;
                let mut rows = statement.query_map([bound], |row| {
                    (0..9)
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
                    if collector
                        .messages_before_ms
                        .is_some_and(|end| started < collector.min_date_ms || started >= end)
                    {
                        continue;
                    }
                    let counts: Vec<Option<f64>> = event[4..8].iter().map(number).collect();
                    if counts.iter().any(Option::is_none) {
                        continue;
                    }
                    let counts: Vec<u64> = counts.into_iter().map(|v| util::int_of(v.unwrap_or(0.0))).collect();
                    let tokens = [counts[0].saturating_sub(counts[2]), counts[1], counts[2], counts[3]];
                    let session = util::session_key("zcode", raw.as_deref());
                    let rowid = int(&event[8]);
                    let unit = format!(
                        "z:{}|{started}|{model}|{}|[{}, {}, {}, {}]",
                        raw.as_deref().unwrap_or(""),
                        provider.as_deref().unwrap_or(""),
                        tokens[0],
                        tokens[1],
                        tokens[2],
                        tokens[3]
                    );
                    let ordinal = seen.entry(unit.clone()).or_default();
                    let nth = *ordinal;
                    *ordinal += 1;
                    if let Some(after) = resume_after_rowid
                        && started == bound
                        && rowid.is_some_and(|id| id <= after)
                    {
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
                        return Ok(false);
                    }
                    if let Some(message) = collector.messages.get_mut(before) {
                        message.zcode_rowid = rowid;
                    }
                    last_sent = Some((started, rowid));
                }
                Ok(true)
            })();
            match sent {
                Ok(complete) => {
                    if collector.expired() {
                        collector.truncated = true;
                    }
                    if complete {
                        let next_mark = last_sent
                            .map_or(bound.max(prior_mark), |(at, _)| at.max(prior_mark))
                            .max(0) as u64;
                        collector.note_store_message_mark("zcode", &filekey, next_mark, true);
                        collector.set_pending("zcode", &filekey, |print| {
                            print.zcode_msg_rowid = None;
                        });
                    } else if let Some((at, rowid)) = last_sent {
                        collector.note_store_message_mark("zcode", &filekey, at.max(0) as u64, false);
                        collector.set_pending("zcode", &filekey, |print| {
                            print.zcode_msg_rowid = rowid;
                        });
                    } else if let Some((_, was_complete)) = prior_mark_raw {
                        let next_mark = prior_mark.max(0) as u64;
                        collector.set_pending("zcode", &filekey, |print| {
                            print.msg_through = Some(next_mark);
                            print.msg_head = was_complete.then(|| "dirty".to_string());
                            print.zcode_msg_rowid = (!was_complete).then_some(prior_rowid).flatten();
                        });
                    } else {
                        collector.note_store_message_mark("zcode", &filekey, 0, false);
                        collector.set_pending("zcode", &filekey, |print| {
                            print.zcode_msg_rowid = None;
                        });
                    }
                }
                Err(_) => {
                    if collector.expired() {
                        collector.truncated = true;
                    }
                    return "ok";
                }
            }
        }
    } else if !collector.messages_wanted {
        collector.carry_store_messages_dirty("zcode", &filekey);
    }
    collector.confirm_file("zcode", &filekey);
    "ok"
}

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
