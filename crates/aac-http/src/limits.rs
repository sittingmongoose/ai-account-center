use crate::table::Pool;
use aac_views::decline::Decline;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;
use tokio::sync::Semaphore;

pub(crate) const READ_PERMITS: usize = 8;
pub(crate) const STORE_PERMITS: usize = 4;
pub(crate) const STATUS_PERMITS: usize = 4;
pub(crate) const RESET_PERMITS: usize = 4;
pub(crate) const RESET_WAIT: Duration = Duration::from_secs(5);
pub(crate) const STATUS_WAIT: Duration = Duration::from_millis(8);

#[derive(Clone)]
pub(crate) struct Limits {
    reads: Arc<Semaphore>,
    store: Arc<Semaphore>,
    status: Arc<Semaphore>,
    reset: Arc<Semaphore>,
}

struct CancelOnDrop(Arc<AtomicBool>);
impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

impl Limits {
    pub(crate) fn new() -> Self {
        Self {
            reads: Arc::new(Semaphore::new(READ_PERMITS)),
            store: Arc::new(Semaphore::new(STORE_PERMITS)),
            status: Arc::new(Semaphore::new(STATUS_PERMITS)),
            reset: Arc::new(Semaphore::new(RESET_PERMITS)),
        }
    }

    pub(crate) async fn blocking<T, F>(&self, pool: Pool, work: F) -> Result<T, Decline>
    where
        T: Send + 'static,
        F: FnOnce() -> Result<T, Decline> + Send + 'static,
    {
        self.blocking_for(pool, Duration::ZERO, work).await
    }

    pub(crate) async fn blocking_status<T, F>(&self, work: F) -> Result<T, Decline>
    where
        T: Send + 'static,
        F: FnOnce() -> Result<T, Decline> + Send + 'static,
    {
        self.blocking_for(Pool::Status, STATUS_WAIT, work).await
    }

    pub(crate) async fn blocking_for<T, F>(
        &self,
        pool: Pool,
        wait: Duration,
        work: F,
    ) -> Result<T, Decline>
    where
        T: Send + 'static,
        F: FnOnce() -> Result<T, Decline> + Send + 'static,
    {
        let semaphore = match pool {
            Pool::Reads => &self.reads,
            Pool::Store => &self.store,
            Pool::Status => &self.status,
            Pool::Reset => &self.reset,
        };
        let permit = if wait.is_zero() {
            semaphore
                .clone()
                .try_acquire_owned()
                .map_err(|_| Decline::Busy)?
        } else {
            match tokio::time::timeout(wait, semaphore.clone().acquire_owned()).await {
                Ok(Ok(permit)) => permit,
                _ => return Err(Decline::Busy),
            }
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        let flag = cancelled.clone();
        let _cancel = CancelOnDrop(cancelled);
        let task = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            if flag.load(Ordering::Acquire) {
                return Err(Decline::Deadline);
            }
            work()
        });
        task.await.unwrap_or(Err(Decline::Internal))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aac_test_support::Heartbeat;
    use std::{sync::atomic::AtomicUsize, time::Duration};

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_full_pool_declines_busy_and_never_runs_more_than_its_permits() {
        use futures_util::FutureExt;

        let limits = Limits::new();
        let running = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let mut calls = Vec::new();
        let mut releases = Vec::new();
        for _ in 0..READ_PERMITS {
            let (running, peak) = (running.clone(), peak.clone());
            let (started, wait_for_start) = tokio::sync::oneshot::channel();
            let (release, wait_for_release) = std::sync::mpsc::channel();
            let mut call = Box::pin(limits.blocking(Pool::Reads, move || {
                let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(now, Ordering::SeqCst);
                let _ = started.send(());
                let _ = wait_for_release.recv();
                running.fetch_sub(1, Ordering::SeqCst);
                Ok(())
            }));
            releases.push(release);
            assert!(call.as_mut().now_or_never().is_none());
            tokio::time::timeout(Duration::from_secs(10), wait_for_start)
                .await
                .expect("admitted work started")
                .expect("worker signaled its start");
            calls.push(call);
        }

        for _ in READ_PERMITS..20 {
            assert_eq!(
                limits.blocking(Pool::Reads, || Ok(())).await,
                Err(Decline::Busy),
                "the rest decline at once"
            );
        }
        for call in calls {
            assert!(
                tokio::time::timeout(Duration::ZERO, call).await.is_err(),
                "the admitted requests hit the deadline"
            );
        }
        assert!(matches!(
            limits.blocking(Pool::Reads, || Ok(())).await,
            Err(Decline::Busy)
        ));
        for release in releases {
            release.send(()).expect("worker still holds its permit");
        }
        let permits = u32::try_from(READ_PERMITS).expect("read permit count");
        drop(
            tokio::time::timeout(Duration::from_secs(10), limits.reads.acquire_many(permits))
                .await
                .expect("workers returned all permits")
                .expect("read pool remains open"),
        );
        assert!(limits.blocking(Pool::Reads, || Ok(())).await.is_ok());
        assert_eq!(peak.load(Ordering::SeqCst), READ_PERMITS);
    }

    #[test]
    fn a_request_dropped_before_its_task_starts_cancels_the_work() -> std::io::Result<()> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .max_blocking_threads(1)
            .enable_all()
            .build()?;
        let ran = Arc::new(AtomicUsize::new(0));
        let counter = ran.clone();
        runtime.block_on(async move {
            let limits = Limits::new();
            let holder = tokio::task::spawn_blocking(|| {
                std::thread::sleep(Duration::from_millis(300));
            });
            tokio::time::sleep(Duration::from_millis(20)).await;
            let request = limits.blocking(Pool::Store, move || {
                counter.fetch_add(1, Ordering::SeqCst);
                Ok(())
            });
            assert!(
                tokio::time::timeout(Duration::from_millis(50), request)
                    .await
                    .is_err()
            );
            let _ = holder.await;
            tokio::time::sleep(Duration::from_millis(50)).await;
            for _ in 0..STORE_PERMITS {
                assert!(limits.blocking(Pool::Store, || Ok(())).await.is_ok());
            }
        });
        assert_eq!(ran.load(Ordering::SeqCst), 0, "cancelled work never ran");
        Ok(())
    }

    struct Held {
        release: std::sync::mpsc::Sender<()>,
        tasks: Vec<tokio::task::JoinHandle<()>>,
    }

    impl Held {
        async fn release(self) {
            for _ in 0..self.tasks.len() {
                let _ = self.release.send(());
            }
            for task in self.tasks {
                match tokio::time::timeout(Duration::from_secs(10), task).await {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => panic!("a held-pool task failed: {error}"),
                    Err(_) => panic!("a held-pool task did not finish within 10 seconds"),
                }
            }
        }
    }

    async fn held(limits: &Limits, pool: Pool, n: usize, running: &Arc<AtomicUsize>) -> Held {
        let (release, waiting) = std::sync::mpsc::channel::<()>();
        let waiting = Arc::new(std::sync::Mutex::new(waiting));
        let mut tasks = Vec::new();
        for _ in 0..n {
            let failure = Arc::new(std::sync::Mutex::new(None::<String>));
            let (limits, running, waiting, failure) = (
                limits.clone(),
                running.clone(),
                waiting.clone(),
                failure.clone(),
            );
            tasks.push(tokio::spawn(async move {
                let failure_inner = failure.clone();
                let result = limits
                    .blocking(pool, move || {
                        running.fetch_add(1, Ordering::SeqCst);
                        let waiting = waiting.lock().unwrap_or_else(|p| p.into_inner());
                        match waiting.recv_timeout(Duration::from_secs(60)) {
                            Ok(()) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {}
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                                let message = format!(
                                    "the held {pool:?} permit was not released within 60 seconds"
                                );
                                *failure_inner.lock().unwrap_or_else(|p| p.into_inner()) =
                                    Some(message.clone());
                                panic!("{message}");
                            }
                        }
                        running.fetch_sub(1, Ordering::SeqCst);
                        Ok(())
                    })
                    .await;
                if let Err(decline) = result {
                    let message = failure
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .take()
                        .unwrap_or_else(|| {
                            format!("the held {pool:?} fixture failed while holding its permit")
                        });
                    panic!("{message} (blocking returned {decline:?})");
                }
            }));
        }
        let until = std::time::Instant::now() + Duration::from_secs(30);
        while running.load(Ordering::SeqCst) < n {
            assert!(
                std::time::Instant::now() < until,
                "the permits were not taken"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        Held { release, tasks }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_full_read_pool_does_not_make_a_status_read_busy() {
        let limits = Limits::new();
        let running = Arc::new(AtomicUsize::new(0));
        let hold = held(&limits, Pool::Reads, READ_PERMITS, &running).await;
        let mut fastest = Duration::MAX;
        let mut timings = Vec::new();
        for _ in 0..8 {
            let elapsed = tokio::time::timeout(Duration::from_secs(10), async {
                let started = std::time::Instant::now();
                assert_eq!(limits.blocking_status(|| Ok(1)).await, Ok(1));
                started.elapsed()
            })
            .await
            .expect("the status read did not return within 10 seconds");
            timings.push(elapsed);
            fastest = fastest.min(elapsed);
        }
        assert!(
            fastest < Duration::from_millis(200),
            "the fastest status read took {fastest:?}; timings {timings:?}"
        );
        let busy = tokio::time::timeout(
            Duration::from_secs(10),
            limits.blocking(Pool::Reads, || Ok(())),
        )
        .await
        .expect("the Reads busy probe did not return within 10 seconds");
        assert!(matches!(busy, Err(Decline::Busy)));
        hold.release().await;
    }

    #[tokio::test]
    async fn a_status_read_waits_a_few_milliseconds_then_declines_busy() {
        let limits = Limits::new();
        let mut permits = Vec::new();
        for _ in 0..STATUS_PERMITS {
            permits.push(
                limits
                    .status
                    .clone()
                    .acquire_owned()
                    .await
                    .expect("a status permit"),
            );
        }
        tokio::time::pause();
        let started = tokio::time::Instant::now();
        let heartbeat = Heartbeat::start();
        assert_eq!(limits.blocking_status(|| Ok(())).await, Err(Decline::Busy));
        heartbeat.assert_never_blocked("the wait of a status read");
        let elapsed = started.elapsed();
        tokio::time::resume();
        assert!(
            elapsed <= Duration::from_millis(20),
            "the wait is a few ms, not the hold: {elapsed:?}"
        );
        drop(permits);
        let waited = tokio::time::timeout(
            Duration::from_secs(10),
            limits.blocking_for(Pool::Status, Duration::from_millis(500), || Ok(7)),
        )
        .await
        .expect("the held-pool wait probe did not return within 10 seconds");
        assert_eq!(waited, Ok(7));
    }
}
