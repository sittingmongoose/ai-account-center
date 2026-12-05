#[cfg(not(any(test, feature = "fixture-clock")))]
#[inline]
pub(crate) fn now() -> std::time::Instant {
    std::time::Instant::now()
}

#[cfg(test)]
pub(crate) use virtual_clock::advance;

#[cfg(any(test, feature = "fixture-clock"))]
pub(crate) use virtual_clock::{VirtualClock, now};

#[cfg(any(test, feature = "fixture-clock"))]
mod virtual_clock {
    use std::cell::Cell;
    use std::time::{Duration, Instant};

    const READ_TICK: Duration = Duration::from_micros(1);

    thread_local! {
        static VIRTUAL_NOW: Cell<Option<Instant>> = const { Cell::new(None) };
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

    #[cfg(test)]
    pub(crate) fn advance(by: Duration) {
        VIRTUAL_NOW.with(|virtual_now| {
            let at = virtual_now
                .get()
                .expect("a test advances time only under an installed virtual clock");
            virtual_now.set(Some(at + by));
        });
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
                }
                Self { installed_here }
            })
        }
    }

    impl Drop for VirtualClock {
        fn drop(&mut self) {
            if self.installed_here {
                VIRTUAL_NOW.with(|virtual_now| virtual_now.set(None));
            }
        }
    }

    #[test]
    fn time_under_a_virtual_clock_moves_only_by_reads_and_advances() {
        let real_before = Instant::now();
        let clock = VirtualClock::install();
        let start = now();
        std::thread::sleep(Duration::from_millis(30));
        let after_real_sleep = now();
        assert_eq!(after_real_sleep - start, READ_TICK);
        advance(Duration::from_secs(3600));
        let nested = VirtualClock::install();
        drop(nested);
        assert_eq!(now() - after_real_sleep, Duration::from_secs(3600) + READ_TICK);
        drop(clock);
        assert!(now() - real_before < Duration::from_secs(3600));
    }
}
