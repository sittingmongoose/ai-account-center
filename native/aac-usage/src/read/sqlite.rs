//! Read-only SQLite for the Cursor and Devin readers (DESIGN 16.2, 16.3). A database is opened
//! `mode=ro`, which reads its write-ahead log and never writes the database or the log; when that
//! open fails (no shared-memory index can be opened, say), `immutable=1`, which reads only the
//! checkpointed pages, and the kind says its newest rows may wait in the log. The change print is
//! zcode's: size and mtime of the file and of its `-wal`.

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
    let Some(prior) = prior else {
        return false;
    };
    prior.size().unwrap_or(0) == current.size
        && prior.has_newest_usage_key()
        && current.file_identity.as_deref().is_none_or(|id| {
            prior.file_identity_eq_str(id) && prior.head_eq(&current.head) && prior.tail_eq(&current.tail)
        })
        && prior.mtime_ms().unwrap_or(0) == current.mtime_ms
        && prior.wal_size().unwrap_or(0) == current.wal_size.unwrap_or(0)
        && prior.wal_mtime_ms().unwrap_or(0) == current.wal_mtime_ms.unwrap_or(0)
}

/// The one SQLite URI every reader opens (FIX-ROUND-BIG 11 and 13): `%`, `?` and `#` in the path are
/// percent-encoded (so `%20` in a folder name never selects another file), and on Windows the path
/// is written verbatim (`\\?\C:\...`, `\\?\UNC\...`), which SQLite passes to the system unchanged:
/// past 260 characters too. The verbatim `?` is encoded like any other and decoded by SQLite.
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
    // A path that starts with `//` would read as an authority after `file:`.
    let prefix = if encoded.starts_with("//") { "file://" } else { "file:" };
    format!(
        "{prefix}{encoded}?mode=ro{}",
        if immutable { "&immutable=1" } else { "" }
    )
}

/// A Windows path in its verbatim form: no length limit, no `/` or `.` rewriting.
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

/// An open read-only connection, and whether it is immutable (so blind to the write-ahead log).
pub fn open(db: &Path, deadline: Instant) -> Option<(Connection, bool)> {
    // A database with no write-ahead log beside it needs no shared-memory index, so it is opened
    // immutable first: a read never creates a `-wal`/`-shm` next to the user's file (Fable L1).
    // With a log, read-only is tried first because it can see the log's rows.
    let text = util::path_text(db);
    let log_beside = PathBuf::from(format!("{text}-wal")).exists() || PathBuf::from(format!("{text}-journal")).exists();
    let order = if log_beside { [false, true] } else { [true, false] };
    for immutable in order {
        let Ok(connection) = Connection::open_with_flags(
            uri(db, immutable),
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        ) else {
            continue;
        };
        if connection.busy_timeout(Duration::from_millis(500)).is_err() {
            continue;
        }
        connection.progress_handler(20_000, Some(move || Instant::now() >= deadline));
        // A schema read proves the open works (a locked or damaged file fails here, not later).
        if connection
            .query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get::<_, i64>(0))
            .is_ok()
        {
            return Some((connection, immutable));
        }
    }
    None
}

/// Check the SQLite handle as well as the path fingerprint. A rename can happen while the
/// database is open even if the file at the path has a valid fingerprint of its own.
pub(super) fn file_still_attached(connection: &Connection, _path: &Path) -> bool {
    #[cfg(unix)]
    {
        let mut moved: std::ffi::c_int = 0;
        // SAFETY: the connection owns a live handle and HAS_MOVED writes one C int.
        let result = unsafe {
            rusqlite::ffi::sqlite3_file_control(
                connection.handle(),
                c"main".as_ptr(),
                rusqlite::ffi::SQLITE_FCNTL_HAS_MOVED,
                (&mut moved as *mut std::ffi::c_int).cast(),
            )
        };
        result == rusqlite::ffi::SQLITE_OK && moved == 0
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
        let mut handle: HANDLE = INVALID_HANDLE_VALUE;
        // SAFETY: the connection owns a live handle and WIN32_GET_HANDLE writes one HANDLE.
        let result = unsafe {
            rusqlite::ffi::sqlite3_file_control(
                connection.handle(),
                c"main".as_ptr(),
                rusqlite::ffi::SQLITE_FCNTL_WIN32_GET_HANDLE,
                (&mut handle as *mut HANDLE).cast(),
            )
        };
        result == rusqlite::ffi::SQLITE_OK
            && crate::fsx::windows_handle_identity(handle)
                .is_some_and(|identity| crate::fsx::identity(_path) == Some(identity))
    }
}

pub fn tables(connection: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut statement = connection.prepare("SELECT name FROM sqlite_master WHERE type = 'table'")?;
    let names = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(names)
}

/// Note a database's print as read this scan; true when unchanged since the prior one. A database
/// whose last read could not see its write-ahead log is read again even when its bytes match: the
/// log may be visible now, and its rows must be counted.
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
    let unchanged = !waited && covers_window && same(prior, &current);
    current.sqlite_min_date_ms = Some(cutoff);
    collector
        .pending
        .entry(kind.to_string())
        .or_default()
        .insert(filekey.to_string(), current);
    unchanged
}

/// A non-negative whole number from a JSON-extracted SQLite value (integers, or reals that are).
/// A missing counter (NULL) is not a number: the record is unreadable, never 0 (FIX-ROUND-BIG 5).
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

/// The count and earliest expiry of unreadable records in a SQLite scan.
#[derive(Default)]
pub struct Unreadable {
    count: u64,
    oldest_ms: Option<i64>,
}

impl Unreadable {
    pub fn from_prior(prior: &PriorPrint) -> Self {
        Self {
            count: prior.unreadable_records().unwrap_or(0),
            oldest_ms: prior.oldest_unreadable_ms_entry().flatten(),
        }
    }

    /// Count a record, including one with no usable date.
    pub fn record(&mut self, at: Option<i64>) {
        self.count += 1;
        if let Some(at) = at {
            self.oldest_ms = Some(self.oldest_ms.map_or(at, |oldest| oldest.min(at)));
        }
    }

    /// Publish the evidence with the source and its fingerprint.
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

/// Carry the evidence of an unchanged scan whose count still applies to the requested window.
pub fn replay(collector: &mut Collector, kind: &str, key: &str) {
    let Some(prior) = collector.prior_print(kind, key) else {
        return;
    };
    Unreadable::from_prior(prior).publish(collector, kind, key);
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

    /// Fable L1: a database with no log beside it is read immutable, so a scan creates no `-wal`
    /// or `-shm` next to the user's file.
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

    /// The other half of the rule: a database with a log beside it is read read-only, and sees the
    /// log's committed rows.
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
