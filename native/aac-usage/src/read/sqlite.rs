use crate::collector::Collector;
use crate::prior::PriorPrint;
use crate::util::{self, Print};
use rusqlite::{Connection, OpenFlags};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub fn print_of(db: &Path) -> Option<Print> {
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

pub fn same(prior: Option<&PriorPrint>, current: &Print) -> bool {
    prior.is_some_and(PriorPrint::has_newest_usage_key) && same_contents(prior, current)
}

pub(crate) fn same_contents(prior: Option<&PriorPrint>, current: &Print) -> bool {
    let Some(prior) = prior else {
        return false;
    };
    prior.size().unwrap_or(0) == current.size
        && prior.mtime_ms().unwrap_or(0) == current.mtime_ms
        && prior.wal_size().unwrap_or(0) == current.wal_size.unwrap_or(0)
        && prior.wal_mtime_ms().unwrap_or(0) == current.wal_mtime_ms.unwrap_or(0)
}

pub fn uri(db: &Path, immutable: bool) -> String {
    let text = util::path_text(&util::abspath(db));
    #[cfg(windows)]
    let text = verbatim(&text);
    let mut encoded = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        match c {
            '%' => encoded.push_str("%25"),
            '?' => encoded.push_str("%3F"),
            '#' => encoded.push_str("%23"),
            other => encoded.push(other),
        }
    }
    let prefix = if encoded.starts_with("//") { "file://" } else { "file:" };
    format!(
        "{prefix}{encoded}?mode=ro{}",
        if immutable { "&immutable=1" } else { "" }
    )
}

pub fn verbatim(text: &str) -> String {
    if text.starts_with(r"\\?\") {
        return text.to_string();
    }
    let text = text.replace('/', "\\");
    if let Some(rest) = text.strip_prefix(r"\\") {
        return format!(r"\\?\UNC\{rest}");
    }
    if text.len() > 2 && text.as_bytes()[1] == b':' {
        return format!(r"\\?\{text}");
    }
    text
}

pub fn open(db: &Path, deadline: Instant) -> Option<(Connection, bool)> {
    let text = util::path_text(db);
    let log_beside = PathBuf::from(format!("{text}-wal")).exists() || PathBuf::from(format!("{text}-journal")).exists();
    let order = if log_beside { [false, true] } else { [true, false] };
    for immutable in order {
        if let Some(connection) = open_mode(db, deadline, immutable) {
            return Some((connection, immutable));
        }
    }
    None
}

pub fn open_mode(db: &Path, deadline: Instant, immutable: bool) -> Option<Connection> {
    let connection = Connection::open_with_flags(
        uri(db, immutable),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    connection.busy_timeout(Duration::from_millis(500)).ok()?;
    connection.progress_handler(20_000, Some(move || Instant::now() >= deadline));
    connection
        .query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get::<_, i64>(0))
        .ok()?;
    Some(connection)
}

pub fn tables(connection: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut statement = connection.prepare("SELECT name FROM sqlite_master WHERE type = 'table'")?;
    let names = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(names)
}

pub fn note_db(collector: &mut Collector, kind: &str, filekey: &str, mut current: Print) -> bool {
    let prior = collector.prior_print(kind, filekey);
    let waited = prior.is_some_and(PriorPrint::wal_unread);
    let cutoff = collector.min_date_ms;
    let covers_window = prior.is_some_and(|print| {
        print.sqlite_min_date_ms().is_some_and(|previous| previous <= cutoff)
            && (print.unreadable_records().unwrap_or(0) == 0
                || print
                    .oldest_unreadable_ms_entry()
                    .is_some_and(|at| at.is_none_or(|ms| ms >= cutoff)))
    });
    let unchanged = !waited
        && covers_window
        && same(prior, &current)
        && !prior.is_some_and(PriorPrint::has_read_through_key)
        && !collector.store_messages_unsent(kind, filekey);
    current.sqlite_min_date_ms = Some(cutoff);
    collector
        .pending
        .entry(kind.to_string())
        .or_default()
        .insert(filekey.to_string(), current);
    unchanged
}

pub fn count(value: &rusqlite::types::Value) -> Option<u64> {
    match value {
        rusqlite::types::Value::Integer(v) if *v >= 0 => Some(*v as u64),
        rusqlite::types::Value::Real(v) if v.is_finite() && *v >= 0.0 && v.fract() == 0.0 => Some(*v as u64),
        _ => None,
    }
}

pub fn text(value: &rusqlite::types::Value) -> Option<String> {
    match value {
        rusqlite::types::Value::Text(text) => Some(text.clone()),
        _ => None,
    }
}

#[derive(Default)]
pub struct Unreadable {
    count: u64,
    oldest_ms: Option<i64>,
}

impl Unreadable {
    pub fn record(&mut self, at: Option<i64>) {
        self.count += 1;
        if let Some(at) = at {
            self.oldest_ms = Some(self.oldest_ms.map_or(at, |oldest| oldest.min(at)));
        }
    }

    pub fn publish(&self, collector: &mut Collector, kind: &str, key: &str) {
        if self.count > 0 {
            *collector.unreadable_records.entry(kind.to_owned()).or_default() += self.count as usize;
            collector.set_pending(kind, key, |print| {
                print.unreadable_records = Some(self.count);
                print.oldest_unreadable_ms = self.oldest_ms;
            });
        }
    }
}

pub fn replay(collector: &mut Collector, kind: &str, key: &str) {
    unreadable_before(collector, kind, key).publish(collector, kind, key);
}

pub fn unreadable_before(collector: &Collector, kind: &str, key: &str) -> Unreadable {
    let Some(prior) = collector.prior_print(kind, key) else {
        return Unreadable::default();
    };
    Unreadable {
        count: prior.unreadable_records().unwrap_or(0),
        oldest_ms: prior.oldest_unreadable_ms_entry().flatten(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn sidecars(db: &Path) -> Vec<String> {
        let text = util::path_text(db);
        let mut found = Vec::new();
        for suffix in ["-wal", "-shm"] {
            if std::fs::metadata(format!("{text}{suffix}")).is_ok() {
                found.push(suffix.to_string());
            }
        }
        found
    }

    #[test]
    fn a_read_creates_no_sidecar_beside_a_database_without_a_log() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("state.sqlite");
        {
            let connection = Connection::open(&db).unwrap();
            connection
                .execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE t (v INTEGER); INSERT INTO t VALUES (1);")
                .unwrap();
            connection.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
        }
        let before = sidecars(&db);
        let (connection, immutable) = open(&db, Instant::now() + Duration::from_secs(5)).unwrap();
        assert!(immutable, "no log beside it: immutable is enough");
        assert_eq!(
            connection
                .query_row("SELECT count(*) FROM t", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            1
        );
        drop(connection);
        assert_eq!(sidecars(&db), before);
    }

    #[test]
    fn a_database_with_a_log_is_read_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("state.sqlite");
        let writer = Connection::open(&db).unwrap();
        writer
            .execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE t (v INTEGER); INSERT INTO t VALUES (7);")
            .unwrap();
        assert!(sidecars(&db).contains(&"-wal".to_string()));
        let (connection, immutable) = open(&db, Instant::now() + Duration::from_secs(5)).unwrap();
        assert!(!immutable);
        assert_eq!(
            connection
                .query_row("SELECT v FROM t", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            7
        );
    }
}
