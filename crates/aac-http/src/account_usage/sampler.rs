//! Native sampling loop for the shared dashboard cache.
use super::{AccountUsageCache, Desktop, Showing};
use aac_core::UtcMs;
use aac_transport::CancellationToken;
use serde_json::Value;
use std::{future::Future, pin::Pin, time::Duration};
use tokio::sync::watch;

/// One completed selector's normalized public dashboard and the Home presentation facts.
pub struct DashboardSample {
    /// Desktop whose quotas and launchers this answer represents.
    pub desktop: Desktop,
    /// Whether the dashboard may advertise secure sign-in actions.
    pub secure: bool,
    /// The dashboard before its request-time reset pass.
    pub dashboard: Value,
    /// The shared `order` and `epochs` data Home uses with it.
    pub facts: Value,
}

/// Show `saved` at once, then start the first collection. Until one has ended with a dashboard,
/// show `saved` again beside it when `late` ends, which tells that a reading it left out is
/// known, and say on the saved rows that the read failed once a collection has ended without a
/// dashboard. After every pass and its downstream publication, wait the configured refresh
/// interval. A setting change replaces the pending wait.
/// The source closure owns the providers' per-account holds and can omit a selector it cannot
/// prove. Omitted or declined selectors keep their preceding generation.
/// A collection that ends drops the saved view beside it, so `saved` may only read.
pub async fn run<C, Collect, S, Saved, L, Late, P, Publish>(
    cache: AccountUsageCache,
    mut interval_ms: watch::Receiver<u64>,
    cancel: CancellationToken,
    mut collect: C,
    mut saved: S,
    late: L,
    mut publish: P,
) where
    C: FnMut(bool) -> Collect,
    Collect: Future<Output = Vec<DashboardSample>>,
    S: FnMut() -> Saved,
    Saved: Future<Output = Vec<DashboardSample>>,
    L: Fn() -> Late,
    Late: Future<Output = ()>,
    P: FnMut(AccountUsageCache) -> Publish,
    Publish: Future<Output = ()>,
{
    let mut shown = Shown {
        cache: &cache,
        generation: 0,
        failed: false,
        publish: &mut publish,
    };
    let mut forced = false;
    let first = shown.saved(Box::pin(saved()));
    if unless_cancelled(&cancel, first).await.is_none() {
        return;
    }
    loop {
        if let Ok(now) = UtcMs::now() {
            cache
                .last_refresh
                .fetch_max(now.get(), std::sync::atomic::Ordering::AcqRel);
        }
        let catching_up = async {
            late().await;
            if cache.live().is_none() {
                shown.saved(Box::pin(saved())).await;
            }
        };
        let collecting = with_beside(Box::pin(collect(forced)), catching_up);
        let Some(samples) = unless_cancelled(&cancel, collecting).await else {
            return;
        };
        let publishing = shown.samples(samples, Showing::Live);
        if unless_cancelled(&cancel, publishing).await.is_none() {
            return;
        }
        let Some(next) = wait(&mut interval_ms, &cancel, &cache.refresh).await else {
            return;
        };
        forced = next;
    }
}

async fn unless_cancelled<T>(
    cancel: &CancellationToken,
    work: impl Future<Output = T>,
) -> Option<T> {
    tokio::select! {
        biased;
        () = cancel.cancelled() => None,
        done = work => Some(done),
    }
}

async fn with_beside<T>(
    mut main: Pin<Box<impl Future<Output = T>>>,
    beside: impl Future<Output = ()>,
) -> T {
    tokio::select! {
        biased;
        done = &mut main => return done,
        () = beside => {}
    }
    main.await
}

struct Shown<'a, P> {
    cache: &'a AccountUsageCache,
    generation: u64,
    failed: bool,
    publish: &'a mut P,
}

impl<P, Publish> Shown<'_, P>
where
    P: FnMut(AccountUsageCache) -> Publish,
    Publish: Future<Output = ()>,
{
    async fn saved(&mut self, saved: Pin<Box<impl Future<Output = Vec<DashboardSample>>>>) {
        let samples = saved.await;
        self.samples(samples, Showing::Saved).await;
    }

    async fn samples(&mut self, samples: Vec<DashboardSample>, showing: Showing) {
        let stored = store(self.cache, &mut self.generation, samples, showing);
        self.failed |= showing == Showing::Live;
        let failed = self.failed && self.cache.live().is_none() && self.cache.first_read_failed();
        if stored || failed {
            (self.publish)(self.cache.clone()).await;
        }
    }
}

fn store(
    cache: &AccountUsageCache,
    generation: &mut u64,
    samples: Vec<DashboardSample>,
    showing: Showing,
) -> bool {
    let Some(now) = UtcMs::now().ok().map(UtcMs::get) else {
        return false;
    };
    *generation = generation.saturating_add(1).max(now.saturating_mul(1000));
    let mut changed = false;
    for sample in samples.into_iter().take(4) {
        changed |= cache
            .publish(
                sample.desktop,
                sample.secure,
                *generation,
                sample.dashboard,
                sample.facts,
                showing,
            )
            .unwrap_or(false);
    }
    changed
}

async fn wait(
    interval_ms: &mut watch::Receiver<u64>,
    cancel: &CancellationToken,
    refresh: &tokio::sync::Notify,
) -> Option<bool> {
    loop {
        let duration =
            Duration::from_millis((*interval_ms.borrow_and_update()).clamp(30_000, 3_600_000));
        tokio::select! {
            biased;
            () = cancel.cancelled() => return None,
            () = refresh.notified() => return Some(true),
            changed = interval_ms.changed() => {
                if changed.is_err() { return None }
            }
            () = tokio::time::sleep(duration) => return Some(false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account_usage::dashboard;
    use serde_json::json;
    use tokio::sync::mpsc;

    #[tokio::test(start_paused = true)]
    async fn starts_immediately_reschedules_and_publishes_a_complete_cache() {
        let (settings, interval) = watch::channel(60_000);
        let cancel = CancellationToken::new();
        let cache = AccountUsageCache::default();
        let (sent, mut reports) = mpsc::unbounded_channel();
        let worker = tokio::spawn(run(
            cache.clone(),
            interval,
            cancel.clone(),
            |_| async {
                vec![DashboardSample {
                    desktop: Desktop::Mac,
                    secure: false,
                    dashboard: json!({"schemaVersion":1, "updatedAt":"", "accounts":[]}),
                    facts: json!({"order":{}, "epochs":{}}),
                }]
            },
            || async { Vec::new() },
            std::future::pending,
            move |cache| {
                let sent = sent.clone();
                async move {
                    sent.send(cache.hub_dashboards("fixture", 0))
                        .expect("report");
                }
            },
        ));
        assert_eq!(reports.recv().await.expect("first sample").len(), 1);
        tokio::time::advance(Duration::from_millis(40_000)).await;
        assert!(reports.try_recv().is_err());
        settings.send(30_000).expect("settings");
        tokio::task::yield_now().await;
        tokio::time::advance(Duration::from_millis(29_999)).await;
        assert!(reports.try_recv().is_err());
        tokio::time::advance(Duration::from_millis(1)).await;
        assert_eq!(reports.recv().await.expect("second sample").len(), 1);
        cancel.cancel();
        worker.await.expect("worker stopped");
    }

    fn named(status: &str) -> Vec<DashboardSample> {
        let row = json!({
            "id":"zai:usage","provider":"zai","providerLabel":"Z.ai","label":"Z.ai",
            "email":null,"plan":null,"platform":"ubuntu","source":"fixture",
            "status":status,"message":null,"fetchedAt":null,"sampledAt":null,
            "isActive":false,"windows":[],
            "capabilities":{"codexProfile":null,"claudeProfileId":null,"claudePlatforms":[]}
        });
        let sample = dashboard::build(
            Desktop::Mac,
            false,
            dashboard::Input {
                rows: vec![row],
                visibility: &dashboard::empty_visibility(),
                visibility_available: true,
                refresh_seconds: 60,
                lifecycle: &dashboard::Lifecycle::default(),
                signins: None,
                server: None,
                logins_step3: false,
            },
        )
        .expect("fixture dashboard");
        vec![DashboardSample {
            desktop: Desktop::Mac,
            secure: false,
            dashboard: sample.dashboard,
            facts: sample.facts,
        }]
    }

    #[tokio::test(start_paused = true)]
    async fn a_start_shows_the_saved_readings_at_once_and_then_the_live_ones() {
        let (_settings, interval) = watch::channel(600_000);
        let cancel = CancellationToken::new();
        let (sent, mut reports) = mpsc::unbounded_channel();
        let started = tokio::time::Instant::now();
        let worker = tokio::spawn(run(
            AccountUsageCache::default(),
            interval,
            cancel.clone(),
            |_| async {
                tokio::time::sleep(Duration::from_secs(40)).await;
                named("ok")
            },
            || async { named("cached") },
            std::future::pending,
            move |cache| {
                let showing = match cache.live() {
                    Some(_) => Showing::Live,
                    None => Showing::Saved,
                };
                let dashboards = json!(cache.hub_dashboards("fixture", 0)).to_string();
                let status = ["ok", "cached"]
                    .into_iter()
                    .find(|status| dashboards.contains(&format!("\"status\":\"{status}\"")))
                    .expect("one published status");
                sent.send((showing, status, started.elapsed().as_secs()))
                    .expect("report");
                async {}
            },
        ));
        assert_eq!(
            reports.recv().await,
            Some((Showing::Saved, "cached", 0)),
            "nobody waits for the first collection"
        );
        assert_eq!(reports.recv().await, Some((Showing::Live, "ok", 40)));
        cancel.cancel();
        worker.await.expect("worker stopped");
    }

    async fn shown(late_after: u64) -> Vec<(u64, String)> {
        let (_settings, interval) = watch::channel(600_000);
        let cancel = CancellationToken::new();
        let (sent, mut reports) = mpsc::unbounded_channel();
        let started = tokio::time::Instant::now();
        let mut views = 0;
        let stop = cancel.clone();
        run(
            AccountUsageCache::default(),
            interval,
            cancel,
            |_| async {
                tokio::time::sleep(Duration::from_secs(40)).await;
                named("ok")
            },
            || {
                views += 1;
                let mut samples = named("cached");
                samples[0].dashboard["accounts"][0]["label"] = json!(format!("saved {views}"));
                async move { samples }
            },
            || tokio::time::sleep(Duration::from_secs(late_after)),
            |cache| {
                if cache.live().is_some() {
                    stop.cancel();
                }
                let dashboards = cache.hub_dashboards("fixture", 0);
                let row = &dashboards[0]["accounts"][0];
                let label = row["label"].as_str().expect("label").to_owned();
                sent.send((started.elapsed().as_secs(), label))
                    .expect("report");
                async {}
            },
        )
        .await;
        std::iter::from_fn(|| reports.try_recv().ok()).collect()
    }

    #[tokio::test(start_paused = true)]
    async fn a_late_saved_reading_is_shown_until_the_first_live_one() {
        let at = |seconds: u64, label: &str| (seconds, label.to_owned());
        assert_eq!(
            shown(10).await,
            [at(0, "saved 1"), at(10, "saved 2"), at(40, "Z.ai")]
        );
        assert_eq!(shown(50).await, [at(0, "saved 1"), at(40, "Z.ai")]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_live_pass_goes_on_beside_a_saved_view_that_waits_for_what_it_holds() {
        for (saved_waits, why) in [(true, "the saved view"), (false, "its publication")] {
            let (_settings, interval) = watch::channel(600_000);
            let cancel = CancellationToken::new();
            let held = tokio::sync::Mutex::new(());
            let views = std::cell::Cell::new(0);
            let shown = std::cell::Cell::new(0);
            let sampling = run(
                AccountUsageCache::default(),
                interval,
                cancel.clone(),
                |_| async {
                    let _held = held.lock().await;
                    tokio::time::sleep(Duration::from_secs(20)).await;
                    named("ok")
                },
                || {
                    views.set(views.get() + 1);
                    let waits = saved_waits && views.get() == 2;
                    let held = &held;
                    async move {
                        if waits {
                            drop(held.lock().await);
                        }
                        named("cached")
                    }
                },
                || tokio::time::sleep(Duration::from_secs(10)),
                |cache| {
                    shown.set(shown.get() + 1);
                    let waits = !saved_waits && shown.get() == 2;
                    if cache.live().is_some() {
                        cancel.cancel();
                    }
                    let held = &held;
                    async move {
                        if waits {
                            drop(held.lock().await);
                        }
                    }
                },
            );
            let ended = tokio::time::timeout(Duration::from_secs(300), sampling).await;
            assert!(ended.is_ok(), "{why} stopped the live pass");
            assert_eq!(views.get(), 2, "{why}");
        }
    }

    #[test]
    fn a_large_pass_does_not_make_the_sampler_large() {
        const LARGE: usize = 100_000;
        async fn large() -> Vec<DashboardSample> {
            let carried = std::hint::black_box([1_u8; LARGE]);
            tokio::task::yield_now().await;
            named(if carried[LARGE - 1] == 1 {
                "ok"
            } else {
                "error"
            })
        }
        assert!(size_of_val(&large()) >= LARGE);
        let (_settings, interval) = watch::channel(600_000);
        let sampling = run(
            AccountUsageCache::default(),
            interval,
            CancellationToken::new(),
            |_| large(),
            large,
            std::future::pending,
            |_| async {},
        );
        let size = size_of_val(&sampling);
        assert!(size < LARGE / 10, "{size} bytes");
    }
}
