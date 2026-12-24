use std::{
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const BEAT: Duration = Duration::from_millis(10);
const BLOCKED_BEATS: u64 = 100;
const LAST_STEP: Duration = Duration::from_millis(1);
const FAR_PAST_THE_LIMIT: Duration = Duration::from_secs(3_600);
const WAIT_LIMIT: Duration = Duration::from_secs(60);

pub struct Heartbeat {
    beats: Arc<AtomicU64>,
    stopped: Arc<AtomicBool>,
}

impl Heartbeat {
    pub fn start() -> Self {
        let beats = Arc::new(AtomicU64::new(0));
        let stopped = Arc::new(AtomicBool::new(false));
        let (count, stop) = (Arc::clone(&beats), Arc::clone(&stopped));
        thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                thread::sleep(BEAT);
                count.fetch_add(1, Ordering::Relaxed);
            }
        });
        Self { beats, stopped }
    }

    #[track_caller]
    pub fn assert_never_blocked(&self, what: &str) {
        let beats = self.beats.load(Ordering::Relaxed);
        assert!(
            beats < BLOCKED_BEATS,
            "{what} blocked its thread: another thread slept {beats} times meanwhile"
        );
    }
}

impl Drop for Heartbeat {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Relaxed);
    }
}

enum Phase {
    Unasked,
    BeforeReady,
    LastStep,
    Ended { late_asks: u64, since: Heartbeat },
    Missing,
}

pub struct DrivenClock {
    start: Instant,
    limit: Duration,
    missing: &'static str,
    ready: Box<dyn Fn() -> bool + Send + Sync>,
    at_limit: Box<dyn Fn() + Send + Sync>,
    phase: Mutex<Phase>,
}

impl DrivenClock {
    pub fn new(
        limit: Duration,
        missing: &'static str,
        ready: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Self {
        Self {
            start: Instant::now(),
            limit,
            missing,
            ready: Box::new(ready),
            at_limit: Box::new(|| {}),
            phase: Mutex::new(Phase::Unasked),
        }
    }

    pub fn at_limit(mut self, act: impl Fn() + Send + Sync + 'static) -> Self {
        self.at_limit = Box::new(act);
        self
    }

    pub fn start(&self) -> Instant {
        self.start
    }

    pub fn now(&self) -> Instant {
        let mut phase = self.phase.lock().unwrap_or_else(PoisonError::into_inner);
        match &mut *phase {
            Phase::Unasked => {
                *phase = Phase::BeforeReady;
                self.start
            }
            Phase::BeforeReady if !(self.ready)() => {
                if self.start.elapsed() < WAIT_LIMIT {
                    self.start
                } else {
                    *phase = Phase::Missing;
                    self.start + self.limit + FAR_PAST_THE_LIMIT
                }
            }
            Phase::BeforeReady => {
                *phase = Phase::LastStep;
                self.start + self.limit - LAST_STEP
            }
            Phase::LastStep => {
                (self.at_limit)();
                *phase = Phase::Ended {
                    late_asks: 0,
                    since: Heartbeat::start(),
                };
                self.start + self.limit
            }
            Phase::Ended { late_asks, .. } => {
                *late_asks += 1;
                self.start + self.limit + FAR_PAST_THE_LIMIT
            }
            Phase::Missing => self.start + self.limit + FAR_PAST_THE_LIMIT,
        }
    }

    #[track_caller]
    pub fn assert_deadline_kept(&self, what: &str) {
        match &*self.phase.lock().unwrap_or_else(PoisonError::into_inner) {
            Phase::Ended { late_asks: 0, .. } => {}
            Phase::Ended { .. } => {
                panic!(
                    "{what} was still waiting after its {:?} deadline",
                    self.limit
                )
            }
            Phase::Missing => panic!("{} within {:?}", self.missing, WAIT_LIMIT),
            _ => panic!(
                "{what} stopped waiting before its {:?} deadline",
                self.limit
            ),
        }
    }

    #[track_caller]
    pub fn assert_returned_at_the_deadline(&self, what: &str) {
        self.assert_deadline_kept(what);
        if let Phase::Ended { since, .. } =
            &*self.phase.lock().unwrap_or_else(PoisonError::into_inner)
        {
            since.assert_never_blocked(what);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait_until(limit: Duration, clock: &DrivenClock, overrun: Duration) {
        let deadline = clock.now() + limit + overrun;
        while clock.now() < deadline {
            thread::yield_now();
        }
    }

    fn panic_of(check: impl FnOnce() + std::panic::UnwindSafe) -> String {
        *std::panic::catch_unwind(check)
            .expect_err("the check must fail")
            .downcast::<String>()
            .expect("a formatted message")
    }

    #[test]
    fn a_wait_that_ends_at_its_limit_passes_and_a_later_or_earlier_one_is_named() {
        let limit = Duration::from_millis(250);
        let verdict = |given: Duration, overrun: Duration| {
            let clock = DrivenClock::new(limit, "the test wait did not end", || true);
            wait_until(given, &clock, overrun);
            panic_of(std::panic::AssertUnwindSafe(|| {
                clock.assert_returned_at_the_deadline("the wait");
            }))
        };
        let kept = DrivenClock::new(limit, "the test wait did not end", || true);
        wait_until(limit, &kept, Duration::ZERO);
        kept.assert_returned_at_the_deadline("the wait");
        assert_eq!(
            verdict(limit, Duration::from_millis(1)),
            "the wait was still waiting after its 250ms deadline"
        );
        assert_eq!(
            verdict(limit - Duration::from_millis(1), Duration::ZERO),
            "the wait stopped waiting before its 250ms deadline"
        );
    }

    #[test]
    fn a_thread_that_sleeps_is_told_from_one_that_returns() {
        let quick = Heartbeat::start();
        quick.assert_never_blocked("the call");
        let slow = Heartbeat::start();
        while slow.beats.load(Ordering::Relaxed) < BLOCKED_BEATS {
            thread::sleep(BEAT);
        }
        assert!(
            panic_of(std::panic::AssertUnwindSafe(|| {
                slow.assert_never_blocked("the call");
            }))
            .starts_with("the call blocked its thread:")
        );
    }
}
