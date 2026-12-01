//! A read transaction over one Cursor store and the restricted usage projection it exposes.

use super::{hash_column, sqlite};
use crate::prior::CompactHash;
use crate::util::Print;
use rusqlite::types::{Value as Sql, ValueRef};
use rusqlite::{Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};

// Old rows are verified against the same restricted projection that supplies new rows.
// Include all rowids, even unfinished runs with NULL usage: filling one in later edits the
// prefix and must invalidate it. Never project usage_json itself.
const RUNS: &str = "r.run_id, r.agent_id, r.model, r.started_at, r.finished_at, \
    CASE WHEN json_valid(r.usage_json) THEN json_extract(r.usage_json, '$.inputTokens') END, \
    CASE WHEN json_valid(r.usage_json) THEN json_extract(r.usage_json, '$.outputTokens') END, \
    CASE WHEN json_valid(r.usage_json) THEN json_extract(r.usage_json, '$.cacheReadTokens') END, \
    CASE WHEN json_valid(r.usage_json) THEN json_extract(r.usage_json, '$.cacheWriteTokens') END, \
    CASE WHEN json_valid(r.usage_json) THEN json_extract(r.usage_json, '$.totalTokens') END, \
    CASE WHEN r.usage_json IS NULL THEN 0 WHEN json_valid(r.usage_json) THEN 1 ELSE 2 END, ";

/// The identity and revision of a file beside the SQLite connection. Immutable reads need the
/// revision to stay fixed throughout, since SQLite does not take read locks in that mode.
#[derive(PartialEq)]
struct FileStamp {
    identity: Option<(u64, u64)>,
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    changed: (i64, i64),
}

impl FileStamp {
    fn of(path: &Path) -> std::io::Result<Option<Self>> {
        let meta = match std::fs::metadata(path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err),
        };
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Ok(Some(Self {
            identity: crate::fsx::metadata_identity(path, &meta),
            len: meta.len(),
            modified: meta.modified().ok(),
            #[cfg(unix)]
            changed: (meta.ctime(), meta.ctime_nsec()),
        }))
    }
}

fn sidecar(db: &Path, suffix: &str) -> PathBuf {
    let mut path = db.as_os_str().to_os_string();
    path.push(suffix);
    path.into()
}

#[cfg(unix)]
fn still_opened(connection: &Connection) -> bool {
    let mut moved: std::ffi::c_int = 1;
    // SAFETY: the main database of a live connection is open, and HAS_MOVED writes one int.
    let result = unsafe {
        rusqlite::ffi::sqlite3_file_control(
            connection.handle(),
            c"main".as_ptr(),
            rusqlite::ffi::SQLITE_FCNTL_HAS_MOVED,
            std::ptr::from_mut(&mut moved).cast(),
        )
    };
    result == rusqlite::ffi::SQLITE_OK && moved == 0
}

#[cfg(not(unix))]
fn still_opened(_connection: &Connection) -> bool {
    // Windows holds a handle which shares writes but prevents replacing the database path.
    true
}

pub(super) struct Store {
    connection: Connection,
    pub(super) print: Print,
    db: PathBuf,
    before: FileStamp,
    sidecars: [Option<FileStamp>; 3],
    immutable: bool,
    _file: std::fs::File,
    #[cfg(windows)]
    change_time: Option<i64>,
}

impl Store {
    pub(super) fn open(db: &Path, deadline: Instant) -> Option<Self> {
        #[cfg(not(windows))]
        let file = crate::fsx::open_regular(db).ok()?;
        #[cfg(windows)]
        let file = crate::fsx::open_pinned_regular(db).ok()?;
        let before = FileStamp::of(db).ok()??;
        #[cfg(windows)]
        let change_time = crate::fsx::windows_change_time(&file);
        #[cfg(unix)]
        if crate::fsx::metadata_identity(db, &file.metadata().ok()?) != before.identity {
            return None;
        }
        let mut print = sqlite::print_of(db)?;
        print.file_identity = before.identity.map(|(dev, ino)| format!("{dev:x}:{ino:x}"));
        let wal = sidecar(db, "-wal");
        let shm = sidecar(db, "-shm");
        let journal = sidecar(db, "-journal");
        let sidecars = Self::sidecars(db);
        let wal_waiting = !matches!(&sidecars[0], Ok(None) | Ok(Some(FileStamp { len: 0, .. })));
        let journal_waiting = !matches!(&sidecars[2], Ok(None) | Ok(Some(FileStamp { len: 0, .. })));
        let shm_readable = matches!(&sidecars[1], Ok(None)) || crate::fsx::open_regular(&shm).is_ok();
        let read_wal = wal_waiting && crate::fsx::open_regular(&wal).is_ok() && shm_readable;
        let read_journal = journal_waiting && crate::fsx::open_regular(&journal).is_ok();
        let read_locked = (read_wal || read_journal)
            .then(|| sqlite::open_mode(db, deadline, false))
            .flatten();
        // A hot or inaccessible rollback journal can mean the main database is mid-transaction.
        // Checkpoint-only reads are useful for SQLite WAL, but unsafe for a rollback journal.
        let (connection, immutable) = match read_locked {
            Some(connection) => (connection, false),
            None if !journal_waiting => (sqlite::open_mode(db, deadline, true)?, true),
            None => return None,
        };
        if wal_waiting
            && (immutable
                || connection
                    .query_row("PRAGMA journal_mode", [], |row| row.get::<_, String>(0))
                    .map_or(true, |mode| mode != "wal"))
        {
            print.wal_unread = Some(true);
        }
        if !still_opened(&connection) {
            return None;
        }
        connection.execute_batch("BEGIN").ok()?;
        Some(Self {
            connection,
            print,
            db: db.to_owned(),
            before,
            sidecars: sidecars.map(Result::ok).map(Option::flatten),
            immutable,
            _file: file,
            #[cfg(windows)]
            change_time,
        })
    }

    fn sidecars(db: &Path) -> [std::io::Result<Option<FileStamp>>; 3] {
        ["-wal", "-shm", "-journal"].map(|suffix| FileStamp::of(&sidecar(db, suffix)))
    }

    pub(super) fn verified(&self) -> bool {
        let Ok(Some(after)) = FileStamp::of(&self.db) else {
            return false;
        };
        if after.identity != self.before.identity || !still_opened(&self.connection) {
            return false;
        }
        if !self.immutable {
            return true;
        }
        #[cfg(windows)]
        if self.change_time.is_none() || self.change_time != crate::fsx::windows_change_time(&self._file) {
            return false;
        }
        self.before.modified.is_some()
            && after == self.before
            && Self::sidecars(&self.db).map(Result::ok).map(Option::flatten) == self.sidecars
    }

    pub(super) fn schema(&self, cwd: bool, messages: bool) -> rusqlite::Result<Option<(&'static str, Option<String>)>> {
        let mut hash = Sha256::new();
        hash.update(b"aac-cursor-schema-v1");
        hash.update([u8::from(cwd), u8::from(messages)]);
        let mut statement = self.connection.prepare(
            "SELECT name, sql FROM sqlite_master WHERE name IN ('runs', 'agents') AND type = 'table' ORDER BY name",
        )?;
        let mut tables = statement.query([])?;
        let mut runs = false;
        let mut agents = false;
        while let Some(row) = tables.next()? {
            let name = row.get_ref(0)?;
            hash_column(&mut hash, name);
            hash_column(&mut hash, row.get_ref(1)?);
            runs |= name == ValueRef::Text(b"runs");
            agents |= name == ValueRef::Text(b"agents");
        }
        if !runs {
            return Ok(None);
        }
        let join = if agents {
            "a.workspace_ref FROM runs r LEFT JOIN agents a ON a.agent_id = r.agent_id"
        } else {
            "NULL FROM runs r"
        };
        if self.connection.prepare("SELECT _rowid_ FROM runs LIMIT 0").is_err() {
            // Older or imported stores can use WITHOUT ROWID. They can still be read whole.
            return Ok(Some((join, None)));
        }
        let first: Option<Sql> = self
            .connection
            .query_row("SELECT run_id FROM runs ORDER BY _rowid_ LIMIT 1", [], |r| r.get(0))
            .optional()?;
        if let Some(first) = &first {
            hash_column(&mut hash, first.into());
        }
        Ok(Some((
            join,
            Some(CompactHash::Sha256(hash.finalize().into()).to_hex_string()),
        )))
    }

    pub(super) fn rows(
        &self,
        join: &str,
        has_rowid: bool,
        through: Bound<i64>,
        mut read: impl FnMut(i64, &rusqlite::Row<'_>) -> rusqlite::Result<()>,
    ) -> rusqlite::Result<()> {
        let condition = match through {
            Bound::Unbounded => "",
            Bound::Included(_) => " WHERE r._rowid_ <= ?",
            Bound::Excluded(_) => " WHERE r._rowid_ > ?",
        };
        let (rowid, order) = if has_rowid {
            ("r._rowid_", "r._rowid_")
        } else {
            ("0", "r.run_id")
        };
        let mut statement = self
            .connection
            .prepare(&format!("SELECT {rowid}, {RUNS}{join}{condition} ORDER BY {order}"))?;
        let mut rows = match through {
            Bound::Included(through) | Bound::Excluded(through) => statement.query([through])?,
            Bound::Unbounded => statement.query([])?,
        };
        while let Some(row) = rows.next()? {
            read(row.get(0)?, row)?;
        }
        Ok(())
    }
}
