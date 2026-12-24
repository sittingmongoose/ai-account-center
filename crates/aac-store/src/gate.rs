use crate::engine::Logs;
use crate::error::Result;
use crate::fail;
use redb::{Database, Durability, ReadTransaction, ReadableDatabase, WriteTransaction};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};

pub type Ask<'a> = &'a dyn Fn() -> Result<()>;

pub struct Gate {
    refusing: AtomicBool,
    jobs: RwLock<()>,
    logs: Mutex<Logs>,
    database: RwLock<Option<Database>>,
    #[cfg(test)]
    on_ask: Mutex<Option<Box<dyn FnMut() + Send>>>,
}

pub struct Db<'a> {
    database: &'a Database,
    gate: &'a Gate,
}

impl Db<'_> {
    pub fn begin_read(&self) -> Result<ReadTransaction> {
        Ok(self.database.begin_read()?)
    }

    pub fn ask(&self) -> Result<()> {
        self.gate.ask()
    }
}

pub fn begin(db: &Db<'_>) -> Result<WriteTransaction> {
    db.ask()?;
    begin_alone(db.database)
}

pub(crate) fn begin_alone(database: &Database) -> Result<WriteTransaction> {
    let mut txn = database.begin_write()?;
    txn.set_durability(Durability::Immediate)?;
    txn.set_quick_repair(true);
    Ok(txn)
}

pub(crate) struct Job<'a> {
    _running: RwLockReadGuard<'a, ()>,
}

pub(crate) struct Closing<'a> {
    gate: &'a Gate,
    _jobs: RwLockWriteGuard<'a, ()>,
    pub logs: MutexGuard<'a, Logs>,
    database: RwLockWriteGuard<'a, Option<Database>>,
}

impl Closing<'_> {
    pub fn database(&self) -> Option<&Database> {
        self.database.as_ref()
    }

    pub fn finish(mut self) {
        *self.database = None;
        self.gate.refuse();
    }
}

impl Gate {
    pub(crate) fn new(logs: Logs, database: Database) -> Self {
        Self {
            refusing: AtomicBool::new(false),
            jobs: RwLock::new(()),
            logs: Mutex::new(logs),
            database: RwLock::new(Some(database)),
            #[cfg(test)]
            on_ask: Mutex::new(None),
        }
    }

    pub(crate) fn ask(&self) -> Result<()> {
        #[cfg(test)]
        if let Some(on_ask) = self.on_ask.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
            on_ask();
        }
        self.admitted()
    }

    fn admitted(&self) -> Result<()> {
        if self.refusing.load(Ordering::Acquire) {
            fail!("closed", "the store is closing");
        }
        Ok(())
    }

    pub(crate) fn refuse(&self) {
        self.refusing.store(true, Ordering::Release);
    }

    pub(crate) fn logs(&self) -> Result<MutexGuard<'_, Logs>> {
        self.ask()?;
        let logs = self.logs.lock().unwrap_or_else(|p| p.into_inner());
        self.admitted()?;
        Ok(logs)
    }

    pub(crate) fn with_db<T>(&self, work: impl FnOnce(&Db<'_>) -> Result<T>) -> Result<T> {
        self.ask()?;
        let database = self.database.read().unwrap_or_else(|p| p.into_inner());
        self.admitted()?;
        match database.as_ref() {
            Some(database) => work(&Db { database, gate: self }),
            None => fail!("closed", "the store is closed"),
        }
    }

    pub(crate) fn database_alone(&self) -> Result<RwLockWriteGuard<'_, Option<Database>>> {
        self.ask()?;
        let database = self.database.write().unwrap_or_else(|p| p.into_inner());
        self.admitted()?;
        Ok(database)
    }

    pub(crate) fn job(&self) -> Result<Job<'_>> {
        self.ask()?;
        let running = self.jobs.read().unwrap_or_else(|p| p.into_inner());
        self.admitted()?;
        Ok(Job { _running: running })
    }

    pub(crate) fn close(&self) -> Closing<'_> {
        Closing {
            gate: self,
            _jobs: self.jobs.write().unwrap_or_else(|p| p.into_inner()),
            logs: self.logs.lock().unwrap_or_else(|p| p.into_inner()),
            database: self.database.write().unwrap_or_else(|p| p.into_inner()),
        }
    }
}

#[cfg(test)]
mod tests;
