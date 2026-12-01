//! Derived Scoreboard inputs. The table name versions its format independently of the
//! Store schema: older readers can open the same history and ignore these rows.

use crate::engine::{self, Engine};
use crate::error::Result;
use redb::{ReadableDatabase, TableDefinition};

pub(crate) const TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("scoreboard_inputs_v1");

/// Independently refreshed inputs. Each slot keeps only the current share's bytes.
#[derive(Clone, Copy)]
pub enum Input {
    Catalog,
    Ingest,
    Seed,
}

impl Input {
    fn key(self) -> &'static str {
        match self {
            Self::Catalog => "catalog",
            Self::Ingest => "ingest",
            Self::Seed => "seed",
        }
    }
}

/// Read the bytes only if they belong to this share. The owner supplies a hash of its
/// configured root, so the Store keeps no additional copy of the absolute share path.
pub fn get(engine: &Engine, scope: &[u8; 32], input: Input) -> Result<Option<Vec<u8>>> {
    engine.with_db(|db| {
        let txn = db.begin_read()?;
        let table = txn.open_table(TABLE)?;
        Ok(table
            .get(input.key())?
            .and_then(|value| value.value().strip_prefix(scope.as_slice()).map(<[u8]>::to_vec)))
    })
}

/// Publish one complete input; a failed write leaves its previous bytes readable.
pub fn put(engine: &Engine, scope: &[u8; 32], input: Input, bytes: &[u8]) -> Result<()> {
    engine.with_db(|db| {
        let txn = engine::begin(db)?;
        let mut value = Vec::with_capacity(scope.len() + bytes.len());
        value.extend_from_slice(scope);
        value.extend_from_slice(bytes);
        txn.open_table(TABLE)?.insert(input.key(), value.as_slice())?;
        txn.commit()?;
        Ok(())
    })
}

/// Session-local projections for the share-only path and inputs that must never
/// reach a durable Store backup. The caller supplies an anonymous private file.
pub struct Scratch(redb::Database);

impl Scratch {
    pub fn open(file: std::fs::File) -> Result<Self> {
        let backend = redb::backends::FileBackend::new(file)?;
        let db = redb::Builder::new()
            .set_cache_size(1 << 20)
            .create_with_backend(backend)?;
        let write = db.begin_write()?;
        write.open_table(TABLE)?;
        write.commit()?;
        Ok(Self(db))
    }

    pub fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        let read = self.0.begin_read()?;
        let table = read.open_table(TABLE)?;
        Ok(table.get(key)?.map(|v| v.value().to_vec()))
    }

    pub fn put(&self, key: &str, bytes: &[u8]) -> Result<()> {
        let mut write = self.0.begin_write()?;
        write.set_durability(redb::Durability::None)?;
        write.open_table(TABLE)?.insert(key, bytes)?;
        write.commit()?;
        Ok(())
    }
}
