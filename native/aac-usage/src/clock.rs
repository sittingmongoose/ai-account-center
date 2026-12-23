#[cfg(not(any(test, feature = "fixture-clock")))]
#[inline]
pub(crate) fn now() -> std::time::Instant {
    std::time::Instant::now()
}

#[inline]
fn real_unix_ns() -> Option<i128> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_nanos() as i128)
}

#[cfg(not(any(test, feature = "fixture-clock")))]
#[inline]
pub(crate) fn now_unix_ns() -> Option<i128> {
    real_unix_ns()
}

#[cfg(any(test, feature = "fixture-clock"))]
pub(crate) use virtual_clock::{VirtualClock, advance, now, now_unix_ns, set_unix_ns};

#[cfg(any(test, feature = "fixture-clock"))]
mod virtual_clock {
    use std::cell::Cell;
    use std::time::{Duration, Instant};

    const READ_TICK: Duration = Duration::from_micros(1);

    thread_local! {
        static VIRTUAL_NOW: Cell<Option<Instant>> = const { Cell::new(None) };
        static VIRTUAL_UNIX_NS: Cell<Option<i128>> = const { Cell::new(None) };
    }

    pub(crate) fn now() -> Instant {
        VIRTUAL_NOW.with(|virtual_now| match virtual_now.get() {
            Some(at) => {
                let read = at + READ_TICK;
                virtual_now.set(Some(read));
                read
            }
            None => Instant::now(),
        })
    }

    pub(crate) fn now_unix_ns() -> Option<i128> {
        VIRTUAL_UNIX_NS.with(|virtual_unix_ns| match virtual_unix_ns.get() {
            Some(ns) => Some(ns),
            None => super::real_unix_ns(),
        })
    }
    pub(crate) fn advance(by: Duration) {
        VIRTUAL_NOW.with(|virtual_now| {
            let at = virtual_now
                .get()
                .expect("a test advances time only under an installed virtual clock");
            virtual_now.set(Some(at + by));
        });
        let delta = i128::try_from(by.as_nanos()).unwrap_or(i128::MAX);
        VIRTUAL_UNIX_NS.with(|virtual_unix_ns| {
            if let Some(ns) = virtual_unix_ns.get() {
                virtual_unix_ns.set(Some(ns.saturating_add(delta)));
            }
        });
    }

    pub(crate) fn set_unix_ns(ns: i128) {
        VIRTUAL_NOW.with(|virtual_now| {
            assert!(
                virtual_now.get().is_some(),
                "a test sets unix time only under an installed virtual clock"
            );
        });
        VIRTUAL_UNIX_NS.with(|virtual_unix_ns| virtual_unix_ns.set(Some(ns)));
    }

    pub(crate) struct VirtualClock {
        installed_here: bool,
    }

    impl VirtualClock {
        pub(crate) fn install() -> Self {
            VIRTUAL_NOW.with(|virtual_now| {
                let installed_here = virtual_now.get().is_none();
                if installed_here {
                    virtual_now.set(Some(Instant::now()));
                    VIRTUAL_UNIX_NS.with(|virtual_unix_ns| virtual_unix_ns.set(super::real_unix_ns()));
                }
                Self { installed_here }
            })
        }
    }

    impl Drop for VirtualClock {
        fn drop(&mut self) {
            if self.installed_here {
                VIRTUAL_NOW.with(|virtual_now| virtual_now.set(None));
                VIRTUAL_UNIX_NS.with(|virtual_unix_ns| virtual_unix_ns.set(None));
            }
        }
    }

    #[test]
    fn time_under_a_virtual_clock_moves_only_by_reads_and_advances() {
        let real_before = Instant::now();
        let real_unix_before = now_unix_ns().expect("real unix time");
        let clock = VirtualClock::install();
        let start = now();
        let unix_start = now_unix_ns().expect("virtual unix time");
        std::thread::sleep(Duration::from_millis(30));
        let after_real_sleep = now();
        assert_eq!(after_real_sleep - start, READ_TICK);
        assert_eq!(now_unix_ns(), Some(unix_start));
        advance(Duration::from_secs(3600));
        let nested = VirtualClock::install();
        drop(nested);
        assert_eq!(now() - after_real_sleep, Duration::from_secs(3600) + READ_TICK);
        assert_eq!(now_unix_ns(), Some(unix_start + 3_600_000_000_000));
        set_unix_ns(123_456_789);
        assert_eq!(now_unix_ns(), Some(123_456_789));
        advance(Duration::from_millis(75));
        assert_eq!(now_unix_ns(), Some(198_456_789));
        drop(clock);
        assert!(now() - real_before < Duration::from_secs(3600));
        let real_unix_after = now_unix_ns().expect("real unix time after drop");
        assert!(real_unix_after >= real_unix_before);
        assert!(real_unix_after - real_unix_before < 3_600_000_000_000);
    }
}
