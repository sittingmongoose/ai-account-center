use crate::engine::{self, Engine};
use crate::error::Result;
use redb::{ReadableDatabase, ReadableTable, TableDefinition};
use serde_json::Value;

pub(crate) const TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("analytics_cache");

pub fn answer_generation(engine: &Engine) -> Result<String> {
    engine.with_db(|db| {
        let txn = db.begin_read()?;
        let table = txn.open_table(crate::db::CHECKPOINT)?;
        let mut bytes = Vec::new();
        for row in table.iter()? {
            let (key, value) = row?;
            bytes.extend_from_slice(&(key.value().len() as u64).to_le_bytes());
            bytes.extend_from_slice(key.value().as_bytes());
            let cp: crate::db::Checkpoint = crate::msgpack::from_bytes(value.value())?;
            let logical = crate::msgpack::to_bytes(&(
                cp.last_sequence_id,
                cp.last_event_id,
                cp.survivor_prefix_sha256,
                cp.projector_schema_version,
            ))?;
            bytes.extend_from_slice(&(logical.len() as u64).to_le_bytes());
            bytes.extend_from_slice(&logical);
        }
        bytes.extend_from_slice(b"meta");
        let meta = txn.open_table(crate::db::META)?;
        for row in meta.iter()? {
            let (key, value) = row?;
            if matches!(
                key.value(),
                "clean_shutdown"
                    | "last_verify_ms"
                    | "last_verify_try_ms"
                    | "last_compact_ms"
                    | "last_backup_ms"
                    | "last_share_backup_ms"
                    | "backup_readings_seq"
                    | crate::engine::STATS_META
                    | crate::engine::VERIFIED_GENERATION_META
            ) {
                continue;
            }
            bytes.extend_from_slice(&(key.value().len() as u64).to_le_bytes());
            bytes.extend_from_slice(key.value().as_bytes());
            bytes.extend_from_slice(&(value.value().len() as u64).to_le_bytes());
            bytes.extend_from_slice(value.value());
        }
        Ok(aac_core::sha256_hex(&bytes))
    })
}

pub fn get(engine: &Engine, key: &str) -> Result<Option<Vec<u8>>> {
    engine.with_db(|db| {
        let txn = db.begin_read()?;
        let table = txn.open_table(TABLE)?;
        Ok(table.get(key)?.map(|value| value.value().to_vec()))
    })
}

pub fn read_only(dir: &std::path::Path, key: &str) -> Result<Option<Vec<u8>>> {
    let Some(db) = engine::open_read_only(dir)? else {
        return Ok(None);
    };
    match db.begin_read()?.open_table(TABLE) {
        Ok(table) => Ok(table.get(key)?.map(|value| value.value().to_vec())),
        Err(redb::TableError::TableDoesNotExist(_)) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub fn put(engine: &Engine, key: &str, bytes: &[u8]) -> Result<()> {
    engine.with_db(|db| {
        let txn = engine::begin(db)?;
        txn.open_table(TABLE)?.insert(key, bytes)?;
        txn.commit()?;
        Ok(())
    })
}

pub fn update(engine: &Engine, key: &str, update: impl FnOnce(Option<&[u8]>) -> Option<Vec<u8>>) -> Result<()> {
    engine.with_db(|db| {
        let txn = engine::begin(db)?;
        {
            let mut table = txn.open_table(TABLE)?;
            let next = {
                let previous = table.get(key)?;
                update(previous.as_ref().map(|value| value.value()))
            };
            if let Some(next) = next {
                table.insert(key, next.as_slice())?;
            }
        }
        txn.commit()?;
        Ok(())
    })
}

pub fn put_many(engine: &Engine, values: &[(String, Vec<u8>)]) -> Result<()> {
    if values.is_empty() {
        return Ok(());
    }
    engine.with_db(|db| {
        let txn = engine::begin(db)?;
        {
            let mut table = txn.open_table(TABLE)?;
            for (key, bytes) in values {
                table.insert(key.as_str(), bytes.as_slice())?;
            }
        }
        txn.commit()?;
        Ok(())
    })
}

pub fn read_each(engine: &Engine, keys: &[String], mut each: impl FnMut(&str, &[u8]) -> Result<()>) -> Result<()> {
    engine.with_db(|db| {
        let txn = db.begin_read()?;
        let table = txn.open_table(TABLE)?;
        for key in keys {
            if let Some(value) = table.get(key.as_str())? {
                each(key, value.value())?;
            }
        }
        Ok(())
    })
}

pub fn replace_many(engine: &Engine, values: &[(String, Vec<u8>)], removed: &[String]) -> Result<()> {
    if values.is_empty() && removed.is_empty() {
        return Ok(());
    }
    engine.with_db(|db| {
        let txn = engine::begin(db)?;
        {
            let mut table = txn.open_table(TABLE)?;
            for key in removed {
                table.remove(key.as_str())?;
            }
            for (key, bytes) in values {
                table.insert(key.as_str(), bytes.as_slice())?;
            }
        }
        txn.commit()?;
        Ok(())
    })
}

pub struct Rewrite<'t> {
    engine: &'t Engine,
    table: redb::Table<'t, &'static str, &'static [u8]>,
    commit: bool,
}

impl Rewrite<'_> {
    pub fn read<T>(&self, key: &str, read: impl FnOnce(&[u8]) -> T) -> Result<Option<T>> {
        self.engine.gate.ask()?;
        Ok(self.table.get(key)?.map(|value| read(value.value())))
    }

    pub fn insert(&mut self, key: &str, bytes: &[u8]) -> Result<()> {
        self.engine.gate.ask()?;
        self.table.insert(key, bytes)?;
        Ok(())
    }

    pub fn insert_json(&mut self, key: &str, len: usize, value: &(impl serde::Serialize + ?Sized)) -> Result<()> {
        self.engine.gate.ask()?;
        let mut storage = self.table.insert_reserve(key, len)?;
        let mut bytes: &mut [u8] = storage.as_mut();
        serde_json::to_writer(&mut bytes, value)?;
        if !bytes.is_empty() {
            crate::fail!(
                "invalid",
                "the reserved Analytics cache length did not match the encoded value"
            );
        }
        Ok(())
    }

    pub fn remove(&mut self, key: &str) -> Result<()> {
        self.engine.gate.ask()?;
        self.table.remove(key)?;
        Ok(())
    }

    pub fn commit(&mut self) {
        self.commit = true;
    }
}

pub fn rewrite<T>(engine: &Engine, change: impl FnOnce(&mut Rewrite<'_>) -> Result<T>) -> Result<(T, Result<()>)> {
    engine.with_db(|db| {
        let txn = engine::begin(db)?;
        let (out, commit) = {
            let mut rewrite = Rewrite {
                engine,
                table: txn.open_table(TABLE)?,
                commit: false,
            };
            let out = change(&mut rewrite)?;
            (out, rewrite.commit)
        };
        if commit {
            Ok((out, txn.commit().map_err(Into::into)))
        } else {
            txn.abort()?;
            Ok((out, Ok(())))
        }
    })
}

pub fn rewrite_prefixed(
    engine: &Engine,
    prefixes: &[&str],
    mut change: impl FnMut(&str, &[u8]) -> Result<Option<Vec<u8>>>,
) -> Result<Vec<String>> {
    engine.with_db(|db| {
        let txn = engine::begin(db)?;
        let mut writes: Vec<(String, Vec<u8>)> = Vec::new();
        {
            let mut table = txn.open_table(TABLE)?;
            for prefix in prefixes {
                for item in table.range(*prefix..)? {
                    let (key, bytes) = item?;
                    if !key.value().starts_with(prefix) {
                        break;
                    }
                    db.ask()?;
                    if let Some(new) = change(key.value(), bytes.value())? {
                        writes.push((key.value().to_owned(), new));
                    }
                }
            }
            for (key, bytes) in &writes {
                table.insert(key.as_str(), bytes.as_slice())?;
            }
        }
        if writes.is_empty() {
            txn.abort()?;
        } else {
            txn.commit()?;
        }
        Ok(writes.into_iter().map(|(key, _)| key).collect())
    })
}

pub fn remove(engine: &Engine, key: &str) -> Result<()> {
    engine.with_db(|db| {
        let txn = engine::begin(db)?;
        txn.open_table(TABLE)?.remove(key)?;
        txn.commit()?;
        Ok(())
    })
}

pub fn archive(engine: &Engine, files: &[(String, Vec<u8>)]) -> Result<()> {
    engine.with_db(|db| {
        let txn = engine::begin(db)?;
        {
            let mut table = txn.open_table(TABLE)?;
            for (path, bytes) in files {
                db.ask()?;
                let digest = aac_core::sha256_hex(bytes);
                let blob = format!("blob/{path}/{digest}");
                if table.get(blob.as_str())?.is_none() {
                    table.insert(blob.as_str(), bytes.as_slice())?;
                }
                table.insert(path.as_str(), digest.as_bytes())?;
            }
        }
        txn.commit()?;
        Ok(())
    })
}

pub fn archived(engine: &Engine, path: &str) -> Result<Option<Vec<u8>>> {
    engine.with_db(|db| {
        let txn = db.begin_read()?;
        let table = txn.open_table(TABLE)?;
        let Some(digest) = table.get(path)? else {
            return Ok(None);
        };
        let digest = std::str::from_utf8(digest.value())?;
        let key = format!("blob/{path}/{digest}");
        let bytes = table
            .get(key.as_str())?
            .ok_or_else(|| crate::error::Error::new("io", "missing Analytics archive bytes"))?;
        if aac_core::sha256_hex(bytes.value()) != digest {
            crate::fail!("io", "Analytics archive hash mismatch");
        }
        Ok(Some(bytes.value().to_vec()))
    })
}

pub fn archived_index(engine: &Engine, prefix: &str) -> Result<Vec<(String, String)>> {
    engine.with_db(|db| {
        let txn = db.begin_read()?;
        let table = txn.open_table(TABLE)?;
        let mut paths = Vec::new();
        for entry in table.range(prefix..)? {
            let (path, digest) = entry?;
            if !path.value().starts_with(prefix) {
                break;
            }
            paths.push((path.value().to_owned(), std::str::from_utf8(digest.value())?.to_owned()));
        }
        Ok(paths)
    })
}

pub fn clear_remote_folders(engine: &Engine) -> Result<u64> {
    const PREFIX: &str = "blob/legacy/cache/analytics-remote-v1/";
    engine.with_db(|db| {
        let txn = engine::begin(db)?;
        let mut cleared = 0;
        {
            let mut table = txn.open_table(TABLE)?;
            let mut scrubbed = Vec::new();
            for item in table.range(PREFIX.."blob/legacy/cache/analytics-remote-v10")? {
                db.ask()?;
                let (key, bytes) = item?;
                let Ok(mut value) = serde_json::from_slice::<Value>(bytes.value()) else {
                    continue;
                };
                let Some(sessions) = value["sessions"].as_object_mut() else {
                    continue;
                };
                let mut changed = 0;
                for session in sessions.values_mut() {
                    if session.get("cwd").is_some_and(|cwd| !cwd.is_null()) {
                        session["cwd"] = Value::Null;
                        changed += 1;
                    }
                }
                if changed > 0 {
                    cleared += changed;
                    scrubbed.push((key.value().to_owned(), serde_json::to_vec(&value)?));
                }
            }
            for (key, bytes) in scrubbed {
                let Some((path, old_digest)) = key.strip_prefix("blob/").and_then(|key| key.rsplit_once('/')) else {
                    continue;
                };
                let digest = aac_core::sha256_hex(&bytes);
                let latest = table
                    .get(path)?
                    .is_some_and(|value| value.value() == old_digest.as_bytes());
                table.insert(format!("blob/{path}/{digest}").as_str(), bytes.as_slice())?;
                if latest {
                    table.insert(path, digest.as_bytes())?;
                }
                table.remove(key.as_str())?;
            }
        }
        txn.commit()?;
        Ok(cleared)
    })
}
