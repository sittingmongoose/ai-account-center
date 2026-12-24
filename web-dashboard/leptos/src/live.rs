use crate::api::{FetchError, StatusView, fetch_status};
use crate::owned;
use leptos::prelude::*;
use leptos::task::spawn_local;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

#[derive(Clone, Copy)]
pub struct Live {
    pub view: RwSignal<Option<StatusView>>,
    pub fetched_at_ms: RwSignal<f64>,
    pub now_ms: RwSignal<f64>,
    pub error: RwSignal<Option<FetchError>>,
    pub failed_since_ms: RwSignal<Option<f64>>,
    pub loading: RwSignal<bool>,
    refreshed: RwSignal<Vec<crate::refreshing::Done>>,
    again: RwSignal<bool>,
}

impl Live {
    pub fn elapsed_seconds(&self) -> i64 {
        ((self.now_ms.get() - self.fetched_at_ms.get()) / 1000.0).floor() as i64
    }

    pub fn server_now_ms(&self) -> f64 {
        let sent = self.view.with(|view| {
            view.as_ref()
                .map_or(f64::NAN, |view| js_sys::Date::parse(&view.generated_at))
        });
        sent + self.elapsed_seconds() as f64 * 1000.0
    }

    pub fn reload_then(&self, done: crate::refreshing::Done) {
        if self.refreshed.try_update(|all| all.push(done)).is_none() {
            done.finished();
            return;
        }
        self.reload();
    }

    pub fn reload(&self) {
        let live = *self;
        if live.loading.try_get_untracked().unwrap_or(true) {
            let _ = live.again.try_update(|again| *again = true);
            return;
        }
        live.loading.set(true);
        spawn_local(async move {
            loop {
                let result = fetch_status().await;
                if live.loading.try_get_untracked().is_none() {
                    return;
                }
                crate::ui::reconcile_overlay_focus(|| match result {
                    Ok(view) => {
                        let now = js_sys::Date::now();
                        live.view.set(Some(view));
                        live.fetched_at_ms.set(now);
                        live.now_ms.set(now);
                        live.error.set(None);
                        live.failed_since_ms.set(None);
                    }
                    Err(error) => {
                        if live.failed_since_ms.get_untracked().is_none() {
                            live.failed_since_ms.set(Some(js_sys::Date::now()));
                        }
                        live.error.set(Some(error));
                    }
                });
                if live.again.try_update(std::mem::take).unwrap_or(false) {
                    continue;
                }
                live.loading.set(false);
                for done in live
                    .refreshed
                    .try_update(std::mem::take)
                    .unwrap_or_default()
                {
                    done.finished();
                }
                return;
            }
        });
    }
}

fn visible() -> bool {
    crate::page_on_screen(crate::Page::Status)
}

pub fn refused(error: &RwSignal<Option<FetchError>>) -> bool {
    error.with_untracked(|e| matches!(e, Some(FetchError::Refused(_))))
}

pub(crate) fn automatic_reread(on_screen: bool, error: &RwSignal<Option<FetchError>>) -> bool {
    on_screen && !refused(error)
}

pub(crate) fn on_status_event(
    on_screen: impl Fn() -> bool + 'static,
    error: RwSignal<Option<FetchError>>,
    reload: impl Fn() + 'static,
) -> impl Fn() {
    move || {
        if automatic_reread(on_screen(), &error) {
            reload();
        }
    }
}

pub fn start() -> Live {
    let live = Live {
        view: RwSignal::new(None),
        fetched_at_ms: RwSignal::new(js_sys::Date::now()),
        now_ms: RwSignal::new(js_sys::Date::now()),
        error: RwSignal::new(None),
        failed_since_ms: RwSignal::new(None),
        loading: RwSignal::new(false),
        refreshed: RwSignal::new(Vec::new()),
        again: RwSignal::new(false),
    };
    live.reload();

    let _ = set_interval(
        move || live.now_ms.set(js_sys::Date::now()),
        Duration::from_secs(15),
    );

    let poll = Rc::new(Cell::new(0u32));
    let polled = poll.clone();
    let reread = on_status_event(visible, live.error, move || live.reload());
    let _ = set_interval(
        move || {
            let every = live
                .view
                .get_untracked()
                .map(|v| v.refresh.poll_seconds.max(10))
                .unwrap_or(30);
            let ticks = polled.get() + 5;
            if ticks >= every {
                polled.set(0);
                reread();
            } else {
                polled.set(ticks);
            }
        },
        Duration::from_secs(5),
    );

    owned::listen(
        &document(),
        "visibilitychange",
        on_status_event(visible, live.error, move || live.reload()),
    );

    for event in [crate::SHOWN_EVENT, "online"] {
        owned::listen(
            &window(),
            event,
            on_status_event(visible, live.error, move || live.reload()),
        );
    }

    let subscription = crate::hints::subscribe(
        crate::hints::STATUS,
        on_status_event(visible, live.error, move || live.reload()),
    );
    owned::on_owner_cleanup(move || drop(subscription));
    live
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_rereads_stay_quiet_only_while_the_server_refuses() {
        let owner = Owner::new();
        owner.set();
        let error = RwSignal::new(None::<FetchError>);
        assert!(!refused(&error));
        error.set(Some(FetchError::Offline));
        assert!(!refused(&error));
        error.set(Some(FetchError::Server(403)));
        assert!(!refused(&error));
        error.set(Some(FetchError::Refused(
            "These tabs need dashboard sign-in turned on.".into(),
        )));
        assert!(refused(&error));
        error.set(None);
        assert!(!refused(&error));
    }

    #[test]
    fn a_refused_answer_rereads_once_and_event_callbacks_stay_quiet() {
        use std::cell::Cell;
        use std::rc::Rc;
        let owner = Owner::new();
        owner.set();
        let error = RwSignal::new(None::<FetchError>);
        let screen = Rc::new(Cell::new(true));
        let reads = Rc::new(Cell::new(1u32));
        let read = {
            let reads = reads.clone();
            move || reads.set(reads.get() + 1)
        };
        let events: Vec<_> = (0..5)
            .map(|_| {
                let screen = screen.clone();
                on_status_event(move || screen.get(), error, read.clone())
            })
            .collect();
        error.set(Some(FetchError::Refused(
            "These tabs need dashboard sign-in turned on.".into(),
        )));
        for event in &events {
            event();
        }
        assert_eq!(
            reads.get(),
            1,
            "a refused answer must re-read once, not twice"
        );
        error.set(None);
        for event in &events {
            event();
        }
        assert_eq!(reads.get(), 6);
        screen.set(false);
        for _ in 0..2 {
            events[0]();
            events[4]();
        }
        assert_eq!(reads.get(), 6);
        screen.set(true);
        events[1]();
        events[4]();
        assert_eq!(reads.get(), 8);
    }
}
