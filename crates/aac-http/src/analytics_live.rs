use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

#[derive(Default)]
pub(crate) struct Live {
    scanning: AtomicBool,
    refresh_gen: AtomicU64,
    answered_gen: AtomicU64,
    collection_stopped: AtomicBool,
    findings: crate::usage_findings::UsageFindings,
}

impl Live {
    pub(crate) fn findings(&self) -> &crate::usage_findings::UsageFindings {
        &self.findings
    }

    pub(crate) fn scanning(&self) -> bool {
        self.scanning.load(Ordering::Acquire)
    }

    pub(crate) fn refreshing(&self) -> bool {
        self.scanning() || self.pending_refresh()
    }

    fn pending_refresh(&self) -> bool {
        self.refresh_gen.load(Ordering::Acquire) > self.answered_gen.load(Ordering::Acquire)
    }

    pub(crate) fn request_refresh(&self) {
        self.refresh_gen.fetch_add(1, Ordering::AcqRel);
    }

    pub(crate) fn take_refresh(&self) -> bool {
        self.pending_refresh()
    }

    pub(crate) fn collection_stopped(&self) -> bool {
        self.collection_stopped.load(Ordering::Acquire)
    }

    pub(crate) fn set_collection_stopped(&self, stopped: bool) {
        self.collection_stopped.store(stopped, Ordering::Release);
    }

    pub(crate) fn pass(self: &Arc<Self>) -> Pass {
        self.scanning.store(true, Ordering::Release);
        Pass {
            live: Arc::clone(self),
            answered: self.refresh_gen.load(Ordering::Acquire),
        }
    }
}

pub(crate) struct Pass {
    live: Arc<Live>,
    answered: u64,
}

impl Drop for Pass {
    fn drop(&mut self) {
        self.live
            .answered_gen
            .store(self.answered, Ordering::Release);
        self.live.scanning.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pending_refresh_stays_queued_until_the_pass_completes() {
        let live = Arc::new(Live::default());
        assert!(!live.refreshing());
        live.request_refresh();
        assert!(live.refreshing());
        assert!(live.take_refresh());
        assert!(
            live.refreshing(),
            "queued work stays visible after the writer takes it"
        );
        let pass = live.pass();
        assert!(live.refreshing());
        drop(pass);
        assert!(!live.refreshing());
        assert!(!live.take_refresh());
    }

    #[test]
    fn a_refresh_requested_during_a_pass_stays_queued() {
        let live = Arc::new(Live::default());
        live.request_refresh();
        let pass = live.pass();
        live.request_refresh();
        drop(pass);
        assert!(live.refreshing());
        drop(live.pass());
        assert!(!live.refreshing());
    }
}
