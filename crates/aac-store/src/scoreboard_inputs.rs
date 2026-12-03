use crate::engine::{self, Engine};
use crate::error::Result;
use redb::{ReadableDatabase, ReadableTable, TableDefinition};

pub(crate) const TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("scoreboard_inputs_v1");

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

pub fn get(engine: &Engine, scope: &[u8; 32], input: Input) -> Result<Option<Vec<u8>>> {
    engine.with_db(|db| {
        let txn = db.begin_read()?;
        let table = txn.open_table(TABLE)?;
        Ok(table
            .get(input.key())?
            .and_then(|value| value.value().strip_prefix(scope.as_slice()).map(<[u8]>::to_vec)))
    })
}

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

pub struct ScratchRead(redb::ReadTransaction);

impl ScratchRead {
    pub fn for_each(&self, prefix: &str, mut visit: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
        let table = self.0.open_table(TABLE)?;
        for item in table.range(prefix..)? {
            let (key, value) = item?;
            if !key.value().starts_with(prefix) {
                break;
            }
            visit(value.value())?;
        }
        Ok(())
    }
}

pub struct ScratchWrite<'db>(redb::Table<'db, &'static str, &'static [u8]>);

impl ScratchWrite<'_> {
    pub fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        Ok(self.0.get(key)?.map(|value| value.value().to_vec()))
    }

    pub fn put(&mut self, key: &str, bytes: &[u8]) -> Result<()> {
        self.0.insert(key, bytes)?;
        Ok(())
    }

    pub fn remove(&mut self, key: &str) -> Result<()> {
        self.0.remove(key)?;
        Ok(())
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&str) -> bool) -> Result<()> {
        self.0.retain(|key, _| keep(key))?;
        Ok(())
    }
}

impl Scratch {
    pub fn rewrite<T>(&self, f: impl FnOnce(&mut ScratchWrite<'_>) -> Result<T>) -> Result<T> {
        let mut write = self.0.begin_write()?;
        write.set_durability(redb::Durability::None)?;
        let result = f(&mut ScratchWrite(write.open_table(TABLE)?))?;
        write.commit()?;
        Ok(result)
    }

    pub fn snapshot(&self) -> Result<ScratchRead> {
        Ok(ScratchRead(self.0.begin_read()?))
    }
}
