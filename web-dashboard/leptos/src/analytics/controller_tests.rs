//! The Analytics controller against a fake server, a manual clock and a small executor (the host tests that replaced
//! `web-dashboard/tests/frame-analytics.test.mjs`).

use super::*;
use crate::intl::tests::NewYork;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::task::{Context, Waker};

const T0: f64 = 1_780_000_000_000.0;

type Slot = Rc<RefCell<Option<Option<Reply>>>>;

/// One request the controller sent: its path, its context and the slot its answer goes in.
struct Sent {
    path: String,
    context: Option<String>,
    slot: Slot,
}

/// A timer: its id, when it is due and its callback (taken when it fires or is cancelled).
type Timer = (u64, f64, Option<Box<dyn FnOnce()>>);

#[derive(Default)]
struct World {
    now: Cell<f64>,
    timers: RefCell<Vec<Timer>>,
    next_timer: Cell<u64>,
    tasks: RefCell<VecDeque<LocalFuture<()>>>,
    requests: RefCell<Vec<Sent>>,
    emitted: RefCell<Vec<(String, String)>>,
    signed_out: RefCell<Vec<String>>,
    storage: RefCell<HashMap<String, String>>,
    aborted: Cell<u32>,
    /// The browser's prefers-reduced-motion.
    reduced: Cell<bool>,
    /// Answers given at once by path prefix; a path without one waits until `answer`.
    routes: RefCell<Vec<(String, Reply)>>,
    applied_zone: RefCell<Option<String>>,
}

struct TestHost(Rc<World>);

impl Host for TestHost {
    fn now(&self) -> f64 {
        self.0.now.get()
    }
    fn get(&self, path: &str, context: Option<String>) -> LocalFuture<Option<Reply>> {
        let slot: Slot = Rc::new(RefCell::new(None));
        let route = self
            .0
            .routes
            .borrow()
            .iter()
            .rev()
            .find(|(p, _)| path.starts_with(p.as_str()))
            .map(|(_, r)| r.clone());
        if let Some(reply) = route {
            *slot.borrow_mut() = Some(Some(reply));
        }
        self.0.requests.borrow_mut().push(Sent {
            path: path.into(),
            context,
            slot: slot.clone(),
        });
        Box::pin(std::future::poll_fn(move |_| {
            match slot.borrow_mut().take() {
                Some(reply) => Poll::Ready(reply),
                None => Poll::Pending,
            }
        }))
    }
    fn later(&self, ms: f64, run: Box<dyn FnOnce()>) -> u64 {
        let id = self.0.next_timer.get() + 1;
        self.0.next_timer.set(id);
        self.0
            .timers
            .borrow_mut()
            .push((id, self.0.now.get() + ms, Some(run)));
        id
    }
    fn cancel(&self, id: u64) {
        self.0.timers.borrow_mut().retain(|(t, _, _)| *t != id);
    }
    fn spawn(&self, task: LocalFuture<()>) {
        self.0.tasks.borrow_mut().push_back(task);
    }
    fn visible(&self) -> bool {
        true
    }
    fn reduced_motion(&self) -> bool {
        self.0.reduced.get()
    }
    fn emit(&self, key: &str, json: &str) {
        self.0.emitted.borrow_mut().push((key.into(), json.into()));
    }
    fn signed_out(&self, reason: &str) {
        self.0.signed_out.borrow_mut().push(reason.into());
    }
    fn load(&self, key: &str) -> Option<String> {
        self.0.storage.borrow().get(key).cloned()
    }
    fn keep(&self, key: &str, value: &str) -> bool {
        self.0.storage.borrow_mut().insert(key.into(), value.into());
        true
    }
    fn has_storage(&self) -> bool {
        true
    }
    fn abort(&self) {
        self.0.aborted.set(self.0.aborted.get() + 1);
    }
    fn wall(&self) -> &dyn Wall {
        &NewYork
    }
    fn display_zone(&self) -> String {
        self.0
            .applied_zone
            .borrow()
            .clone()
            .unwrap_or_else(|| "America/New_York".into())
    }
    fn set_display_zone(&self, zone: &str) {
        *self.0.applied_zone.borrow_mut() = Some(zone.into());
    }
    fn zone_name(&self, _now: f64) -> String {
        "EDT".into()
    }
    fn zone_facts(&self, zone: &str, _now: f64) -> Value {
        json!({"zone": zone, "from": 0, "to": 1, "offsets": [[0, -240]]})
    }
    fn probe(&self) -> Value {
        json!(["-1,234.57"])
    }
    fn chrome(&self, dashboard: &Value, _now: f64, reading: bool) -> Option<Value> {
        Some(json!({
            "statusLead": if reading { "Refreshing" } else { "Updated" },
            "statusStrong": format!("{} accounts", dashboard["accounts"].as_array().map_or(0, Vec::len)),
            "statusMore": "",
        }))
    }
}

impl World {
    /// Polls every task until none moves (a fake fetch answers by polling).
    fn settle(&self) {
        let mut cx = Context::from_waker(Waker::noop());
        for _ in 0..50 {
            let batch: Vec<_> = self.tasks.borrow_mut().drain(..).collect();
            if batch.is_empty() {
                return;
            }
            let mut pending = Vec::new();
            for mut task in batch {
                if task.as_mut().poll(&mut cx).is_pending() {
                    pending.push(task);
                }
            }
            let mut tasks = self.tasks.borrow_mut();
            for task in pending.into_iter().rev() {
                tasks.push_front(task);
            }
        }
    }
    /// Moves the clock by `ms`, firing each timer due on the way, in order.
    fn run(&self, ms: f64) {
        let end = self.now.get() + ms;
        loop {
            self.settle();
            let next = {
                let timers = self.timers.borrow();
                timers
                    .iter()
                    .filter(|(_, at, _)| *at <= end)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(id, at, _)| (*id, *at))
            };
            let Some((id, at)) = next else {
                break;
            };
            self.now.set(at.max(self.now.get()));
            let run = {
                let mut timers = self.timers.borrow_mut();
                let i = timers.iter().position(|(t, _, _)| *t == id).expect("timer");
                timers.remove(i).2
            };
            if let Some(run) = run {
                run();
            }
        }
        self.now.set(end);
        self.settle();
    }
    fn last(&self, key: &str) -> Option<Value> {
        self.emitted
            .borrow()
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, j)| serde_json::from_str(j).unwrap_or(Value::String(j.clone())))
    }
    fn count(&self, prefix: &str) -> usize {
        self.requests
            .borrow()
            .iter()
            .filter(|r| r.path.starts_with(prefix))
            .count()
    }
    /// Answers the oldest unanswered request to `prefix`.
    fn answer(&self, prefix: &str, reply: Reply) {
        let requests = self.requests.borrow();
        let sent = requests
            .iter()
            .find(|r| r.path.starts_with(prefix) && r.slot.borrow().is_none())
            .expect("a waiting request");
        *sent.slot.borrow_mut() = Some(Some(reply));
        drop(requests);
        // a slot answered once is taken by its future; mark it so `answer` does not pick it again
        self.settle();
    }
    fn route(&self, prefix: &str, reply: Reply) {
        self.routes.borrow_mut().push((prefix.into(), reply));
    }
}

fn ok(body: Value) -> Reply {
    Reply {
        status: 200,
        text: body.to_string(),
        retry_after: None,
    }
}

fn dashboard(ids: &[&str]) -> Value {
    json!({
        "schemaVersion": 1,
        "accounts": ids.iter().map(|id| json!({"id": id, "provider": "codex"})).collect::<Vec<_>>(),
        "settings": {"refreshIntervalSeconds": 60},
    })
}

fn answer(key: &str, as_of: f64, rows: &[&str]) -> Value {
    json!({
        "view": {"version": 7, "usage": {"trend": {"paths": {"totalLine": "M0 0L1 1"}}}, "rows": rows},
        "head": {"title": "Usage"},
        "facts": {"key": key, "updatedAt": "2026-05-28T20:00:00Z", "asOf": as_of, "readAt": as_of, "rangeFrom": as_of - 7.0 * 86_400_000.0, "activity": {"totals": {}}},
    })
}

fn make() -> (Rc<World>, Analytics) {
    let world = Rc::new(World::default());
    world.now.set(T0);
    world.route("/api/accounts/dashboard", ok(dashboard(&["codex:a"])));
    world.route(
        "/api/accounts/preferences",
        ok(json!({"timeZone": "America/New_York"})),
    );
    world.route("/api/views/analytics", ok(answer("7d", T0, &["codex:a"])));
    let controller = Analytics::new(Box::new(TestHost(world.clone())), "mac");
    (world, controller)
}

#[test]
fn the_first_visit_reads_the_dashboard_then_the_view_and_draws_it() {
    let (w, c) = make();
    c.show();
    w.settle();
    assert_eq!(
        w.last("analytics-loading"),
        Some(json!({"loading": false, "error": ""}))
    );
    let order: Vec<String> = w
        .requests
        .borrow()
        .iter()
        .map(|r| r.path.split('?').next().unwrap_or("").to_string())
        .collect();
    assert_eq!(
        order,
        [
            "/api/accounts/dashboard",
            "/api/accounts/preferences",
            "/api/views/analytics"
        ]
    );
    let view = w.requests.borrow()[2].path.clone();
    assert_eq!(
        view,
        "/api/views/analytics?platform=mac&range=7d&provider=all&account=all"
    );
    let context: Value =
        serde_json::from_str(w.requests.borrow()[2].context.as_deref().unwrap()).unwrap();
    // composed with the dashboard just read, the page state and the page's own facts
    assert_eq!(context["dashboard"]["accounts"][0]["id"], "codex:a");
    assert_eq!(context["page"]["range"], "7d");
    assert_eq!(context["now"], json!(T0 as i64));
    assert_eq!(context["zoneName"], "EDT");
    assert_eq!(w.last("analytics").unwrap()["version"], 7);
    assert_eq!(w.last("analytics-head").unwrap()["read"], "just now");
    assert_eq!(w.last("chrome").unwrap()["statusStrong"], "1 accounts");
    assert_eq!(c.state()["hasPayload"], true);
    // the answer is kept in this browser for the next visit
    w.run(SAVE_EVERY_MS);
    let kept: Value = serde_json::from_str(&w.load_kept()).unwrap();
    assert_eq!(kept["v"], 2);
    assert_eq!(kept["views"]["7d"]["facts"]["key"], "7d");
    // the session was seen just now
    assert!(w.storage.borrow().contains_key(SEEN_KEY));
    c.stop();
}

impl World {
    fn load_kept(&self) -> String {
        self.storage
            .borrow()
            .get(ANALYTICS_SAVED_KEY)
            .cloned()
            .unwrap_or_default()
    }
}

/// Seeds the browser's kept answers with one finished visit.
fn seeded() -> (Rc<World>, Analytics) {
    let (w, c) = make();
    c.show();
    w.settle();
    c.hide(); // the answer is kept for the next visit
    c.stop();
    assert!(!w.load_kept().is_empty());
    let world = Rc::new(World::default());
    world.now.set(T0 + 60_000.0);
    *world.storage.borrow_mut() = w.storage.borrow().clone();
    let controller = Analytics::new(Box::new(TestHost(world.clone())), "mac");
    (world, controller)
}

#[test]
fn a_kept_answer_is_drawn_at_once_and_said_to_be_older() {
    let (w, c) = seeded();
    c.show();
    w.settle();
    assert_eq!(w.last("analytics").unwrap()["version"], 7);
    let fresh = w.last("analytics-fresh").unwrap();
    assert_eq!(fresh["updating"], true);
    assert_eq!(fresh["stale"], true);
    assert_eq!(fresh["note"], "Updating · data from 1m ago");
    // a kept answer for another platform is not drawn
    let other = Analytics::new(Box::new(TestHost(w.clone())), "windows");
    let before = w.emitted.borrow().len();
    other.show();
    w.settle();
    assert!(
        w.emitted.borrow()[before..]
            .iter()
            .all(|(k, _)| k != "analytics")
    );
    c.stop();
    other.stop();
}

// R25 L2: the superseded refresh's early return cleared `fetching` even though the newer refresh owns it. With a
// kept (restored) answer on screen, the strip's Updating comes from `restored && fetching`, so a tick in that window
// dropped Updating while the newer read was still out.
#[test]
fn a_superseded_refresh_leaves_the_newer_refreshs_fetching_alone() {
    let (w, c) = seeded();
    // nothing answers on its own: each read waits for the test
    c.show(); // draws the kept answer; its refresh waits on the held dashboard read
    w.settle();
    assert_eq!(w.count("/api/accounts/dashboard"), 1);
    assert!(c.act("analytics-refresh", "", None)); // supersedes it
    w.settle();
    assert_eq!(w.count("/api/accounts/dashboard"), 2);
    // the refresh's own dashboard and preferences reads land; its view read is out
    w.answer_nth("/api/accounts/dashboard", 1, ok(dashboard(&["codex:a"])));
    w.answer_nth("/api/accounts/preferences", 1, ok(json!({})));
    assert_eq!(w.count("/api/views/analytics"), 1);
    // the first refresh's dashboard read lands, a generation late
    w.answer_nth("/api/accounts/dashboard", 0, ok(dashboard(&["codex:a"])));
    w.answer_nth("/api/accounts/preferences", 0, ok(json!({})));
    // the superseded refresh sends no view request of its own (Neon L2)
    assert_eq!(w.count("/api/views/analytics"), 1);
    w.run(HEAD_EVERY_MS); // the 15 s tick rewrites the strip from the flags as they stand
    assert_eq!(
        w.last("analytics-fresh").unwrap()["updating"],
        true,
        "Updating stays while the newer read is out"
    );
    w.answer_nth(
        "/api/views/analytics",
        0,
        ok(answer("7d", T0 + 60_000.0, &["codex:a"])),
    );
    assert_eq!(
        w.last("analytics-loading"),
        Some(json!({"loading": false, "error": ""}))
    );
    assert_eq!(c.state()["hasPayload"], true);
    assert_eq!(w.last("analytics-fresh").unwrap()["updating"], false);
    c.stop();
}

// The same rule for the read itself: an older view read landing after a newer one started leaves its `fetching`.
#[test]
fn a_stale_view_response_never_ends_a_newer_fetch() {
    let (w, c) = seeded();
    c.show();
    w.settle();
    w.answer_nth("/api/accounts/dashboard", 0, ok(dashboard(&["codex:a"])));
    w.answer_nth("/api/accounts/preferences", 0, ok(json!({})));
    assert_eq!(w.count("/api/views/analytics"), 1);
    // a page-state change while the first view read is out: a second, quiet read
    assert!(c.act("analytics-donut", "cost", None));
    w.settle();
    assert_eq!(w.count("/api/views/analytics"), 2);
    w.answer_nth(
        "/api/views/analytics",
        0,
        ok(answer("7d", T0 + 60_000.0, &["codex:a"])),
    );
    w.run(HEAD_EVERY_MS);
    assert_eq!(
        w.last("analytics-fresh").unwrap()["updating"],
        true,
        "the newer read is still out"
    );
    w.answer_nth(
        "/api/views/analytics",
        1,
        ok(answer("7d", T0 + 61_000.0, &["codex:a"])),
    );
    assert_eq!(c.state()["hasPayload"], true);
    assert_eq!(w.last("analytics-fresh").unwrap()["updating"], false);
    c.stop();
}

impl World {
    /// Answers the `n`th request (from 0) to exactly `prefix`'s path.
    fn answer_nth(&self, prefix: &str, n: usize, reply: Reply) {
        {
            let requests = self.requests.borrow();
            let sent = requests
                .iter()
                .filter(|r| r.path.starts_with(prefix))
                .nth(n)
                .expect("that request was sent");
            *sent.slot.borrow_mut() = Some(Some(reply));
        }
        self.settle();
    }
}

fn waiting() -> (Rc<World>, Analytics) {
    let world = Rc::new(World::default());
    world.now.set(T0);
    let controller = Analytics::new(Box::new(TestHost(world.clone())), "mac");
    (world, controller)
}

// M4: the view is composed with the dashboard just read; a return to the tab whose dashboard read now hides an
// account composes again (with that dashboard, read once) instead of redrawing the held rows.
#[test]
fn a_fast_return_recomposes_with_the_dashboard_it_just_read() {
    let (w, c) = make();
    c.show();
    w.settle();
    c.hide();
    w.route(
        "/api/accounts/dashboard",
        ok(dashboard(&["codex:a", "codex:b"])),
    );
    w.route(
        "/api/views/analytics",
        ok(answer("7d", T0, &["codex:a", "codex:b"])),
    );
    w.now.set(T0 + 5_000.0);
    let dashboards = w.count("/api/accounts/dashboard");
    let views = w.count("/api/views/analytics");
    c.show();
    w.settle();
    assert_eq!(
        w.count("/api/accounts/dashboard"),
        dashboards + 1,
        "the dashboard is read once"
    );
    assert_eq!(
        w.count("/api/views/analytics"),
        views + 1,
        "and the view composed again with it"
    );
    let context: Value = serde_json::from_str(
        w.requests
            .borrow()
            .last()
            .unwrap()
            .context
            .as_deref()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        context["dashboard"]["accounts"].as_array().unwrap().len(),
        2
    );
    assert_eq!(
        w.last("analytics").unwrap()["rows"],
        json!(["codex:a", "codex:b"])
    );
    c.stop();
}

#[test]
fn a_return_within_the_interval_draws_the_held_answer_without_a_view_read() {
    let (w, c) = make();
    c.show();
    w.settle();
    c.hide();
    w.now.set(T0 + 5_000.0);
    let views = w.count("/api/views/analytics");
    c.show();
    w.settle();
    assert_eq!(w.count("/api/views/analytics"), views);
    c.stop();
}

// The trend glides ("morph") from the shape on screen to a timed refresh's answer of the same shape; the first draw, a
// new shape and reduced motion draw it still ("static"). `analytics-motion` goes out just before each new view.
#[test]
fn the_trend_glides_only_between_same_shaped_answers_and_never_with_reduced_motion() {
    let (w, c) = make();
    let motions = |w: &World| -> Vec<String> {
        w.emitted
            .borrow()
            .iter()
            .filter(|(k, _)| k == "analytics-motion")
            .map(|(_, j)| j.clone())
            .collect()
    };
    c.show();
    w.settle();
    assert_eq!(motions(&w), ["static"], "the first draw");
    let mut at = T0;
    let mut refresh_with = |line: &str| {
        at += 60_000.0;
        let mut next = answer("7d", at, &["codex:a"]);
        next["view"]["usage"]["trend"]["paths"]["totalLine"] = json!(line);
        w.route("/api/views/analytics", ok(next));
        w.run(60_000.0); // the dashboard's 60 s refresh
    };
    refresh_with("M0 1L1 0"); // the first answer's shape: two points
    assert_eq!(motions(&w), ["static", "morph"]);
    refresh_with("M0 0L1 1L2 2"); // three points
    assert_eq!(motions(&w), ["static", "morph", "static"]);
    refresh_with("M0 2L1 1L2 0");
    assert_eq!(motions(&w), ["static", "morph", "static", "morph"]);
    w.reduced.set(true);
    refresh_with("M0 0L1 2L2 1");
    assert_eq!(
        motions(&w),
        ["static", "morph", "static", "morph", "static"],
        "reduced motion never glides"
    );
    c.stop();
}

/// The side reads answered and the session mark they wrote cleared, with the view read out and the clock moved on:
/// only the view read can write the mark now.
fn view_read_out() -> (Rc<World>, Analytics) {
    let (w, c) = waiting();
    c.show();
    w.settle();
    w.answer("/api/accounts/dashboard", ok(dashboard(&["codex:a"])));
    w.answer("/api/accounts/preferences", ok(json!({})));
    assert_eq!(w.count("/api/views/analytics"), 1);
    assert!(
        w.storage
            .borrow_mut()
            .remove("aac-session-seen-at")
            .is_some()
    );
    w.now.set(T0 + 5_000.0);
    (w, c)
}

// The sign-in page's session mark (session/words.rs SEEN_KEY): a successful Analytics view read records that the
// server accepted this session, at its own clock time, so a later sign-out within the lifetime reads as ended early.
#[test]
fn a_successful_view_read_records_the_session_use_at_its_own_time() {
    assert_eq!(SEEN_KEY, "aac-session-seen-at");
    let (w, c) = view_read_out();
    w.answer("/api/views/analytics", ok(answer("7d", T0, &["codex:a"])));
    assert_eq!(
        w.storage.borrow().get("aac-session-seen-at").cloned(),
        Some("1780000005000".to_string())
    );
    c.stop();
}

#[test]
fn a_refused_view_read_records_no_session_use() {
    for (status, code) in [
        (503, "analytics_unavailable"),
        (401, "auth_required"),
        (500, ""),
    ] {
        let (w, c) = view_read_out();
        w.answer(
            "/api/views/analytics",
            Reply {
                status,
                text: json!({"error": "refused", "code": code}).to_string(),
                retry_after: None,
            },
        );
        assert_eq!(
            w.storage.borrow().get("aac-session-seen-at"),
            None,
            "{status}"
        );
        c.stop();
    }
}

// Between answers only the read age moves: the 15 s tick rewords "read ... ago" from the served instant and sends
// nothing (the refresh interval here is ten minutes, so no read is due).
#[test]
fn the_tick_rewords_the_read_age_and_sends_nothing() {
    let (w, c) = make();
    w.route(
        "/api/accounts/dashboard",
        ok(json!({
            "schemaVersion": 1,
            "accounts": [{"id": "codex:a", "provider": "codex"}],
            "settings": {"refreshIntervalSeconds": 600},
        })),
    );
    c.show();
    w.settle();
    assert_eq!(w.last("analytics-head").unwrap()["read"], "just now");
    let sent = w.requests.borrow().len();
    w.run(HEAD_EVERY_MS);
    assert_eq!(w.last("analytics-head").unwrap()["read"], "15s ago");
    w.run(3.0 * HEAD_EVERY_MS);
    assert_eq!(w.last("analytics-head").unwrap()["read"], "1m ago");
    assert_eq!(w.requests.borrow().len(), sent, "the tick sends nothing");
    c.stop();
}

#[test]
fn a_401_about_the_session_ends_it_once_and_reads_nothing_more() {
    let (w, c) = waiting();
    w.route(
        "/api/accounts/dashboard",
        Reply {
            status: 401,
            text: json!({"code": "session_revoked"}).to_string(),
            retry_after: None,
        },
    );
    w.route("/api/accounts/preferences", ok(json!({})));
    c.show();
    w.settle();
    assert_eq!(*w.signed_out.borrow(), vec!["revoked".to_string()]);
    assert!(w.aborted.get() >= 1);
    assert_eq!(
        w.count("/api/views/analytics"),
        0,
        "a session that ended sends no view read"
    );
    c.stop();
}

#[test]
fn a_503_with_retry_after_reads_again_then() {
    let (w, c) = waiting();
    w.route("/api/accounts/dashboard", ok(dashboard(&["codex:a"])));
    w.route("/api/accounts/preferences", ok(json!({})));
    w.route(
        "/api/views/analytics",
        Reply {
            status: 503,
            text: json!({"code": "analytics_unavailable", "error": "Starting."}).to_string(),
            retry_after: Some("3".into()),
        },
    );
    c.show();
    w.settle();
    assert_eq!(
        w.last("analytics-loading"),
        Some(json!({"loading": false, "error": "Starting."}))
    );
    assert_eq!(w.count("/api/views/analytics"), 1);
    w.route(
        "/api/views/analytics",
        ok(answer("7d", T0 + 3000.0, &["codex:a"])),
    );
    w.run(2_900.0);
    assert_eq!(w.count("/api/views/analytics"), 1);
    w.run(200.0);
    assert_eq!(w.count("/api/views/analytics"), 2);
    assert_eq!(c.state()["hasPayload"], true);
    c.stop();
}

#[test]
fn offline_keeps_the_numbers_and_the_strip_says_so() {
    let (w, c) = make();
    c.show();
    w.settle();
    // the next read finds no server
    let world = w.clone();
    world.routes.borrow_mut().clear();
    c.act("analytics-range", "30d", None);
    w.settle();
    let n = w.requests.borrow().len();
    *w.requests.borrow()[n - 1].slot.borrow_mut() = Some(None);
    w.settle();
    let fresh = w.last("analytics-fresh").unwrap();
    assert_eq!(fresh["note"], "Offline · data from a moment ago");
    assert_eq!(
        w.last("analytics-loading"),
        Some(json!({"loading": false, "error": ""}))
    );
    c.stop();
}

#[test]
fn a_stopped_controller_sends_nothing_and_takes_no_action() {
    let (w, c) = make();
    c.show();
    w.settle();
    c.stop();
    let sent = w.requests.borrow().len();
    let emitted = w.emitted.borrow().len();
    assert!(!c.act("analytics-range", "30d", None));
    w.run(120_000.0);
    assert_eq!(w.requests.borrow().len(), sent);
    assert_eq!(w.emitted.borrow().len(), emitted);
    assert!(w.timers.borrow().is_empty());
}

#[test]
fn layout_reports_compose_once_for_the_boxes_and_the_state_says_so() {
    let (w, c) = make();
    c.show();
    w.settle();
    let views = w.count("/api/views/analytics");
    assert!(c.act("analytics-layout", "trend,800,240", None));
    assert!(c.act("analytics-layout", "trend,820,240", None));
    w.run(LAYOUT_SETTLE_MS);
    assert_eq!(w.count("/api/views/analytics"), views + 1);
    let state = c.state();
    assert_eq!(state["sizes"], state["composedSizes"]);
    assert_eq!(state["sizes"]["trend"], json!({"w": 820, "h": 240}));
    c.stop();
}

#[test]
fn a_refresh_tells_its_caller_when_it_has_finished() {
    let (w, c) = make();
    c.show();
    w.settle();
    let done = Rc::new(Cell::new(false));
    let flag = done.clone();
    assert!(c.act(
        "analytics-refresh",
        "",
        Some(Box::new(move || flag.set(true)))
    ));
    w.settle();
    assert!(done.get());
    assert!(
        w.requests
            .borrow()
            .iter()
            .any(|r| r.path == "/api/accounts/dashboard?platform=mac&refresh=true")
    );
    assert!(
        w.requests.borrow().iter().any(
            |r| r.path.ends_with("&refresh=true") && r.path.starts_with("/api/views/analytics")
        )
    );
    c.stop();
}

#[test]
fn a_dashboard_change_while_away_recomposes_on_return() {
    let (w, c) = make();
    c.show();
    w.settle();
    c.hide();
    w.route("/api/accounts/dashboard", ok(dashboard(&["codex:b"])));
    c.dashboard_changed();
    c.dashboard_changed();
    w.run(SIDE_SETTLE_MS);
    let views = w.count("/api/views/analytics");
    w.now.set(T0 + 1000.0);
    c.show();
    w.settle();
    assert_eq!(w.count("/api/views/analytics"), views + 1);
    c.stop();
}

#[test]
fn polls_while_the_server_is_still_reading() {
    let (w, c) = waiting();
    w.route("/api/accounts/dashboard", ok(dashboard(&["codex:a"])));
    w.route("/api/accounts/preferences", ok(json!({})));
    let mut busy = answer("7d", T0, &["codex:a"]);
    busy["facts"]["activity"] = json!({"status": "loading"});
    w.route("/api/views/analytics", ok(busy));
    c.show();
    w.settle();
    assert_eq!(w.count("/api/views/analytics"), 1);
    w.run(2_000.0);
    assert_eq!(
        w.count("/api/views/analytics"),
        2,
        "the first 10 s read again every 2 s"
    );
    w.route(
        "/api/views/analytics",
        ok(answer("7d", T0 + 2000.0, &["codex:a"])),
    );
    w.run(2_000.0);
    let n = w.count("/api/views/analytics");
    w.run(20_000.0);
    assert_eq!(w.count("/api/views/analytics"), n, "settled: no poll");
    c.stop();
}

#[test]
fn each_read_waits_for_its_answer() {
    let (w, c) = waiting();
    c.show();
    w.settle();
    w.answer("/api/accounts/dashboard", ok(dashboard(&["codex:a"])));
    w.answer("/api/accounts/preferences", ok(json!({})));
    assert_eq!(w.count("/api/views/analytics"), 1);
    c.stop();
}

fn reads(w: &World) -> (usize, usize) {
    (
        w.count("/api/accounts/dashboard"),
        w.count("/api/accounts/preferences"),
    )
}

#[test]
fn the_first_dashboard_view_after_analytics_is_the_baseline_and_reads_nothing() {
    let (w, c) = make();
    c.show();
    w.settle();
    c.hide();
    let before = reads(&w);
    let mut last = None;
    let first = r#"{"sections":[{"id":"codex","cards":[{"id":"codex:a","line":"1m ago"}]}]}"#;
    let ticked = r#"{"sections":[{"id":"codex","cards":[{"id":"codex:a","line":"2m ago"}]}]}"#;
    let hidden = r#"{"sections":[{"id":"codex","cards":[]}]}"#;
    crate::analytics::feed::follow_dashboard(&mut last, first, Some(&c));
    w.run(SIDE_SETTLE_MS * 2.0);
    assert_eq!(reads(&w), before, "the first Home view reads nothing");
    crate::analytics::feed::follow_dashboard(&mut last, ticked, Some(&c));
    w.run(SIDE_SETTLE_MS * 2.0);
    assert_eq!(reads(&w), before, "a view that only ticked reads nothing");
    crate::analytics::feed::follow_dashboard(&mut last, hidden, Some(&c));
    w.run(SIDE_SETTLE_MS * 2.0);
    assert_eq!(
        reads(&w),
        (before.0 + 1, before.1 + 1),
        "a hidden account reads the dashboard once"
    );
    c.stop();
}

#[test]
fn a_return_before_the_side_read_reads_the_dashboard_once() {
    let (w, c) = make();
    c.show();
    w.settle();
    c.hide();
    w.run(1_000.0);
    w.route("/api/accounts/dashboard", ok(dashboard(&["codex:b"])));
    c.dashboard_changed();
    w.run(SIDE_SETTLE_MS / 2.0);
    let before = reads(&w);
    c.show();
    w.run(SIDE_SETTLE_MS * 2.0);
    assert_eq!(
        reads(&w),
        (before.0 + 1, before.1 + 1),
        "the return reads the dashboard and preferences once"
    );
    c.stop();
}

fn last_view_context(w: &World) -> Value {
    let requests = w.requests.borrow();
    let sent = requests
        .iter()
        .rev()
        .find(|r| r.path.starts_with("/api/views/analytics"))
        .expect("a view request");
    serde_json::from_str(sent.context.as_deref().expect("a context")).expect("json")
}

#[test]
fn an_empty_home_placeholder_does_not_set_the_baseline() {
    let (w, c) = make();
    c.show();
    w.settle();
    c.hide();
    let before = reads(&w);
    let mut last = None;
    let first = r#"{"sections":[{"id":"codex","cards":[{"id":"codex:a"}]}]}"#;
    let hidden = r#"{"sections":[{"id":"codex","cards":[]}]}"#;
    crate::analytics::feed::follow_dashboard(&mut last, "", Some(&c));
    crate::analytics::feed::follow_dashboard(&mut last, first, Some(&c));
    w.run(SIDE_SETTLE_MS * 2.0);
    assert_eq!(
        reads(&w),
        before,
        "the placeholder then the first real view read nothing"
    );
    crate::analytics::feed::follow_dashboard(&mut last, hidden, Some(&c));
    w.run(SIDE_SETTLE_MS * 2.0);
    assert_eq!(reads(&w), (before.0 + 1, before.1 + 1));
    c.stop();
}

#[test]
fn a_zone_saved_elsewhere_recomposes_on_return_with_the_new_zone() {
    let (w, c) = make();
    c.show();
    w.settle();
    assert_eq!(last_view_context(&w)["zone"]["zone"], "America/New_York");
    c.hide();
    w.route(
        "/api/accounts/preferences",
        ok(json!({"timeZone": "Europe/Paris"})),
    );
    let mut last = None;
    crate::analytics::feed::follow_dashboard(
        &mut last,
        r#"{"sections":[{"id":"codex","cards":[{"id":"codex:a"}]}]}"#,
        Some(&c),
    );
    w.run(1_000.0);
    let views = w.count("/api/views/analytics");
    c.show();
    w.settle();
    assert_eq!(
        w.count("/api/views/analytics"),
        views + 1,
        "the return composes again"
    );
    assert_eq!(last_view_context(&w)["zone"]["zone"], "Europe/Paris");
    c.stop();
}

#[test]
fn a_same_id_sign_out_recomposes_on_return_without_the_old_quota() {
    let (w, c) = make();
    let signed_in = json!({
        "schemaVersion": 1,
        "accounts": [{"id": "codex:a", "provider": "codex", "status": "ok", "windows": [{"key": "5h", "usedPercent": 30}]}],
        "settings": {"refreshIntervalSeconds": 60},
    });
    w.route("/api/accounts/dashboard", ok(signed_in));
    w.route(
        "/api/views/analytics",
        ok(answer("7d", T0, &["codex:a 30%"])),
    );
    c.show();
    w.settle();
    assert!(
        w.last("analytics")
            .expect("a drawn view")
            .to_string()
            .contains("30%")
    );
    c.hide();
    let signed_out = json!({
        "schemaVersion": 1,
        "accounts": [{"id": "codex:a", "provider": "codex", "status": "needs_sign_in", "windows": []}],
        "settings": {"refreshIntervalSeconds": 60},
    });
    w.route("/api/accounts/dashboard", ok(signed_out));
    w.route(
        "/api/views/analytics",
        ok(answer("7d", T0 + 1_000.0, &["codex:a"])),
    );
    let mut last = None;
    crate::analytics::feed::follow_dashboard(
        &mut last,
        r#"{"sections":[{"id":"codex","cards":[{"id":"codex:a"}]}]}"#,
        Some(&c),
    );
    w.run(1_000.0);
    let views = w.count("/api/views/analytics");
    c.show();
    w.settle();
    assert_eq!(
        w.count("/api/views/analytics"),
        views + 1,
        "the return composes again"
    );
    assert_eq!(
        last_view_context(&w)["dashboard"]["accounts"][0]["status"],
        "needs_sign_in"
    );
    let drawn = w.last("analytics").expect("a drawn view").to_string();
    assert!(!drawn.contains("30%"), "the old quota is gone: {drawn}");
    c.stop();
}

fn zai(plan: &str, used: f64) -> Value {
    json!({
        "schemaVersion": 1,
        "accounts": [{"id": "zai:one", "provider": "zai", "status": "ok", "plan": plan,
            "windows": [{"key": "tokens-5h", "usedPercent": used}, {"key": "mcp-month", "usedPercent": 1}]}],
        "settings": {"refreshIntervalSeconds": 60},
    })
}

fn return_after(w: &World, c: &Analytics, next: Value) -> usize {
    c.hide();
    w.route("/api/accounts/dashboard", ok(next));
    let mut last = None;
    crate::analytics::feed::follow_dashboard(
        &mut last,
        r#"{"sections":[{"id":"zai","cards":[{"id":"zai:one"}]}]}"#,
        Some(c),
    );
    w.run(1_000.0);
    let views = w.count("/api/views/analytics");
    c.show();
    w.settle();
    w.count("/api/views/analytics") - views
}

#[test]
fn a_same_id_plan_change_with_the_same_windows_recomposes_on_return() {
    let (w, c) = make();
    w.route("/api/accounts/dashboard", ok(zai("pro", 30.0)));
    c.show();
    w.settle();
    assert_eq!(return_after(&w, &c, zai("max", 30.0)), 1);
    assert_eq!(
        last_view_context(&w)["dashboard"]["accounts"][0]["plan"],
        "max"
    );
    c.stop();
}

#[test]
fn a_reading_change_alone_redraws_the_held_answer_on_return() {
    let (w, c) = make();
    w.route("/api/accounts/dashboard", ok(zai("pro", 30.0)));
    c.show();
    w.settle();
    assert_eq!(return_after(&w, &c, zai("pro", 45.0)), 0);
    c.stop();
}
