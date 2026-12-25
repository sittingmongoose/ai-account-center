use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

pub(super) const TURNS: usize = 16;
pub(super) const ADMITTED: usize = 48;
pub(super) const WAIT: Duration = Duration::from_millis(250);

#[derive(Clone)]
pub(super) struct Turns {
    permits: Arc<Semaphore>,
    admitted: Arc<Semaphore>,
}

pub(super) struct Turn {
    _admitted: OwnedSemaphorePermit,
    _permit: OwnedSemaphorePermit,
}

impl Turns {
    pub(super) fn new() -> Self {
        Self {
            permits: Arc::new(Semaphore::new(TURNS)),
            admitted: Arc::new(Semaphore::new(ADMITTED)),
        }
    }

    pub(super) async fn take(&self) -> Option<Turn> {
        let admitted = self.admitted.clone().try_acquire_owned().ok()?;
        let permit = tokio::time::timeout(WAIT, self.permits.clone().acquire_owned())
            .await
            .ok()?
            .ok()?;
        Some(Turn {
            _admitted: admitted,
            _permit: permit,
        })
    }

    #[cfg(test)]
    pub(super) fn taken(&self) -> usize {
        ADMITTED - self.admitted.available_permits()
    }

    pub(super) fn try_take(&self) -> Option<Turn> {
        let admitted = self.admitted.clone().try_acquire_owned().ok()?;
        let permit = self.permits.clone().try_acquire_owned().ok()?;
        Some(Turn {
            _admitted: admitted,
            _permit: permit,
        })
    }
}
