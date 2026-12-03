use aac_files::read::{Ancestors, Read, ReadPolicy};
use aac_store::analytics_cache;
use aac_store::engine::Engine;
use aac_store::error::{Error, Result};
use serde_json::{Map, Value, json};
use std::path::Path;
use std::sync::Arc;

pub(crate) const KEY: &str = "live/cursor-billing-v1.json";
pub(crate) const LEGACY_FILE: &str = "cursor-billing-v1.sqlite";
const LEGACY_KEY: &str = "legacy/cache/cursor-billing-v1.sqlite";
const LEGACY_JOURNAL: &str = "cursor-billing-v1.sqlite-journal";
const LEGACY_JOURNAL_KEY: &str = "legacy/cache/cursor-billing-v1.sqlite-journal";
const REJECTED_KEY: &str = "live/cursor-billing-v1-rejected";
const MAX_DOCUMENT: usize = 16 * 1024 * 1024;
const MAX_LEGACY: u64 = 64 * 1024 * 1024;

pub(crate) enum BillingStore {
    Saved(Arc<Engine>, Value),
    None,
    Unavailable(&'static str),
}

impl BillingStore {
    pub(crate) fn document(&self) -> Option<&Value> {
        match self {
            Self::Saved(_, document) => Some(document),
            _ => None,
        }
    }
}

fn empty() -> Value {
    json!({"version": 1, "accounts": {}})
}

pub(crate) fn cause(error: &Error) -> &'static str {
    if error.code == "closed" {
        "read_in_progress"
    } else {
        "store_unsafe"
    }
}

fn account_ok(account: &str) -> bool {
    account.len() == 16
        && account
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn checkpoint_ok(checkpoint: &Value) -> bool {
    checkpoint["from"].is_i64() && checkpoint["through"].is_i64() && checkpoint["hours"].is_object()
}

pub(crate) fn load(engine: &Engine) -> Result<Value> {
    let Some(bytes) = analytics_cache::get(engine, KEY)? else {
        return Ok(empty());
    };
    let document = serde_json::from_slice::<Value>(&bytes)
        .ok()
        .filter(|document| document["version"] == 1 && document["accounts"].is_object());
    if document.is_none() {
        tracing::warn!("Cursor billing state unreadable; the next pass refills it");
    }
    Ok(document.unwrap_or_else(empty))
}

fn accounts(document: &mut Value) -> &mut Map<String, Value> {
    if !document["accounts"].is_object() {
        *document = empty();
    }
    match document["accounts"].as_object_mut() {
        Some(accounts) => accounts,
        None => unreachable!("the document was just reset"),
    }
}

fn put(engine: &Engine, mut document: Value, keep: &str) -> Result<()> {
    loop {
        let bytes = serde_json::to_vec(&document)?;
        if bytes.len() <= MAX_DOCUMENT {
            return analytics_cache::put(engine, KEY, &bytes);
        }
        let accounts = accounts(&mut document);
        let oldest = accounts
            .iter()
            .filter(|(account, _)| account.as_str() != keep)
            .min_by_key(|(_, checkpoint)| checkpoint["read_at"].as_i64().unwrap_or(i64::MIN))
            .map(|(account, _)| account.clone());
        match oldest {
            Some(account) => {
                accounts.remove(&account);
            }
            None => return Err(Error::new("source_limit", "Cursor billing state too large")),
        }
    }
}

pub(crate) fn save(engine: &Engine, state: &Value) -> Result<()> {
    let account = state["account"].as_str().filter(|a| account_ok(a));
    let checkpoint = &state["checkpoint"];
    let (Some(account), true) = (account, checkpoint_ok(checkpoint)) else {
        return Err(Error::new(
            "invalid",
            "Cursor billing state has no account checkpoint",
        ));
    };
    let mut document = load(engine)?;
    accounts(&mut document).insert(account.to_owned(), checkpoint.clone());
    put(engine, document, account)?;
    match load(engine)?["accounts"].get(account) {
        Some(saved) if saved == checkpoint => Ok(()),
        _ => Err(Error::new("io", "Cursor billing state verification failed")),
    }
}

fn legacy_checkpoints(bytes: &[u8]) -> rusqlite::Result<Vec<(String, Value)>> {
    let mut db = rusqlite::Connection::open_in_memory()?;
    db.deserialize_read_exact(rusqlite::MAIN_DB, bytes, bytes.len(), true)?;
    let mut statement = db.prepare(
        "SELECT account, state FROM observations WHERE length(CAST(state AS BLOB)) <= ?1",
    )?;
    let rows = statement.query_map([MAX_DOCUMENT as i64], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut found = Vec::new();
    for row in rows {
        let (account, state) = row?;
        if let Some(checkpoint) = serde_json::from_str::<Value>(&state)
            .ok()
            .filter(|checkpoint| account_ok(&account) && checkpoint_ok(checkpoint))
        {
            found.push((account, checkpoint));
        }
    }
    Ok(found)
}

fn read_legacy(root: &Path, file: &Path) -> Result<Option<Vec<u8>>> {
    let policy = ReadPolicy::capped(MAX_LEGACY).ancestors(Ancestors::NoLinkBelow(root));
    match aac_files::read::read(file, &policy) {
        Read::Bytes(bytes, _) => Ok(Some(bytes)),
        Read::Absent => Ok(None),
        Read::TooLarge => Err(Error::new(
            "source_limit",
            "Cursor billing file exceeds 64 MiB",
        )),
        other => Err(Error::new(
            "io",
            format!("Cursor billing file read: {other:?}"),
        )),
    }
}

fn archive(engine: &Engine, key: &str, bytes: &[u8]) -> Result<()> {
    if analytics_cache::archived(engine, key)
        .is_ok_and(|archived| archived.as_deref() == Some(bytes))
    {
        return Ok(());
    }
    analytics_cache::archive(engine, &[(key.to_owned(), bytes.to_vec())])?;
    if analytics_cache::archived(engine, key)?.as_deref() != Some(bytes) {
        return Err(Error::new(
            "io",
            "Cursor billing archive verification failed",
        ));
    }
    Ok(())
}

fn remove(root: &Path, file: &Path, bytes: &[u8]) -> Result<()> {
    match read_legacy(root, file)? {
        Some(current) if current == bytes => Ok(std::fs::remove_file(file)?),
        Some(_) => Err(Error::new(
            "io",
            "Cursor billing file changed during import",
        )),
        None => Ok(()),
    }
}

#[derive(Debug, PartialEq)]
pub(crate) enum Legacy {
    Absent,
    Imported(usize),
    Refilled,
    Kept,
    AlreadyKept,
}

pub(crate) fn retire_legacy(engine: &Engine, root: &Path) -> Result<Legacy> {
    let cache = root.join("cache");
    let file = cache.join(LEGACY_FILE);
    let bytes = read_legacy(root, &file)?;
    let journal = cache.join(LEGACY_JOURNAL);
    let journal_bytes = read_legacy(root, &journal)?;
    if let Some(bytes) = &journal_bytes {
        archive(engine, LEGACY_JOURNAL_KEY, bytes)?;
    }
    let Some(bytes) = bytes else {
        if let Some(journal_bytes) = journal_bytes {
            remove(root, &journal, &journal_bytes)?;
        }
        return Ok(Legacy::Absent);
    };
    archive(engine, LEGACY_KEY, &bytes)?;

    let rollback_pending = journal_bytes
        .as_ref()
        .is_some_and(|bytes| !bytes.is_empty());
    let fingerprint = format!(
        "{}:{}",
        aac_core::sha256_hex(&bytes),
        aac_core::sha256_hex(journal_bytes.as_deref().unwrap_or_default())
    );
    let rejected =
        analytics_cache::get(engine, REJECTED_KEY)?.as_deref() == Some(fingerprint.as_bytes());
    let found = if rollback_pending || rejected {
        None
    } else {
        legacy_checkpoints(&bytes).ok()
    };
    let outcome = match found {
        Some(found) => {
            let mut document = load(engine)?;
            let saved = accounts(&mut document);
            let mut added = Vec::new();
            for (account, checkpoint) in found {
                if !saved.contains_key(&account) {
                    saved.insert(account.clone(), checkpoint);
                    added.push(account);
                }
            }
            if !added.is_empty() {
                let keep = added[0].clone();
                put(engine, document, &keep)?;
                let stored = load(engine)?;
                if added
                    .iter()
                    .any(|account| stored["accounts"].get(account).is_none())
                {
                    return Err(Error::new(
                        "io",
                        "Cursor billing import verification failed",
                    ));
                }
            }
            Legacy::Imported(added.len())
        }
        None if !load(engine)?["accounts"]
            .as_object()
            .is_none_or(Map::is_empty) =>
        {
            Legacy::Refilled
        }
        None => {
            if rejected {
                return Ok(Legacy::AlreadyKept);
            }
            analytics_cache::put(engine, REJECTED_KEY, fingerprint.as_bytes())?;
            return Ok(Legacy::Kept);
        }
    };
    if read_legacy(root, &journal)? != journal_bytes {
        return Err(Error::new(
            "io",
            "Cursor billing journal changed during import",
        ));
    }
    remove(root, &file, &bytes)?;
    if let Some(journal_bytes) = journal_bytes {
        remove(root, &journal, &journal_bytes)?;
    }
    Ok(outcome)
}

pub(crate) fn open(root: &Path) -> BillingStore {
    let Some(host) = crate::analytics_storage::host(root) else {
        return BillingStore::None;
    };
    let engine = match host.analytics_engine() {
        Some(engine) => engine,
        None => return BillingStore::Unavailable(host.engine_unavailable_cause()),
    };
    open_with(&engine, root)
}

pub(crate) fn open_with(engine: &Arc<Engine>, root: &Path) -> BillingStore {
    match retire_legacy(engine, root) {
        Ok(Legacy::Absent | Legacy::AlreadyKept) => {}
        Ok(Legacy::Kept) => tracing::warn!("Cursor billing file kept until the store refills"),
        Ok(outcome) => tracing::info!(?outcome, "Cursor billing file moved into the store"),
        Err(error) => {
            tracing::warn!(code = error.code, "Cursor billing file kept");
        }
    }
    match load(engine) {
        Ok(document) => BillingStore::Saved(Arc::clone(engine), document),
        Err(error) => BillingStore::Unavailable(cause(&error)),
    }
}

pub(crate) fn settle(store: &BillingStore, answer: &mut Value) {
    let state = answer
        .as_object_mut()
        .and_then(|answer| answer.remove("billingState"));
    let (Some(state), BillingStore::Saved(engine, _)) = (state, store) else {
        return;
    };
    if let Err(error) = save(engine, &state) {
        tracing::warn!(code = error.code, "Cursor billing state not saved");
        let cause = if error.code == "invalid" {
            "bad_response"
        } else {
            cause(&error)
        };
        *answer = json!({"state": "unavailable", "cause": cause});
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    const ACCOUNT: &str = "0123456789abcdef";
    const OTHER: &str = "fedcba9876543210";

    fn open_store(dir: &Path) -> Arc<Engine> {
        Arc::new(
            aac_store::ops::open_engine(&dir.join("store").to_string_lossy(), None, None).unwrap(),
        )
    }

    fn checkpoint(through: i64) -> Value {
        json!({"from": through - 86_400_000, "through": through, "read_at": through,
            "newest": null, "forward_span": 86_400_000, "history_span": 86_400_000,
            "hours": {"1794036000000": {"rows": [{"h":"2026-11-07 08:00","m":"claude-sonnet-4-5",
            "i":17,"o":5,"cr":90,"cw":11,"n":1,"cents":0.0,"uncosted":1}], "unmeasured": 0,
            "unrecognized_models": 0}}})
    }

    fn legacy_file(root: &Path, rows: &[(&str, Value)]) -> Vec<u8> {
        let file = root.join("cache").join(LEGACY_FILE);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let db = rusqlite::Connection::open(&file).unwrap();
        db.execute_batch(
            "CREATE TABLE observations (account TEXT PRIMARY KEY, state TEXT NOT NULL);",
        )
        .unwrap();
        for (account, state) in rows {
            db.execute(
                "INSERT INTO observations VALUES (?1, ?2)",
                (*account, state.to_string()),
            )
            .unwrap();
        }
        drop(db);
        std::fs::read(&file).unwrap()
    }

    #[test]
    fn billing_state_survives_a_restart_from_the_store() {
        let home = tempfile::tempdir().unwrap();
        let engine = open_store(home.path());
        let BillingStore::Saved(_, document) = open_with(&engine, home.path()) else {
            panic!("store");
        };
        assert_eq!(document, empty());
        let mut answer = json!({"state": "read", "rows": [],
            "billingState": {"account": ACCOUNT, "checkpoint": checkpoint(1_794_067_200_000)}});
        settle(
            &BillingStore::Saved(Arc::clone(&engine), document),
            &mut answer,
        );
        assert_eq!(answer, json!({"state": "read", "rows": []}));
        engine.close().unwrap();
        drop(engine);

        let engine = open_store(home.path());
        let store = open_with(&engine, home.path());
        assert_eq!(
            store.document().unwrap()["accounts"][ACCOUNT],
            checkpoint(1_794_067_200_000)
        );
        assert!(!home.path().join("cache").join(LEGACY_FILE).exists());
        assert!(!home.path().join("cache").exists());
        engine.close().unwrap();
    }

    #[test]
    fn a_failed_save_keeps_the_last_rows_with_a_fixed_cause() {
        let home = tempfile::tempdir().unwrap();
        let engine = open_store(home.path());
        let store = open_with(&engine, home.path());
        let mut bad =
            json!({"state": "read", "billingState": {"account": "../x", "checkpoint": {}}});
        settle(&store, &mut bad);
        assert_eq!(
            bad,
            json!({"state": "unavailable", "cause": "bad_response"})
        );
        engine.close().unwrap();
        let mut closed = json!({"state": "read",
            "billingState": {"account": ACCOUNT, "checkpoint": checkpoint(1_794_067_200_000)}});
        settle(&store, &mut closed);
        assert_eq!(
            closed,
            json!({"state": "unavailable", "cause": "read_in_progress"})
        );
        let mut plain = json!({"state": "read",
            "billingState": {"account": ACCOUNT, "checkpoint": checkpoint(1)}});
        settle(&BillingStore::None, &mut plain);
        assert_eq!(plain, json!({"state": "read"}));
    }

    #[test]
    fn a_legacy_billing_file_is_imported_once_then_retired() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        let engine = open_store(root);
        save(
            &engine,
            &json!({"account": ACCOUNT, "checkpoint": checkpoint(1_794_067_200_000)}),
        )
        .unwrap();
        let bytes = legacy_file(
            root,
            &[
                (ACCOUNT, checkpoint(1_794_000_000_000)),
                (OTHER, checkpoint(1_794_060_000_000)),
            ],
        );
        std::fs::write(root.join("cache").join(LEGACY_JOURNAL), b"").unwrap();
        assert_eq!(retire_legacy(&engine, root).unwrap(), Legacy::Imported(1));
        let document = load(&engine).unwrap();
        assert_eq!(document["accounts"][ACCOUNT], checkpoint(1_794_067_200_000));
        assert_eq!(document["accounts"][OTHER], checkpoint(1_794_060_000_000));
        assert!(!root.join("cache").join(LEGACY_FILE).exists());
        assert!(!root.join("cache").join(LEGACY_JOURNAL).exists());
        assert_eq!(
            analytics_cache::archived(&engine, LEGACY_KEY).unwrap(),
            Some(bytes)
        );
        assert_eq!(retire_legacy(&engine, root).unwrap(), Legacy::Absent);
        engine.close().unwrap();
    }

    #[test]
    fn a_legacy_file_that_cannot_be_imported_is_kept_until_the_store_refills() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        let engine = open_store(root);
        let file = root.join("cache").join(LEGACY_FILE);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"not a database").unwrap();
        assert_eq!(retire_legacy(&engine, root).unwrap(), Legacy::Kept);
        assert!(file.is_file());
        let store = open_with(&engine, root);
        assert_eq!(store.document(), Some(&empty()));
        assert!(file.is_file());
        save(
            &engine,
            &json!({"account": ACCOUNT, "checkpoint": checkpoint(1_794_067_200_000)}),
        )
        .unwrap();
        assert_eq!(retire_legacy(&engine, root).unwrap(), Legacy::Refilled);
        assert!(!file.exists());
        assert_eq!(
            analytics_cache::archived(&engine, LEGACY_KEY)
                .unwrap()
                .as_deref(),
            Some(&b"not a database"[..])
        );
        engine.close().unwrap();
    }

    #[test]
    fn an_orphaned_legacy_journal_is_archived_and_removed() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        let engine = open_store(root);
        let journal = root.join("cache").join(LEGACY_JOURNAL);
        std::fs::create_dir_all(journal.parent().unwrap()).unwrap();
        let bytes = b"orphaned rollback data";
        std::fs::write(&journal, bytes).unwrap();

        assert_eq!(retire_legacy(&engine, root).unwrap(), Legacy::Absent);
        assert!(!journal.exists());
        assert_eq!(
            analytics_cache::archived(&engine, LEGACY_JOURNAL_KEY)
                .unwrap()
                .as_deref(),
            Some(&bytes[..])
        );
    }

    #[test]
    fn a_nonempty_legacy_journal_prevents_import_until_refill() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        let engine = open_store(root);
        let bytes = legacy_file(root, &[(ACCOUNT, checkpoint(1_000))]);
        let journal = root.join("cache").join(LEGACY_JOURNAL);
        let journal_bytes = b"interrupted rollback journal";
        std::fs::write(&journal, journal_bytes).unwrap();

        assert_eq!(retire_legacy(&engine, root).unwrap(), Legacy::Kept);
        assert_eq!(load(&engine).unwrap(), empty());
        assert!(journal.exists());
        assert!(root.join("cache").join(LEGACY_FILE).exists());
        assert_eq!(
            analytics_cache::archived(&engine, LEGACY_KEY).unwrap(),
            Some(bytes)
        );
        assert_eq!(
            analytics_cache::archived(&engine, LEGACY_JOURNAL_KEY)
                .unwrap()
                .as_deref(),
            Some(&journal_bytes[..])
        );

        save(
            &engine,
            &json!({"account": ACCOUNT, "checkpoint": checkpoint(2_000)}),
        )
        .unwrap();
        assert_eq!(retire_legacy(&engine, root).unwrap(), Legacy::Refilled);
        assert_eq!(
            load(&engine).unwrap()["accounts"][ACCOUNT],
            checkpoint(2_000)
        );
        assert!(!journal.exists());
        assert!(!root.join("cache").join(LEGACY_FILE).exists());
    }

    #[test]
    fn an_unchanged_unimportable_file_is_remembered_across_store_opens() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        let file = root.join("cache").join(LEGACY_FILE);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"not a database").unwrap();

        let engine = open_store(root);
        assert_eq!(retire_legacy(&engine, root).unwrap(), Legacy::Kept);
        engine.close().unwrap();
        drop(engine);

        let engine = open_store(root);
        open_with(&engine, root);
        assert_eq!(retire_legacy(&engine, root).unwrap(), Legacy::AlreadyKept);
        assert!(file.exists());
        let other = tempfile::tempdir().unwrap();
        let good = legacy_file(other.path(), &[]);
        std::fs::write(&file, good).unwrap();
        assert_eq!(retire_legacy(&engine, root).unwrap(), Legacy::Imported(0));
    }

    #[test]
    fn a_full_document_drops_the_least_recently_read_other_account() {
        let home = tempfile::tempdir().unwrap();
        let engine = open_store(home.path());
        let mut big = checkpoint(1_000);
        big["hours"]["0"] = json!({"rows": [{"pad": "x".repeat(MAX_DOCUMENT / 2)}]});
        save(&engine, &json!({"account": OTHER, "checkpoint": big})).unwrap();
        let mut current = checkpoint(2_000);
        current["hours"]["0"] = json!({"rows": [{"pad": "y".repeat(MAX_DOCUMENT / 2 + 1024)}]});
        save(&engine, &json!({"account": ACCOUNT, "checkpoint": current})).unwrap();
        let document = load(&engine).unwrap();
        assert!(document["accounts"].get(OTHER).is_none());
        assert!(document["accounts"].get(ACCOUNT).is_some());
        engine.close().unwrap();
    }
}
