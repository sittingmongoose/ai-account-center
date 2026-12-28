use crate::collector::Collector;
use crate::prior::PriorPrint;
use crate::util::{self, Print, WriteTime, WriteTimeProof};
use rusqlite::{Connection, OpenFlags};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

fn sidecar(db: &Path, suffix: &str) -> PathBuf {
    let mut path = db.as_os_str().to_owned();
    path.push(suffix);
    path.into()
}

fn sidecar_metadata(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn change_counter(file: &mut fs::File) -> Option<u32> {
    let mut header = [0; 28];
    file.read_exact(&mut header).ok()?;
    if &header[..16] != b"SQLite format 3\0" || header[18..20] != [1, 1] {
        return None;
    }
    Some(u32::from_be_bytes(header[24..28].try_into().ok()?))
}

pub(super) fn unverified_revision(observed: SystemTime) -> i128 {
    observed
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(i128::MIN, |time| -1 - time.as_nanos() as i128)
}

pub(super) struct StoreRevision {
    pub db: fs::Metadata,
    pub wal: Option<fs::Metadata>,
    pub revision: i128,
    pub identity: Option<(u64, u64)>,
    pub future_fingerprint: Option<String>,
}

fn observed_file(file: &fs::File, metadata: &fs::Metadata) -> Option<((u64, u64), u64, i128, i128)> {
    Some((
        crate::fsx::opened_identity(file, metadata)?,
        metadata.len(),
        util::mtime_ns(metadata),
        crate::fsx::opened_change_time_ns(file, metadata)?,
    ))
}

fn future_fingerprint(
    file: &fs::File,
    metadata: &fs::Metadata,
    sidecars: [(&Path, Option<&fs::Metadata>); 2],
) -> Option<String> {
    let identity = observed_file(file, metadata)?;
    let mut fingerprint = format!("{identity:?}");
    for (path, metadata) in sidecars {
        let Some(metadata) = metadata else {
            fingerprint.push_str(":absent");
            continue;
        };
        let sidecar = crate::fsx::open_regular(path).ok()?;
        let actual = sidecar.metadata().ok()?;
        if actual.len() != metadata.len() || actual.modified().ok()? != metadata.modified().ok()? {
            return None;
        }
        let identity = observed_file(&sidecar, &actual)?;
        fingerprint.push_str(&format!(":{identity:?}"));
    }
    Some(util::sha256_hex(fingerprint.as_bytes()))
}

pub(super) fn revision_at(db: &Path, observed: SystemTime) -> Option<StoreRevision> {
    let mut file = crate::fsx::open_regular(db).ok()?;
    let meta = file.metadata().ok()?;
    let identity = crate::fsx::opened_identity(&file, &meta);
    let counter = change_counter(&mut file);
    let wal_path = sidecar(db, "-wal");
    let journal_path = sidecar(db, "-journal");
    let wal = sidecar_metadata(&wal_path);
    let journal = sidecar_metadata(&journal_path);
    let mut future = None;
    let stable_revision = match (&wal, &journal) {
        (Ok(None), Ok(None)) if counter.is_some() => counter.map(|counter| i128::from(counter) + 1),
        (Ok(wal), Ok(journal)) => {
            let state = std::iter::once(&meta)
                .chain(wal)
                .chain(journal)
                .map(|meta| WriteTime::at(meta, observed))
                .max();
            if state == Some(WriteTime::Future) {
                future = future_fingerprint(
                    &file,
                    &meta,
                    [(&wal_path, wal.as_ref()), (&journal_path, journal.as_ref())],
                );
            }
            (state == Some(WriteTime::Settled)).then_some(0)
        }
        _ => None,
    };
    Some(StoreRevision {
        identity,
        db: meta,
        wal: wal.ok().flatten(),
        revision: identity
            .and(stable_revision)
            .unwrap_or_else(|| unverified_revision(observed)),
        future_fingerprint: future,
    })
}

pub fn print_of(db: &Path, prior: Option<&PriorPrint>) -> Option<Print> {
    print_at(db, SystemTime::now(), prior)
}

fn print_at(db: &Path, observed: SystemTime, prior: Option<&PriorPrint>) -> Option<Print> {
    let StoreRevision {
        db,
        wal,
        mut revision,
        identity,
        future_fingerprint,
    } = revision_at(db, observed)?;
    let proof = future_fingerprint
        .map(|fingerprint| WriteTimeProof::observe(fingerprint, observed, WriteTimeProof::from_prior(prior)));
    if proof.as_ref().is_some_and(|proof| proof.settled(observed)) {
        revision = 0;
    }
    let mut print = Print::plain(
        db.len(),
        util::mtime_ms(&db),
        format!("sqlite-{revision}"),
        String::new(),
    );
    print.write_time_proof = proof;
    print.change_stamp = Some(revision);
    print.file_identity = identity.map(|(dev, ino)| format!("{dev:x}:{ino:x}"));
    print.wal_size = Some(wal.as_ref().map_or(0, fs::Metadata::len));
    print.wal_mtime_ms = Some(wal.as_ref().map_or(0, util::mtime_ms));
    Some(print)
}

pub fn same(prior: Option<&PriorPrint>, current: &Print) -> bool {
    prior.is_some_and(PriorPrint::has_newest_usage_key) && same_contents(prior, current)
}

pub(crate) fn same_contents(prior: Option<&PriorPrint>, current: &Print) -> bool {
    let Some(prior) = prior else {
        return false;
    };
    current.change_stamp.is_some_and(|revision| revision >= 0)
        && prior.change_stamp() == current.change_stamp
        && current
            .file_identity
            .as_deref()
            .is_some_and(|id| prior.file_identity_eq_str(id))
        && prior.size().unwrap_or(0) == current.size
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
    connection.progress_handler(20_000, Some(move || crate::clock::now() >= deadline));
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
    fn a_wal_observed_inside_a_file_clock_tick_is_read_again() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("state.sqlite");
        let writer = Connection::open(&db).unwrap();
        writer
            .execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE t(v); INSERT INTO t VALUES(1);")
            .unwrap();
        let wal = fs::metadata(dir.path().join("state.sqlite-wal")).unwrap();
        let observed = wal.modified().unwrap();
        let recent = print_at(&db, observed, None).unwrap();
        let prior = PriorPrint::from_value(&serde_json::to_value(recent).unwrap()).unwrap();
        let quiet = print_at(
            &db,
            observed + util::WRITE_TIME_MARGIN + Duration::from_secs(1),
            Some(&prior),
        )
        .unwrap();
        assert!(!same_contents(Some(&prior), &quiet));
        let prior = PriorPrint::from_value(&serde_json::to_value(&quiet).unwrap()).unwrap();
        assert!(same_contents(Some(&prior), &quiet));
    }

    #[test]
    fn a_quiet_wal_one_hour_ahead_stops_triggering_reads() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("state.sqlite");
        let wal = dir.path().join("state.sqlite-wal");
        let writer = Connection::open(&db).unwrap();
        writer
            .execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE t(v); INSERT INTO t VALUES(1);")
            .unwrap();
        let start = SystemTime::now();
        let future = start + Duration::from_secs(3600);
        for path in [&db, &wal] {
            fs::OpenOptions::new()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(future)
                .unwrap();
        }
        let mut prior = None;
        let mut reads = 0;
        for step in 0..30 {
            let observed = start + Duration::from_secs(step * 60);
            let print = print_at(&db, observed, prior.as_ref()).unwrap();
            if !same_contents(prior.as_ref(), &print) {
                let (connection, _) = open(&db, Instant::now() + Duration::from_secs(5)).unwrap();
                assert_eq!(
                    connection
                        .query_row("SELECT count(*) FROM t", [], |row| row.get::<_, u64>(0))
                        .unwrap(),
                    1
                );
                reads += 1;
            }
            prior = PriorPrint::from_value(&serde_json::to_value(print).unwrap());
        }
        assert!(reads <= 2, "quiet WAL triggered {reads} reads");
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
