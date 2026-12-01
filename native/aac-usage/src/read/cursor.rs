//! Cursor SDK run stores (DESIGN 16.2; CURSOR.md section 4): `<home>/.cursor/projects/*/
//! sdk-agent-store/*/index.db`, written by T3 Code's Cursor threads through Cursor's SDK. One query
//! over `runs` joined to `agents` selects only the run and agent ids, status, model, times, the six
//! `usage_json` numbers (through `json_extract`) and the agent's working folder.
//! `agents.metadata_json` (it holds a `blobEncryptionKey`), `agents.name` and every `run_events`
//! column are never selected, so they never reach this process. Raw ids stay here: sessions and
//! messages travel as hashes.

use super::sqlite;
use crate::collector::Collector;
use crate::util;
use rusqlite::types::Value as Sql;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub const MAX_PROJECTS: usize = 4096;
pub const MAX_STORES_PER_PROJECT: usize = 256;
pub const MAX_STORES: usize = 2048;

/// Sub-folders of `base` by name, at most `limit`; links count only when they stay inside `base`.
/// The third value names failed listings or metadata filters (NotFound is simply absent):
/// an enumeration error is named, never an empty success (RECHECK-BIG-1 M3).
fn folders(base: &Path, limit: usize) -> (Vec<PathBuf>, bool, Vec<PathBuf>) {
    let entries = match std::fs::read_dir(base) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return (Vec::new(), false, Vec::new()),
        Err(_) => return (Vec::new(), false, vec![base.to_path_buf()]),
    };
    let mut names: Vec<String> = Vec::new();
    let mut failures = Vec::new();
    for entry in entries {
        match entry {
            Ok(entry) => {
                if names.len() > limit {
                    break;
                }
                names.push(entry.file_name().to_string_lossy().into_owned());
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => failures.push(base.to_path_buf()),
        }
    }
    let cut = names.len() > limit;
    names.sort();
    names.truncate(limit);
    let found = names
        .into_iter()
        .map(|name| base.join(name))
        .filter(|path| match crate::fsx::metadata(path) {
            Ok(meta) => meta.is_dir() && (!crate::fsx::is_link(path) || crate::fsx::link_inside(path, base).is_some()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(_) => {
                failures.push(path.clone());
                false
            }
        })
        .collect();
    (found, cut, failures)
}

/// Every run store under a home's `.cursor/projects`, bounded: the stores, whether a bound cut
/// the list, and the folders that could not be listed (RECHECK-BIG-1 M3).
pub fn stores(home: &Path) -> (Vec<PathBuf>, bool, Vec<PathBuf>) {
    let projects_dir = home.join(".cursor").join("projects");
    let (projects, mut cut, mut failures) = folders(&projects_dir, MAX_PROJECTS);
    let mut found = Vec::new();
    for project in projects {
        let store_base = project.join("sdk-agent-store");
        let (agents, cut_here, failed) = folders(&store_base, MAX_STORES_PER_PROJECT);
        cut |= cut_here;
        failures.extend(failed);
        for store in agents {
            let db = store.join("index.db");
            match crate::fsx::metadata(&db) {
                Ok(meta) if meta.is_file() => {
                    found.push(db);
                    if found.len() >= MAX_STORES {
                        return (found, true, failures);
                    }
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => failures.push(store),
            }
        }
    }
    (found, cut, failures)
}

/// The run's four disjoint token kinds (input, output, cache read, cache write) by the run's own
/// convention (CURSOR.md 2.3): `total = input + output` means cache reads and writes are inside
/// `input`; `total = input + output + cacheRead + cacheWrite` means they are outside. Neither: None
/// (the run is counted as unreadable). Never decided by date or SDK version.
pub fn tokens(input: u64, output: u64, read: u64, write: u64, total: Option<u64>) -> Option<[u64; 4]> {
    let inside = input.checked_add(output)?;
    let outside = inside.checked_add(read)?.checked_add(write)?;
    match total {
        Some(total) if total == inside => Some([input.checked_sub(read)?.checked_sub(write)?, output, read, write]),
        Some(total) if total == outside => Some([input, output, read, write]),
        // Without a total the two conventions agree only when there is no cache traffic.
        None if read == 0 && write == 0 => Some([input, output, 0, 0]),
        _ => None,
    }
}

/// Runs read per store per scan. A store with more is paged: the next scan reads on from the
/// last run counted (Astra M6), so rows past the cap are reached instead of the store restarting
/// at its first row every time. Row ids are SQLite's own and stable in an append-only store.
pub const RUN_PAGE: usize = 4_000;

const RUNS: &str = "SELECT r.rowid, r.run_id, r.agent_id, r.model, r.started_at, r.finished_at, \
     json_extract(r.usage_json, '$.inputTokens'), json_extract(r.usage_json, '$.outputTokens'), \
     json_extract(r.usage_json, '$.cacheReadTokens'), json_extract(r.usage_json, '$.cacheWriteTokens'), \
     json_extract(r.usage_json, '$.totalTokens'), a.workspace_ref \
     FROM runs r LEFT JOIN agents a ON a.agent_id = r.agent_id \
     WHERE r.usage_json IS NOT NULL AND json_valid(r.usage_json) AND r.rowid > ?1 \
     ORDER BY r.rowid LIMIT 4001";
const RUNS_NO_AGENTS: &str = "SELECT r.rowid, r.run_id, r.agent_id, r.model, r.started_at, r.finished_at, \
     json_extract(r.usage_json, '$.inputTokens'), json_extract(r.usage_json, '$.outputTokens'), \
     json_extract(r.usage_json, '$.cacheReadTokens'), json_extract(r.usage_json, '$.cacheWriteTokens'), \
     json_extract(r.usage_json, '$.totalTokens'), NULL \
     FROM runs r WHERE r.usage_json IS NOT NULL AND json_valid(r.usage_json) AND r.rowid > ?1 \
     ORDER BY r.rowid LIMIT 4001";
const BROKEN: &str =
    "SELECT started_at, finished_at FROM runs WHERE usage_json IS NOT NULL AND NOT json_valid(usage_json)";

fn run_time(started: &Sql, finished: &Sql) -> Option<i64> {
    [finished, started]
        .into_iter()
        .find_map(|column| sqlite::text(column).and_then(|stamp| util::iso_ms(&stamp)))
}

/// One store: "ok", "empty" (no `runs` table yet), "error" or "cut". A run another store already
/// counted (a copied store) counts once, in the first store by path (FIX-ROUND-BIG 2). A store is
/// confirmed only when every run in it was counted or named unreadable: a row cap that drops a
/// run leaves it unconfirmed (FIX-ROUND-BIG 5).
fn scan_store(
    collector: &mut Collector,
    db: &Path,
    agents: &mut HashMap<String, ()>,
    runs_seen: &mut HashSet<String>,
) -> &'static str {
    let filekey = util::filekey("cursor", db);
    let Some((connection, immutable)) = sqlite::open(db, collector.deadline()) else {
        collector.read_failure("cursor", filekey);
        return "error";
    };
    let wal_waiting = immutable
        && collector
            .pending
            .get("cursor")
            .and_then(|m| m.get(&filekey))
            .is_some_and(|p| p.wal_size.unwrap_or(0) > 0);
    if wal_waiting {
        collector.kind_wal_unread.insert("cursor".into());
        collector.set_pending("cursor", &filekey, |print| print.wal_unread = Some(true));
    }
    let Ok(tables) = sqlite::tables(&connection) else {
        collector.read_failure("cursor", filekey);
        return "error";
    };
    if !tables.iter().any(|t| t == "runs") {
        collector.confirm_file("cursor", &filekey);
        return "empty";
    }
    let query = if tables.iter().any(|t| t == "agents") {
        RUNS
    } else {
        RUNS_NO_AGENTS
    };
    // Where an earlier scan stopped paging this store (Astra M6).
    let after = collector
        .prior_print("cursor", &filekey)
        .and_then(|print| print.read_state_json().get("afterRow").and_then(Value::as_u64))
        .unwrap_or(0);
    let read: rusqlite::Result<_> = (|| {
        let mut statement = connection.prepare(query)?;
        let rows = statement.query_map([after as i64], |row| (0..12).map(|i| row.get::<_, Sql>(i)).collect())?;
        let mut runs = rows.collect::<rusqlite::Result<Vec<Vec<Sql>>>>()?;
        let more = runs.len() > RUN_PAGE;
        runs.truncate(RUN_PAGE);
        let mut broken = connection.prepare(BROKEN)?;
        let dates = broken.query_map([], |row| Ok(run_time(&row.get(0)?, &row.get(1)?)))?;
        let mut unreadable = sqlite::Unreadable::default();
        for at in dates {
            let at = at?;
            if at.is_none_or(|at| at >= collector.min_date_ms) {
                unreadable.record(at);
            }
        }
        Ok((runs, unreadable, more))
    })();
    let Ok((runs, mut unreadable, more)) = read else {
        if collector.expired() {
            collector.truncated = true;
            return "cut";
        }
        collector.read_failure("cursor", filekey);
        return "error";
    };
    let mut last_row = None;
    let mut page_last = None;
    for run in runs {
        let Some(rowid) = sqlite::count(&run[0]) else {
            continue;
        };
        page_last = Some(rowid);
        let (Some(run_id), Some(agent_id)) = (sqlite::text(&run[1]), sqlite::text(&run[2])) else {
            continue;
        };
        let at = run_time(&run[4], &run[5]);
        if at.is_some_and(|at| at < collector.min_date_ms) || !runs_seen.insert(run_id.clone()) {
            continue;
        }
        // Every counter must be there: a missing one is "not logged", never 0 (FIX-ROUND-BIG 5).
        let numbers: Vec<Option<u64>> = run[6..10].iter().map(sqlite::count).collect();
        let total = match &run[10] {
            Sql::Null => None,
            other => sqlite::count(other),
        };
        let (Some(input), Some(output), Some(read), Some(write)) = (numbers[0], numbers[1], numbers[2], numbers[3])
        else {
            unreadable.record(at);
            continue;
        };
        let Some(split) = tokens(input, output, read, write, total) else {
            unreadable.record(at);
            continue;
        };
        let Some(epoch_ms) = at else {
            unreadable.record(at);
            continue;
        };
        let Some(hour) = util::hour_label(epoch_ms, collector.now_ms) else {
            continue;
        };
        let model = util::clean_model(Some(&Value::String(
            sqlite::text(&run[3]).unwrap_or_else(|| "unknown-cursor-model".into()),
        )))
        .unwrap_or_else(|| "unknown-cursor-model".into());
        collector.add("cursor", &filekey, &model, None, &hour, split, 0.0);
        last_row = Some(rowid);
        if collector.row_cap {
            // The global row cap: this store stays unconfirmed and continues from here.
            save_cursor(collector, "cursor", &filekey, after, rowid);
            return "cut";
        }
        let session_key = util::session_key("cursor", Some(&agent_id));
        collector.sadd(
            "cursor",
            &filekey,
            session_key.as_deref(),
            &model,
            None,
            epoch_ms,
            split,
            0.0,
        );
        collector.note_session("cursor", &agent_id, sqlite::text(&run[11]));
        agents.insert(agent_id, ());
        let key = util::sha256_hex(format!("aac-msg-v1:cursor:{run_id}").as_bytes())[..16].to_string();
        collector.message(
            "cursor",
            &filekey,
            key,
            epoch_ms,
            session_key.as_deref(),
            &model,
            None,
            split,
            0.0,
            None,
        );
    }
    unreadable.publish(collector, "cursor", &filekey);
    if more {
        // More runs than one page: keep the store unconfirmed and continue after this one. When
        // every row of the page was filtered out, the page's own end is still the safe place.
        if let Some(last) = last_row.or(page_last) {
            save_cursor(collector, "cursor", &filekey, after, last);
            collector.truncated = true;
            return "cut";
        }
    }
    // A page that continued an earlier one names the row it began at: the dashboard keeps the
    // rows of every earlier page and appends this one's (REVIEW-r17b-3). A read from the start
    // says nothing and replaces them.
    clear_cursor(collector, "cursor", &filekey);
    if after > 0 {
        collector.set_pending("cursor", &filekey, |print| {
            print.progress = Some(util::ReadProgress {
                from: Some(after),
                ..Default::default()
            });
        });
    }
    collector.confirm_file("cursor", &filekey);
    "ok"
}

/// Save where a paged store stopped: the last run counted, so the next scan reads on from it.
/// `from` is the row this page began at (0 for the first page): the next page's `readFrom`, so
/// the dashboard can tell a continuation from a restarted read (REVIEW-r17b-3).
fn save_cursor(collector: &mut Collector, kind: &str, filekey: &str, from: u64, rowid: u64) {
    let Some(mut print) = collector.pending.get(kind).and_then(|m| m.get(filekey)).cloned() else {
        return;
    };
    print.progress = Some(util::ReadProgress {
        from: (from > 0).then_some(from),
        state: Some(serde_json::json!({"afterRow": rowid})),
        ..Default::default()
    });
    // A paged read has not covered the whole store: it must never take the unchanged fast path.
    print.sqlite_min_date_ms = None;
    collector
        .fresh
        .entry(kind.to_string())
        .or_default()
        .insert(filekey.to_string(), print);
}

/// A store read to its end carries no cursor.
fn clear_cursor(collector: &mut Collector, kind: &str, filekey: &str) {
    collector.set_pending(kind, filekey, |print| print.progress = None);
}

/// T3 Code's own record of which of its threads drove each Cursor agent (CURSOR.md 3): one
/// read-only query of the provider-thread projection, `driver = 'cursor'`, selecting only the thread
/// id, the provider instance id and `payload_json.nativeThreadRef.nativeId`. No other column or
/// table is read.
pub fn t3_threads(home: &Path, collector: &mut Collector) -> HashMap<String, (String, String)> {
    let db = home.join(".t3").join("userdata").join("statev2.sqlite");
    let mut found = HashMap::new();
    if !crate::fsx::discovery_metadata(collector, "cursor", &db).is_some_and(|meta| meta.is_file()) {
        return found;
    }
    let Some((connection, _)) = sqlite::open(&db, collector.deadline()) else {
        return found;
    };
    let read: rusqlite::Result<Vec<(Sql, Sql, Sql)>> = (|| {
        let mut statement = connection.prepare(
            "SELECT thread_id, provider_instance_id, \
             json_extract(payload_json, '$.nativeThreadRef.nativeId') \
             FROM orchestration_v2_projection_provider_threads \
             WHERE driver = 'cursor' AND json_valid(payload_json) LIMIT 100000",
        )?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        rows.collect()
    })();
    for (thread, instance, native) in read.unwrap_or_default() {
        let (Some(thread), Some(instance), Some(native)) =
            (sqlite::text(&thread), sqlite::text(&instance), sqlite::text(&native))
        else {
            continue;
        };
        let bounded = |t: &str| !t.is_empty() && t.len() <= 200 && !t.chars().any(char::is_control);
        if bounded(&thread) && bounded(&instance) {
            found.insert(native, (thread, instance));
        }
    }
    found
}

/// "not_installed" without a run store (presence then says whether Cursor is there at all, with
/// "No local usage records"); "error" when every store failed; else "ok". A run store without a
/// `runs` table yet counts as found, with no logs.
///
/// Stores are read together (FIX-ROUND-BIG 2): when none changed and they are the stores of the
/// last scan, nothing is read and each keeps its rows, with the unreadable runs and write-ahead-log
/// note its print carries (FIX-ROUND-BIG 5); when any changed, every store is read again in path
/// order and each run counts once, in the first store that holds it.
pub fn collect(collector: &mut Collector, home: &Path, extra: &[PathBuf]) -> &'static str {
    // Every configured Cursor home is read like the default one (Astra L2): a Settings extra root
    // is a tool home, so its `.cursor/projects` stores are the same layout.
    let mut homes = vec![(home.to_path_buf(), "default")];
    homes.extend(extra.iter().map(|base| (base.clone(), "extra")));
    let mut dbs: Vec<PathBuf> = Vec::new();
    let mut failures: Vec<PathBuf> = Vec::new();
    let mut cut = false;
    let mut any_root = false;
    for (base, origin) in &homes {
        let projects = base.join(".cursor").join("projects");
        // Noted before its probe, like every other root, so a probe failure is reported on it.
        collector.note_root("cursor", &projects, origin);
        if collector
            .gate_dirs("cursor", std::slice::from_ref(&projects))
            .is_empty()
        {
            continue;
        }
        any_root = true;
        let (found, cut_here, failed) = stores(base);
        collector.count_root("cursor", &util::realpath(&projects), &found);
        dbs.extend(found);
        failures.extend(failed);
        cut |= cut_here;
    }
    if !any_root {
        return "not_installed";
    }
    // A store folder that could not be listed is named and the kind is partial, so what an
    // earlier scan read there is kept (RECHECK-BIG-1 M3).
    for folder in &failures {
        collector.unreadable_folder("cursor", folder);
    }
    if cut {
        collector.search_limit("cursor", dbs.len(), None);
    }
    if dbs.is_empty() {
        return if failures.is_empty() { "not_installed" } else { "ok" };
    }
    dbs.sort();
    dbs.dedup();
    collector.run_stores += dbs.len();
    let mut changed = false;
    let mut failed = 0usize;
    let mut keys: HashSet<String> = HashSet::new();
    for db in &dbs {
        let filekey = util::filekey("cursor", db);
        keys.insert(filekey.clone());
        let Some(current) = sqlite::print_of(db) else {
            collector.read_failure("cursor", filekey);
            failed += 1;
            continue;
        };
        let paged = collector
            .prior_print("cursor", &filekey)
            .is_some_and(|print| !print.read_state_json().is_null());
        let unchanged = sqlite::note_db(collector, "cursor", &filekey, current);
        if !unchanged || paged {
            changed = true;
        }
    }
    let before: HashSet<String> = collector
        .prior_kind("cursor")
        .map(|prints| prints.keys().map(|k| k.to_hex_string()).collect())
        .unwrap_or_default();
    if !changed && before == keys {
        for key in keys {
            if collector.is_pending("cursor", &key) {
                sqlite::replay(collector, "cursor", &key);
                collector.confirm_file("cursor", &key);
            }
        }
        return if failed == dbs.len() { "error" } else { "ok" };
    }
    let mut agents = HashMap::new();
    let mut runs_seen = HashSet::new();
    let mut read = 0usize;
    for db in &dbs {
        let filekey = util::filekey("cursor", db);
        if !collector.is_pending("cursor", &filekey) {
            continue;
        }
        if collector.expired() {
            collector.truncated = true;
            return "ok";
        }
        match scan_store(collector, db, &mut agents, &mut runs_seen) {
            "cut" => {
                collector.truncated = true;
                return "ok";
            }
            "error" => failed += 1,
            _ => read += 1,
        }
    }
    if read == 0 && failed > 0 {
        return "error";
    }
    if !agents.is_empty() && !collector.expired() {
        let threads = t3_threads(home, collector);
        for agent in agents.keys() {
            if let Some((thread, instance)) = threads.get(agent) {
                collector.note_t3("cursor", agent, thread, instance);
            }
        }
    }
    "ok"
}
