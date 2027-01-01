use std::sync::atomic::{AtomicU8, Ordering};

const IDLE: u8 = 0;
const RUNNING: u8 = 1;
const RUNNING_AND_ASKED: u8 = 2;

#[derive(Default)]
pub(super) struct PublishTurns(AtomicU8);

impl PublishTurns {
    pub(super) fn ask(&self) -> bool {
        self.step(|held| {
            if held == IDLE {
                RUNNING
            } else {
                RUNNING_AND_ASKED
            }
        }) == IDLE
    }

    pub(super) fn pass(&self, publish: impl FnOnce()) -> bool {
        let pass = Pass(self);
        publish();
        drop(pass);
        self.step(|held| {
            if held == RUNNING_AND_ASKED {
                RUNNING
            } else {
                IDLE
            }
        }) == RUNNING_AND_ASKED
    }

    fn step(&self, next: impl Fn(u8) -> u8) -> u8 {
        let (Ok(held) | Err(held)) =
            self.0
                .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |held| Some(next(held)));
        held
    }

    #[cfg(test)]
    pub(super) fn idle(&self) -> bool {
        self.0.load(Ordering::SeqCst) == IDLE
    }
}

struct Pass<'a>(&'a PublishTurns);

impl Drop for Pass<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.0.store(IDLE, Ordering::SeqCst);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;
    use std::sync::atomic::AtomicU64;

    #[test]
    fn a_publish_asked_for_during_a_pass_gets_one_more_pass() {
        let turns = PublishTurns::default();
        assert!(turns.ask());
        assert!(turns.pass(|| {
            assert!(!turns.ask());
            assert!(!turns.ask());
        }));
        assert!(!turns.idle());
        assert!(!turns.pass(|| ()));
        assert!(turns.idle());
        assert!(turns.ask());
    }

    #[test]
    fn a_pass_that_panics_leaves_the_turn_free() {
        let turns = PublishTurns::default();
        assert!(turns.ask());
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            turns.pass(|| std::panic::resume_unwind(Box::new("the pass ended early")))
        }));
        assert!(ended.is_err());
        assert!(turns.ask());
    }

    #[test]
    fn no_publish_asked_for_as_a_pass_ends_is_lost() {
        const ROUNDS: u64 = 20_000;
        let turns = PublishTurns::default();
        let asked = AtomicU64::new(0);
        let published = AtomicU64::new(0);
        let round = Barrier::new(2);
        let lost = AtomicU64::new(0);
        std::thread::scope(|threads| {
            for _ in 0..2 {
                threads.spawn(|| {
                    for _ in 0..ROUNDS {
                        round.wait();
                        asked.fetch_add(1, Ordering::SeqCst);
                        if turns.ask() {
                            while turns.pass(|| {
                                published.store(asked.load(Ordering::SeqCst), Ordering::SeqCst);
                            }) {}
                        }
                        if round.wait().is_leader()
                            && (!turns.idle()
                                || published.load(Ordering::SeqCst) != asked.load(Ordering::SeqCst))
                        {
                            lost.fetch_add(1, Ordering::SeqCst);
                        }
                    }
                });
            }
        });
        assert_eq!(lost.load(Ordering::SeqCst), 0);
    }
}
