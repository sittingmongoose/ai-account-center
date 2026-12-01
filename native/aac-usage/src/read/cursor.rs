//! Cursor SDK run stores (DESIGN 16.2; CURSOR.md section 4): `<home>/.cursor/projects/*/
//! sdk-agent-store/*/index.db`, written by T3 Code's Cursor threads through Cursor's SDK. One query
//! over `runs` joined to `agents` selects only the run and agent ids, status, model, times, the six
//! `usage_json` numbers (through `json_extract`) and the agent's working folder.
//! `agents.metadata_json` (it holds a `blobEncryptionKey`), `agents.name` and every `run_events`
//! column are never selected, so they never reach this process. Raw ids stay here: sessions and
//! messages travel as hashes.

use super::sqlite;
use crate::collector::{Collector, MAX_ROWS, MAX_SROWS};
use crate::prior::PriorPrint;
use crate::util::{self, Print, ReadProgress};
use rusqlite::{Connection, OptionalExtension, params_from_iter, types::Value as Sql};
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

const RUN_PAGE: usize = 4_000;

// Keep malformed usage in row order too. It must count as unreadable just once, even across pages.
const RUN_COLUMNS: &str = "r.rowid, r.run_id, r.agent_id, r.model, r.started_at, r.finished_at, \
    CASE WHEN json_valid(r.usage_json) THEN json_extract(r.usage_json, '$.inputTokens') END, \
    CASE WHEN json_valid(r.usage_json) THEN json_extract(r.usage_json, '$.outputTokens') END, \
    CASE WHEN json_valid(r.usage_json) THEN json_extract(r.usage_json, '$.cacheReadTokens') END, \
    CASE WHEN json_valid(r.usage_json) THEN json_extract(r.usage_json, '$.cacheWriteTokens') END, \
    CASE WHEN json_valid(r.usage_json) THEN json_extract(r.usage_json, '$.totalTokens') END";

struct Run {
    rowid: i64,
    id: Option<String>,
    agent: Option<String>,
    model: Option<String>,
    at: Option<i64>,
    split: Option<[u64; 4]>,
    workspace: Option<String>,
}

impl Run {
    fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        let text = |column| row.get::<_, Sql>(column).map(|v| sqlite::text(&v));
        let at = text(5)?
            .and_then(|stamp| util::iso_ms(&stamp))
            .or(text(4)?.and_then(|stamp| util::iso_ms(&stamp)));
        let count = |column| row.get::<_, Sql>(column).map(|v| sqlite::count(&v));
        let split = match (count(6)?, count(7)?, count(8)?, count(9)?) {
            (Some(i), Some(o), Some(r), Some(w)) => tokens(i, o, r, w, count(10)?),
            _ => None,
        };
        Ok(Self {
            rowid: row.get(0)?,
            id: text(1)?,
            agent: text(2)?,
            model: text(3)?,
            at,
            split,
            workspace: text(11)?,
        })
    }

    fn measured(&self, collector: &Collector) -> bool {
        self.id.is_some()
            && self.agent.is_some()
            && self.split.is_some()
            && self
                .at
                .is_some_and(|at| at >= collector.min_date_ms && util::hour_label(at, collector.now_ms).is_some())
    }
}

#[derive(PartialEq, Eq)]
struct Stamp {
    identity: String,
    size: u64,
    mtime_ms: i64,
    mtime_ns: i128,
    head: String,
    tail: String,
}

fn stamp(path: &Path) -> std::io::Result<Stamp> {
    let mut file = crate::fsx::open_regular(path)?;
    let meta = file.metadata()?;
    let (dev, ino) =
        crate::fsx::opened_identity(&file, &meta).ok_or_else(|| std::io::Error::other("missing database identity"))?;
    let (head, tail) = util::hash_file_edges(&mut file, meta.len(), 65_536)?;
    let latest = file.metadata()?;
    if latest.len() != meta.len() || util::mtime_ns(&latest) != util::mtime_ns(&meta) {
        return Err(std::io::Error::other("database changed while fingerprinting"));
    }
    Ok(Stamp {
        identity: format!("{dev:x}:{ino:x}"),
        size: meta.len(),
        mtime_ms: util::mtime_ms(&meta),
        mtime_ns: util::mtime_ns(&meta),
        head,
        tail,
    })
}

#[derive(PartialEq, Eq)]
struct Snapshot {
    db: Stamp,
    wal: Option<Stamp>,
    journal: Option<Stamp>,
}

impl Snapshot {
    fn read(path: &Path) -> Option<Self> {
        let sidecar = |suffix: &str| {
            let path = PathBuf::from(format!("{}{suffix}", util::path_text(path)));
            match stamp(&path) {
                Ok(file) => Some(Some(file)),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => Some(None),
                Err(_) => None,
            }
        };
        Some(Self {
            db: stamp(path).ok()?,
            wal: sidecar("-wal")?,
            journal: sidecar("-journal")?,
        })
    }

    fn print(&self, preceding: &str) -> Print {
        let mut context = format!("cursor-page-v2\n{preceding}");
        for part in [Some(&self.db), self.wal.as_ref(), self.journal.as_ref()] {
            if let Some(part) = part {
                use std::fmt::Write;
                let _ = write!(
                    context,
                    "\n{}:{}:{}:{}:{}",
                    part.identity, part.size, part.mtime_ns, part.head, part.tail
                );
            } else {
                context.push_str("\nabsent");
            }
        }
        let mut print = Print::plain(
            self.db.size,
            self.db.mtime_ms,
            self.db.head.clone(),
            util::sha256_hex(context.as_bytes()),
        );
        print.file_identity = Some(self.db.identity.clone());
        print.wal_size = Some(self.wal.as_ref().map_or(0, |wal| wal.size));
        print.wal_mtime_ms = Some(self.wal.as_ref().map_or(0, |wal| wal.mtime_ms));
        print
    }
}

struct Store {
    path: PathBuf,
    key: String,
    snapshot: Snapshot,
}

/// Later stores depend on the exact earlier stores whose usage owns their shared run IDs.
fn ownership_key(store: &Store, print: &Print, state: &str) -> String {
    util::sha256_hex(format!("{}\n{}\n{state}", store.key, print.tail).as_bytes())
}

fn ownership_state(blind: bool) -> &'static str {
    if blind { "checkpointed" } else { "readable" }
}

fn same_snapshot(prior: &PriorPrint, current: &Print) -> bool {
    current
        .file_identity
        .as_deref()
        .is_some_and(|id| prior.file_identity_eq_str(id))
        && prior.size() == Some(current.size)
        && prior.mtime_ms() == Some(current.mtime_ms)
        && prior.head_eq(&current.head)
        && prior.tail_eq(&current.tail)
        && prior.wal_size() == current.wal_size
        && prior.wal_mtime_ms() == current.wal_mtime_ms
}

/// A copy need not be byte-identical. Match only this page's run IDs against complete
/// earlier stores (and the already-read part of this store), so copies with extra runs
/// keep those runs, and unreadable copies do not hide a readable one.
fn remove_copies(
    connection: &Connection,
    collector: &Collector,
    bound: Option<i64>,
    candidates: &mut HashSet<String>,
) -> rusqlite::Result<()> {
    if candidates.is_empty() {
        return Ok(());
    }
    let ids: Vec<_> = candidates.iter().cloned().collect();
    for batch in ids.chunks(250) {
        let slots = vec!["?"; batch.len()].join(",");
        let range = if bound.is_some() { "AND r.rowid <= ?" } else { "" };
        let query = format!(
            "SELECT {RUN_COLUMNS}, NULL FROM runs r \
            WHERE r.usage_json IS NOT NULL AND r.run_id COLLATE BINARY IN ({slots}) {range}"
        );
        let args = batch.iter().cloned().map(Sql::Text).chain(bound.map(Sql::Integer));
        let mut statement = connection.prepare(&query)?;
        let rows = statement.query_map(params_from_iter(args), Run::read)?;
        for row in rows {
            let row = row?;
            if row.measured(collector)
                && let Some(id) = row.id
            {
                candidates.remove(&id);
            }
        }
    }
    Ok(())
}

enum Page {
    Done,
    More,
    Failed,
}

fn scan_store(
    collector: &mut Collector,
    store: &Store,
    preceding: &[(&Store, bool)],
    agents: &mut HashSet<String>,
    current: &Print,
) -> Page {
    let key = &store.key;
    let read = (|| {
        let (mut connection, immutable) = sqlite::open(&store.path, collector.deadline())?;
        let blind = immutable && store.snapshot.wal.as_ref().is_some_and(|wal| wal.size > 0);
        let prior = collector.prior_print("cursor", key);
        if blind {
            let prior_saw_wal = prior.is_some_and(|p| !p.wal_unread());
            collector.kind_wal_unread.insert("cursor".into());
            if prior_saw_wal {
                // A checkpoint-only view must never replace previously visible WAL rows.
                return Some((Vec::new(), HashSet::new(), None, true, blind));
            }
        }
        let tx = connection.transaction().ok()?;
        let tables = sqlite::tables(&tx).ok()?;
        if !tables.iter().any(|t| t == "runs") {
            // Check the identity even for an empty store before replacing its saved rows.
            return attached(&tx, store).then_some((Vec::new(), HashSet::new(), None, false, blind));
        }
        let after = collector
            .prior_print("cursor", key)
            .filter(|p| same_snapshot(p, current) && covers_start(p, collector.min_date_ms) && p.wal_unread() == blind)
            .and_then(|p| p.read_state_json()["afterRow"].as_u64())
            .map(|row| row as i64);
        let (workspace, join) = if tables.iter().any(|t| t == "agents") {
            ("a.workspace_ref", "LEFT JOIN agents a ON a.agent_id = r.agent_id")
        } else {
            ("NULL", "")
        };
        let query = format!(
            "SELECT {RUN_COLUMNS}, {workspace} FROM runs r {join}
            WHERE r.usage_json IS NOT NULL AND r.rowid >= ? ORDER BY r.rowid LIMIT ?"
        );
        let mut statement = tx.prepare(&query).ok()?;
        let start = after.map_or(i64::MIN, |row| row.saturating_add(1));
        let mut runs = statement
            .query_map([start, (RUN_PAGE + 1) as i64], Run::read)
            .ok()?
            .collect::<rusqlite::Result<Vec<_>>>()
            .ok()?;
        let more = runs.len() > RUN_PAGE;
        runs.truncate(RUN_PAGE);
        let mut candidates: HashSet<String> = runs
            .iter()
            .filter(|run| run.measured(collector))
            .filter_map(|run| run.id.clone())
            .collect();
        if after.is_some() {
            remove_copies(&tx, collector, after, &mut candidates).ok()?;
        }
        for (other, was_blind) in preceding {
            if candidates.is_empty() {
                break;
            }
            if other.snapshot == store.snapshot && blind == *was_blind {
                // A second path to the very same database cannot supply additional runs.
                candidates.clear();
                break;
            }
            let (db, immutable) = sqlite::open(&other.path, collector.deadline())?;
            if (immutable && other.snapshot.wal.as_ref().is_some_and(|wal| wal.size > 0)) != *was_blind {
                return None;
            }
            let has_runs = db
                .query_row(
                    "SELECT 1 FROM sqlite_master WHERE type='table' AND name='runs'",
                    [],
                    |_| Ok(()),
                )
                .optional()
                .ok()?
                .is_some();
            if has_runs {
                remove_copies(&db, collector, None, &mut candidates).ok()?;
            }
            if !attached(&db, other) {
                return None;
            }
        }
        if !attached(&tx, store)
            || preceding
                .iter()
                .any(|(other, _)| Snapshot::read(&other.path).as_ref() != Some(&other.snapshot))
        {
            return None;
        }
        Some((runs, candidates, after, more, blind))
    })();

    let Some((runs, mut candidates, after, mut more, blind)) = read else {
        if collector.expired() {
            return Page::More;
        }
        collector.read_failure("cursor", key.clone());
        return Page::Failed;
    };
    let mut unreadable = after.map_or_else(sqlite::Unreadable::default, |_| {
        let prior = collector.prior_print("cursor", key).expect("cursor has a prior print");
        sqlite::Unreadable::from_prior(prior)
    });
    let mut last = after;
    for run in runs {
        if collector.expired() || collector.row_list.len() >= MAX_ROWS || collector.srow_list.len() >= MAX_SROWS {
            more = true;
            break;
        }
        last = Some(run.rowid);
        if run.at.is_some_and(|at| at < collector.min_date_ms) {
            continue;
        }
        let (Some(run_id), Some(agent_id), Some(epoch_ms), Some(split)) = (run.id, run.agent, run.at, run.split) else {
            unreadable.record(run.at);
            continue;
        };
        let Some(hour) = util::hour_label(epoch_ms, collector.now_ms) else {
            continue;
        };
        if !candidates.remove(&run_id) {
            continue;
        }
        let model = util::clean_model(Some(&Value::String(run.model.unwrap_or_default())))
            .unwrap_or_else(|| "unknown-cursor-model".into());
        collector.add("cursor", key, &model, None, &hour, split, 0.0);
        let session_key = util::session_key("cursor", Some(&agent_id));
        collector.sadd(
            "cursor",
            key,
            session_key.as_deref(),
            &model,
            None,
            epoch_ms,
            split,
            0.0,
        );
        collector.note_session("cursor", &agent_id, run.workspace);
        agents.insert(agent_id);
        let message = util::sha256_hex(format!("aac-msg-v1:cursor:{run_id}").as_bytes())[..16].to_string();
        collector.message(
            "cursor",
            key,
            message,
            epoch_ms,
            session_key.as_deref(),
            &model,
            None,
            split,
            0.0,
            None,
        );
    }
    if more && last == after {
        return Page::More;
    }
    let cutoff = after
        .and_then(|_| collector.prior_print("cursor", key))
        .and_then(PriorPrint::sqlite_min_date_ms)
        .unwrap_or(collector.min_date_ms);
    collector.set_pending("cursor", key, |print| {
        print.sqlite_min_date_ms = Some(cutoff);
        print.wal_unread = blind.then_some(true);
        print.progress = (more || after.is_some()).then(|| ReadProgress {
            from: after.map(|row| row as u64),
            state: more.then(|| serde_json::json!({"afterRow": last.expect("page has a row") as u64})),
            ..Default::default()
        });
    });
    unreadable.publish(collector, "cursor", key);
    if after.is_none() {
        // Also replace the saved rows of a restarted page whose records were all filtered out.
        collector.replaced_files.insert(key.clone());
    }
    collector.confirm_file("cursor", key);
    if more { Page::More } else { Page::Done }
}

fn attached(connection: &Connection, store: &Store) -> bool {
    Snapshot::read(&store.path).as_ref() == Some(&store.snapshot)
        && sqlite::file_still_attached(connection, &store.path)
}

fn covers_start(prior: &PriorPrint, cutoff: i64) -> bool {
    prior.sqlite_min_date_ms().is_some_and(|since| since <= cutoff)
}

fn completed(prior: &PriorPrint, current: &Print, cutoff: i64) -> bool {
    same_snapshot(prior, current)
        && covers_start(prior, cutoff)
        && prior.read_state_json().is_null()
        && !prior.wal_unread()
        && (prior.unreadable_records().unwrap_or(0) == 0
            || prior
                .oldest_unreadable_ms_entry()
                .is_some_and(|at| at.is_none_or(|ms| ms >= cutoff)))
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
    let before: HashSet<String> = collector
        .prior_kind("cursor")
        .map(|prints| prints.keys().map(|key| key.to_hex_string()).collect())
        .unwrap_or_default();
    let mut stores = Vec::new();
    let mut keys = HashSet::new();
    let mut failed = 0;
    for path in dbs {
        let key = util::filekey("cursor", &path);
        if !keys.insert(key.clone()) {
            continue;
        }
        let Some(snapshot) = Snapshot::read(&path) else {
            collector.read_failure("cursor", key);
            failed += 1;
            continue;
        };
        stores.push(Store { path, key, snapshot });
    }
    let inventory_complete =
        !cut && failures.is_empty() && failed == 0 && !collector.root_failures.keys().any(|(kind, _)| kind == "cursor");
    if !inventory_complete && before.iter().any(|key| !stores.iter().any(|store| store.key == *key)) {
        // An unseen former owner may still hold a run. Keep its saved contribution until
        // we can determine which paths actually disappeared.
        collector.usage_partial.insert("cursor".into());
        return "ok";
    }

    let mut prefix = String::new();
    let mut preceding = Vec::new();
    let mut agents = HashSet::new();
    let mut read = 0;
    let mut reached = 0;
    let mut accepted = false;
    let mut ownership_changed = inventory_complete && before.iter().any(|key| !keys.contains(key));
    for (index, store) in stores.iter().enumerate() {
        if collector.expired() {
            collector.truncated = true;
            break;
        }
        let current = store.snapshot.print(&prefix);
        let prior = collector.prior_print("cursor", &store.key);
        let saved = prior.is_some();
        let was_blind = prior.is_some_and(PriorPrint::wal_unread);
        let matches = prior.is_some_and(|p| same_snapshot(p, &current));
        let unchanged = prior.is_some_and(|p| completed(p, &current, collector.min_date_ms));
        sqlite::note_db(collector, "cursor", &store.key, current.clone());
        let page = if unchanged {
            sqlite::replay(collector, "cursor", &store.key);
            collector.confirm_file("cursor", &store.key);
            Page::Done
        } else {
            scan_store(collector, store, &preceding, &mut agents, &current)
        };
        let fresh = collector.fresh.get("cursor").and_then(|prints| prints.get(&store.key));
        let blind = fresh.is_some_and(|print| print.wal_unread == Some(true));
        if fresh.is_some() {
            ownership_changed |= !matches || was_blind != blind;
            accepted = true;
            reached = index + 1;
            prefix = ownership_key(store, &current, ownership_state(blind));
        }
        match page {
            Page::More => {
                collector.truncated = true;
                collector.usage_partial.insert("cursor".into());
                break;
            }
            Page::Failed => {
                failed += 1;
                if saved {
                    // This store may still own cached runs. A failed read cannot assign them
                    // to another store.
                    break;
                }
                reached = index + 1;
                prefix = ownership_key(store, &current, "unreadable");
            }
            Page::Done => {
                read += 1;
                preceding.push((store, blind));
            }
        }
    }
    if accepted && ownership_changed {
        if inventory_complete {
            collector.replaced_files.extend(before.difference(&keys).cloned());
        }
        // Later prints were deduplicated against the old owners. Retire those contributions
        // in the same answer that introduces the new owner, even when paging cut the scan.
        for store in &stores[reached..] {
            let current = store.snapshot.print(&prefix);
            let prior = collector.prior_print("cursor", &store.key);
            let blind = prior.is_some_and(PriorPrint::wal_unread);
            if prior.is_some_and(|p| !same_snapshot(p, &current)) {
                collector.replaced_files.insert(store.key.clone());
            }
            prefix = ownership_key(store, &current, ownership_state(blind));
        }
    }
    if read == 0 && failed > 0 {
        return "error";
    }
    if !agents.is_empty() && !collector.expired() {
        let threads = t3_threads(home, collector);
        for agent in &agents {
            if let Some((thread, instance)) = threads.get(agent) {
                collector.note_t3("cursor", agent, thread, instance);
            }
        }
    }
    "ok"
}
